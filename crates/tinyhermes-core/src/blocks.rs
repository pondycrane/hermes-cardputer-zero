//! The transcript's block model — `zeroagent`'s block store
//! (`new_block` / `add_chunk` / `set_text` / `btext`) plus the two payload
//! reducers that keep a tool call to one screen row (`tool_failed`,
//! `tool_result_text`), ported branch for branch.
//!
//! Blocks are bounded twice over, as the Python client's are: one block's
//! text is capped at [`MAX_BLOCK_CHARS`] (one tool result cannot eat the
//! heap) and the transcript keeps at most [`MAX_BLOCKS`] blocks (a tail, not
//! a log — the Zero has 352 MB usable).

use serde_json::Value;

/// One tool result cannot eat the heap (`zeroagent`'s bound).
pub const MAX_BLOCK_CHARS: usize = 4096;
/// The transcript is a tail, not a log (`zeroagent`'s bound).
pub const MAX_BLOCKS: usize = 240;
/// Bounded scrollback (`zeroagent`'s bound; the app clamps scroll against
/// it in [`crate::app`]).
pub const MAX_SCROLL: usize = 200;
/// Reasoning rows shown before the `…` cap (`THOUGHT_LINES`).
pub const THOUGHT_LINES: usize = 2;

/// What a block is; the renderer maps each to its own treatment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A user prompt (`› `, teal).
    User,
    /// Reply prose (bright).
    Agent,
    /// Reasoning (dim, capped).
    Thought,
    /// One tool row: mark, context, result.
    Tool,
    /// An approval / clarify prompt card.
    Req,
    /// A transient system note (never counted as a transcript row).
    Sys,
    /// A transient error note.
    Err,
}

/// A tool row's lifecycle (`zeroagent`'s `status`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    /// `tool.generating`: the placeholder before `tool.start`.
    Generating,
    /// Started, not finished.
    Running,
    /// Completed without a failure signal.
    Done,
    /// Completed with one.
    Failed,
}

/// One transcript block: kind, streamed chunks, and the metadata the
/// renderer needs. `version` counts mutations so the renderer can cache the
/// wrapped lines of an unchanged block.
#[derive(Clone, Debug)]
pub struct Block {
    pub kind: Kind,
    chunks: Vec<String>,
    /// Tool id (`tool.*` payloads' `tool_id`) — the key a `tool.complete`
    /// matches against; `None` for a row without one.
    pub tool_id: Option<String>,
    /// Tool name, or the prompt card's request id.
    pub name: String,
    /// Tool context (command / preview), or the prompt card's text.
    pub context: String,
    pub status: Option<ToolStatus>,
    /// Tool result line, or the prompt card's recorded answer.
    pub result: String,
    /// The prompt card's choices, in order.
    pub choices: Vec<String>,
    /// `clarify` only: the question id a canonical card carries.
    pub qid: Option<String>,
    /// An approval card (its choices are answered with one of themselves) as
    /// opposed to a clarify card.
    pub approval: bool,
    /// Monotonic mutation counter, for the renderer's line cache.
    pub version: u64,
    /// The turn a tool call belongs to; consecutive tool blocks with the
    /// same id form one run in the quiet projection (issue #21).
    pub run: u64,
}

impl Block {
    /// `zeroagent`'s `new_block`.
    pub fn new(kind: Kind) -> Block {
        Block {
            kind,
            chunks: Vec::new(),
            tool_id: None,
            name: String::new(),
            context: String::new(),
            status: None,
            result: String::new(),
            choices: Vec::new(),
            qid: None,
            approval: false,
            version: 0,
            run: 0,
        }
    }

    /// Streamed append (`add_chunk`): O(1) per delta.
    pub fn add_chunk(&mut self, t: &str) {
        self.chunks.push(t.to_owned());
        self.version += 1;
    }

    /// Replace the text (`set_text`): a completed frame over a streamed one.
    pub fn set_text(&mut self, t: &str) {
        self.chunks.clear();
        self.chunks.push(t.to_owned());
        self.version += 1;
    }

    /// Joined text, capped (`btext`). A block's cap is applied here so every
    /// reader sees the same bounded string.
    pub fn text(&self) -> String {
        let mut s = self.chunks.concat();
        if s.chars().count() > MAX_BLOCK_CHARS {
            s = s.chars().take(MAX_BLOCK_CHARS).collect::<String>() + " …";
        }
        s
    }

    pub fn is_empty_text(&self) -> bool {
        self.chunks.concat().trim().is_empty()
    }

    /// True when a later render must re-wrap this block.
    pub fn changed_since(&self, seen: u64) -> bool {
        self.version != seen
    }
}

/// `zeroagent`'s `as_text` over a `serde_json::Value`: printable coercion
/// for contract fields typed `str | JsonValue`. Routing through
/// [`crate::text::as_text`] keeps the Python formatting (`str()` for scalars,
/// `json.dumps` for containers) the parity tests pin.
pub fn as_text(v: &Value) -> String {
    crate::text::as_text(&json_to_core(v))
}

/// serde_json → the crate's Python-shaped value (container key order is
/// serde_json's, which is insertion order for `preserve_order`-free maps —
/// the gateway's payloads are flat and single-keyed where it matters).
pub fn json_to_core(v: &Value) -> crate::text::JsonValue {
    use crate::text::JsonValue as J;
    match v {
        Value::Null => J::Null,
        Value::Bool(b) => J::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => J::Int(i),
            None => J::Float(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => J::Str(s.clone()),
        Value::Array(a) => J::List(a.iter().map(json_to_core).collect()),
        Value::Object(o) => {
            J::Object(o.iter().map(|(k, v)| (k.clone(), json_to_core(v))).collect())
        }
    }
}

/// String coercion for a payload field: `as_text` or `""` when absent.
pub fn field_text<'a>(pl: &'a Value, key: &str) -> String {
    match pl.get(key) {
        Some(v) if !v.is_null() => as_text(v),
        _ => String::new(),
    }
}

/// `zeroagent`'s `tool_failed`, over the contract payload.
///
/// `ToolCompletePayload` has no `error` key: a failed terminal command is
/// encoded inside `result` as `{"output":…, "exit_code":1, "error":…}`.
pub fn tool_failed(pl: &Value) -> bool {
    // Owned: a string result that parses as an object replaces `d`.
    let parsed = match pl.get("result") {
        Some(Value::String(r)) if r.trim().starts_with('{') => {
            serde_json::from_str::<Value>(r.trim()).ok()
        }
        _ => None,
    };
    let d: Option<&Value> = match &parsed {
        Some(v) => Some(v),
        None => {
            // a result that is a string but not an object cannot be the
            // failure source; anything else is taken as it arrived
            match pl.get("result") {
                Some(Value::String(_)) => None,
                other => other,
            }
        }
    };
    if let Some(obj) = d.and_then(Value::as_object) {
        if obj.get("error").map(truthy) == Some(true) {
            return true;
        }
        if let Some(code) = obj.get("exit_code") {
            if let Some(code) = code.as_i64() {
                if code != 0 {
                    return true;
                }
            }
        }
    }
    if let Some(summary) = pl.get("summary").map(as_text) {
        if !summary.is_empty() && summary.to_lowercase().chars().take(40).collect::<String>().contains("error") {
            return true;
        }
    }
    false
}

/// `zeroagent`'s `tool_result_text`: reduce a `tool.complete` payload to the
/// one line worth showing. Hermes' terminal tool returns
/// `{"output": ..., "exit_code": ...}` as a JSON *string*; dumping that on a
/// 320px screen wastes the whole body.
pub fn tool_result_text(pl: &Value) -> String {
    for key in ["summary", "result_text"] {
        if let Some(v) = pl.get(key) {
            if let Value::String(s) = v {
                if !s.trim().is_empty() {
                    return cap_one_line(s);
                }
            }
        }
    }
    match pl.get("result") {
        Some(Value::String(r)) => {
            let s = r.trim();
            if s.starts_with('{') {
                if let Ok(d) = serde_json::from_str::<Value>(s) {
                    if let Some(obj) = d.as_object() {
                        if let Some(e) = obj.get("error") {
                            if !e.is_null() {
                                return cap_one_line(&as_text(e));
                            }
                        }
                        if let Some(Value::String(out)) = obj.get("output") {
                            if !out.trim().is_empty() {
                                return cap_one_line(out);
                            }
                        }
                        if let Some(code) = obj.get("exit_code") {
                            if !code.is_null() {
                                return format!("exit {}", as_text(code));
                            }
                        }
                    }
                }
            }
            cap_one_line(s)
        }
        Some(r @ Value::Object(_)) => {
            let obj = r.as_object().unwrap();
            if let Some(e) = obj.get("error") {
                if !e.is_null() {
                    return cap_one_line(&as_text(e));
                }
            }
            if let Some(Value::String(out)) = obj.get("output") {
                return cap_one_line(out);
            }
            // json.dumps(r), then whitespace-flattened — Python's shape.
            cap_one_line(&as_text(r))
        }
        Some(r) if r.is_number() => as_text(r),
        Some(r) if r.is_array() => cap_one_line(&as_text(r)),
        _ => String::new(),
    }
}

/// `" ".join(v.split())[:MAX_BLOCK_CHARS]` — flatten all whitespace, cap.
fn cap_one_line(s: &str) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(MAX_BLOCK_CHARS).collect()
}

/// Python truthiness over a JSON value — `d.get("error")` is false for
/// `null`, `false`, `0` and `""`, and true for anything else.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

#[cfg(test)]
mod tests;
