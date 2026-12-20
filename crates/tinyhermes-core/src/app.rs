//! The app model: transcript reducer, session flows, slash commands, the
//! picker and the approval/clarify prompt — the port of `zeroagent`'s `App`
//! (issue #10, P4), with its outbound gateway calls behind the [`Link`]
//! trait so the flow suite can drive it exactly the way the Python harness
//! does: app + a fake transport, real code under test.
//!
//! Everything the Python client does on the UI thread lives here; the
//! binary (`crates/tinyhermes`) owns the panel, the keypad, the control
//! socket and the real transport, and feeds this model.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::blocks::{as_text, field_text, tool_failed, tool_result_text, Block, Kind, ToolStatus};
use crate::session::{clear_last_session, read_last_session, remember_session, session_row_sid};

/// The transcript tail a resume restores (`RESUME_TAIL`): the panel only
/// ever shows the last rows, so restoring the last 40 tail slots is enough
/// and keeps first paint fast. A consecutive run of tool rows counts as one
/// slot.
pub const RESUME_TAIL: usize = 40;
/// `session.list` rows asked for (`PICKER_LIMIT`): the gateway's measured
/// ceiling is 200 rows (no limit returns 200; `limit` 500 is
/// `invalid_params`). A page at this size makes the absence of a row
/// inconclusive — the resume's own `not_found` path decides.
pub const PICKER_LIMIT: usize = 200;
/// Longest filter text the gateway accepts as `query` (201 characters is
/// `invalid_params` with `field: "query"`), so the picker stops taking
/// letters here instead of turning a long paste into a request error.
pub const PICKER_QUERY_MAX: usize = 200;
/// Idle time after the last filter key before the picker re-issues
/// `session.list` with `query` (issue #38): a typed word is one request,
/// not one per letter.
pub const PICKER_DEBOUNCE: Duration = Duration::from_millis(250);
/// Maximum transcript rows visible at once (`MAX_LINES`, the full-panel
/// geometry). The renderer reports the current [`App::body_rows`], which the
/// input strip may reduce.
pub const MAX_LINES: usize = 10;
/// Body rows the resume picker keeps for its page hint (`PICKER_ROWS`).
pub const PICKER_ROWS: usize = MAX_LINES - 1;

/// The slash-command table, in menu and dispatch order (issue #27). `slash()`
/// dispatches through [`Command`] and the completion menu filters this same
/// table, so a command cannot be dispatchable but uncompletable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    New,
    Resume,
    Setup,
    Help,
    Quit,
}

impl Command {
    /// Every command, in the order the menu lists them.
    pub const ALL: [Command; 5] = [
        Command::New,
        Command::Resume,
        Command::Setup,
        Command::Help,
        Command::Quit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Command::New => "/new",
            Command::Resume => "/resume",
            Command::Setup => "/setup",
            Command::Help => "/help",
            Command::Quit => "/quit",
        }
    }

    pub fn parse(name: &str) -> Option<Command> {
        Command::ALL.iter().copied().find(|c| c.name() == name)
    }
}

/// The completion menu's open state: the candidate names and the selected
/// index. Closed by [`App::refresh_menu`] when the input stops qualifying.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub candidates: Vec<&'static str>,
    pub selected: usize,
}

/// The prefix matches for `input`, in command-table order: a slash line with
/// no whitespace whose token is a *proper* prefix of at least one command.
/// An exact command (`/quit`) is not a menu, so Enter keeps submitting it;
/// a line with arguments (`/resume extra`) is not a menu either (issue #27).
pub fn menu_candidates(input: &str) -> Vec<&'static str> {
    if !input.starts_with('/') || input.chars().any(char::is_whitespace) {
        return Vec::new();
    }
    Command::ALL
        .iter()
        .copied()
        .filter(|c| c.name() != input && c.name().starts_with(input))
        .map(Command::name)
        .collect()
}

/// The panel's states (`zeroagent`'s strings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    Idle,
    Working,
    Ask,
    Pick,
    Dead,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Idle => "idle",
            State::Working => "working",
            State::Ask => "ask",
            State::Pick => "pick",
            State::Dead => "dead",
        }
    }
}

/// How a pending approval/clarify arrived: the canonical owner publishes
/// `approval.request` / `clarify.request` *events* answered with the
/// `approval.respond` / `clarify.respond` methods, an older owner sends a
/// server→client *request* answered inline with the JSON-RPC id. A client
/// that only knows one shape never sees the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Event,
    Request,
}

/// The correlated reply to one of our requests.
#[derive(Clone, Debug)]
pub enum Reply {
    Result(Value),
    Error { code: i64, message: String },
}

/// A pending approval/clarify prompt (`zeroagent`'s `self.pending`).
#[derive(Clone, Debug)]
pub struct Pending {
    /// The block id the prompt card was stored under.
    pub key: String,
    pub method: String,
    /// The server request's id, for the inline transport.
    pub id: Option<u64>,
    pub via: Via,
    pub prompt_id: Option<String>,
    pub generation: Option<Value>,
    pub params: Value,
}

/// The outbound gateway half the App calls into. The real transport
/// implements it in the binary; the flow suite implements it with a fake
/// that records what was sent — the port of the Python harness's `FakeWS`.
pub trait Link {
    /// Send a request; `Some(id)` when the send reached the socket.
    fn call(&mut self, method: &str, params: Value) -> Option<u64>;
    /// Send a request with the watchdog armed: `Event::Timeout{kind}` fires
    /// when it is not answered in time, and a late reply is attributed to
    /// nothing (popped by the fire).
    fn call_armed(&mut self, method: &str, params: Value, kind: &str) -> Option<u64>;
    /// Answer a server request with a result (inline transport).
    fn respond(&mut self, req_id: u64, result: Value) -> bool;
    /// Answer a server request with a JSON-RPC error.
    fn respond_err(&mut self, req_id: u64, code: i64, message: &str) -> bool;
    /// Mirror the App's session state down into the transport, whose
    /// reconnect loop and submit guard read it.
    fn set_session(&mut self, sid: Option<String>, stored_sid: Option<String>, ready: bool);
    /// `zeroagent`'s `forget`: the session is gone, however alive the socket.
    fn forget(&mut self);
    /// Drop the socket; the reconnect loop takes over.
    fn close(&mut self);
    /// Start (at most once) the reconnect loop.
    fn reconnect(&mut self);
    /// Leave the run loop.
    fn quit(&mut self);
}

/// The session-identity state the App owns. The rules it follows are the
/// issue's session-identity section: a runtime id is for `prompt.submit`, a
/// store key is what `session.list` rows carry, what survives a restart and
/// what the picker filters on — and one must never become the other.
#[derive(Clone, Debug, Default)]
pub struct Session {
    /// Runtime id (`session_id`), the one `prompt.submit` wants.
    pub sid: Option<String>,
    /// Store key (`stored_session_id` / `session_key` / `resumed`), never a
    /// runtime id.
    pub stored_sid: Option<String>,
    pub ready: bool,
}

/// The app model.
pub struct App {
    pub blocks: Vec<Block>,
    pub input: String,
    /// The slash-command completion menu, when the input line is a qualifying
    /// prefix (issue #27). Closed while a prompt or picker owns the keys.
    pub menu: Option<Menu>,
    /// First visible transcript row (absolute line index). At the bottom this
    /// is `nlines - body_rows`; while scrolled up it stays put as new rows
    /// arrive (issue #21).
    pub anchor: usize,
    pub state: State,
    pub model: String,
    pub ctx: i64,
    /// Picker title of the current session, when known.
    pub session_title: String,
    /// Short session identity for the top bar: the title when known, else
    /// the store id's tail (the renderer fits it).
    pub session_marker: String,
    /// The one details toggle (Tab): quiet conversation when false, tool
    /// rows and reasoning when true (issue #21).
    pub verbose: bool,
    pub session: Session,
    /// The line count the renderer reported last frame; the scroll clamp
    /// reads it (Python sets `self.nlines` in `render`).
    pub nlines: usize,
    /// Transcript rows the renderer can show this frame. The input strip may
    /// grow to three rows (issue #32), so the scroll clamp uses this instead
    /// of the full-panel [`MAX_LINES`].
    pub body_rows: usize,
    /// Bumped on every structural change of `blocks` (reset, restore,
    /// trim), for the renderer's line cache.
    pub epoch: u64,
    /// Outstanding approval/clarify.
    pub pending: Option<Pending>,
    /// Selected choice index for the pending prompt, or the picker row.
    pub pick: usize,
    /// `session.list` rows while /resume is open.
    pub picker: Option<Vec<Value>>,
    pub picker_page: usize,
    /// The picker's search text (issue #38): letters typed while it is open
    /// narrow the list through `session.list`'s `query`, not by filtering the
    /// page already in hand.
    pub picker_filter: String,
    /// The `query` of the request currently on the wire; empty means the
    /// plain stored listing. It is not the query of the rows on screen —
    /// that is `picker_shown_query`.
    picker_query: String,
    /// The `query` that produced the rows currently on screen;
    /// `poll_picker_filter` compares the filter to this so returning to a
    /// query whose reply was dropped as stale re-issues it.
    picker_shown_query: String,
    /// When the filter last changed; [`PICKER_DEBOUNCE`] is measured from
    /// here so a word is one request.
    picker_filter_at: Instant,
    /// The last picker reply filled [`PICKER_LIMIT`] rows: this is a capped
    /// page, not the whole store, and the hint must say so.
    pub picker_capped: bool,
    /// A `session.list` round-trip is outstanding; Esc cancels the wait and
    /// a late reply is dropped.
    pub await_list: bool,
    /// The stored id the startup resume-check was issued for, so its
    /// `session.list` reply is attributed to the check and not the picker.
    pub resume_check: Option<String>,
    /// `last_session` path (`~/.config/tinyhermes/last_session`).
    pub last_session: PathBuf,
    /// The status pulse phase restarts on an `agent.step` (Python's `t0`).
    pub t0: Instant,
    /// Whether the app should leave the run loop (Ctrl+C, /quit, SIGTERM).
    pub stop: bool,
    /// Set by `/setup` or the dead state's `s`; the binary consumes it and
    /// opens the wizard. Refused while a turn is streaming (issue #19 §3.6).
    pub setup_requested: bool,
    turn_id: Option<String>,
    cur_msg: Option<usize>,
    cur_thought: Option<usize>,
    seg_off: HashMap<(Option<String>, Option<String>), usize>,
    submissions: u64,
    /// The current tool run: consecutive tool blocks with this id collapse
    /// into one quiet summary row. Bumped on every turn boundary.
    tool_run: u64,
}

impl App {
    pub fn new(last_session: PathBuf) -> App {
        App {
            blocks: Vec::new(),
            input: String::new(),
            menu: None,
            anchor: 0,
            state: State::Starting,
            model: String::new(),
            ctx: 0,
            session_title: String::new(),
            session_marker: String::new(),
            verbose: false,
            session: Session::default(),
            nlines: 0,
            body_rows: MAX_LINES,
            epoch: 0,
            pending: None,
            pick: 0,
            picker: None,
            picker_page: 0,
            picker_filter: String::new(),
            picker_query: String::new(),
            picker_shown_query: String::new(),
            picker_filter_at: Instant::now(),
            picker_capped: false,
            await_list: false,
            resume_check: None,
            last_session,
            t0: Instant::now(),
            stop: false,
            setup_requested: false,
            turn_id: None,
            cur_msg: None,
            cur_thought: None,
            seg_off: HashMap::new(),
            submissions: 0,
            tool_run: 0,
        }
    }

    /// `zeroagent`'s read: the id to resume, if the file carries one.
    pub fn last(&self) -> Option<String> {
        read_last_session(&self.last_session)
    }

    // ── viewport ───────────────────────────────────────────────────────
    /// The first visible row at the bottom of the transcript.
    fn bottom_anchor(&self) -> usize {
        self.nlines.saturating_sub(self.body_rows)
    }

    /// Set the transcript row cap the renderer will draw this frame. Called
    /// before [`Self::sync_lines`]; reconciles the anchor when the strip grew
    /// or shrank, so a reader at the bottom keeps the newest row visible and
    /// a reader scrolled up stays on the same absolute row (issue #32).
    pub fn set_body_rows(&mut self, rows: usize) {
        let rows = rows.clamp(1, MAX_LINES);
        let old_max = self.nlines.saturating_sub(self.body_rows);
        let was_bottom = self.anchor >= old_max;
        self.body_rows = rows;
        let max = self.nlines.saturating_sub(rows);
        if was_bottom {
            self.anchor = max;
        } else {
            let min = max.saturating_sub(crate::blocks::MAX_SCROLL);
            self.anchor = self.anchor.clamp(min, max);
        }
    }

    /// Jump back to the newest row (and keep following new rows).
    pub fn to_bottom(&mut self) {
        self.anchor = self.bottom_anchor();
    }

    /// Reconcile the viewport with the row count the renderer just produced.
    ///
    /// At the bottom the viewport follows new rows; scrolled up it stays on
    /// the same absolute row, so a reply arriving while the reader is in
    /// history does not yank the screen (issue #21).
    pub fn sync_lines(&mut self, nlines: usize) {
        let old_max = self.nlines.saturating_sub(self.body_rows);
        let was_bottom = self.anchor >= old_max;
        self.nlines = nlines;
        let max = nlines.saturating_sub(self.body_rows);
        if was_bottom {
            self.anchor = max;
        } else {
            let min = max.saturating_sub(crate::blocks::MAX_SCROLL);
            self.anchor = self.anchor.clamp(min, max);
        }
    }

    /// Rows scrolled up from the bottom (`0` at the bottom).
    pub fn scroll_rows(&self) -> usize {
        let max = self.nlines.saturating_sub(self.body_rows);
        max.saturating_sub(self.anchor.min(max))
    }

    /// Move the viewport `up` rows (negative = down), clamped to the
    /// scrollback bounds.
    pub fn scroll_by(&mut self, up: i64) {
        let max = self.nlines.saturating_sub(self.body_rows);
        let min = max.saturating_sub(crate::blocks::MAX_SCROLL);
        let next = self.anchor as i64 - up;
        self.anchor = next.clamp(min as i64, max as i64) as usize;
    }

    // ── slash completion (issue #27) ───────────────────────────────────
    /// Re-derive the completion menu from the input line, or close it. It
    /// stays closed while a picker or an approval/clarify prompt owns the
    /// keys, so the menu can never sit over one of those surfaces.
    pub fn refresh_menu(&mut self) {
        if self.pending.is_some() || self.picker.is_some() || self.await_list {
            self.menu = None;
            return;
        }
        let candidates = menu_candidates(&self.input);
        self.menu = if candidates.is_empty() {
            None
        } else {
            Some(Menu {
                candidates,
                selected: 0,
            })
        };
    }

    /// Move the menu selection by `delta`, wrapping at both ends.
    fn menu_move(&mut self, delta: isize) {
        let Some(menu) = self.menu.as_mut() else { return };
        let n = menu.candidates.len();
        if n == 0 {
            return;
        }
        menu.selected = (menu.selected as isize + delta).rem_euclid(n as isize) as usize;
    }

    /// Accept the selected candidate into the input line. The menu closes and
    /// the line is *not* submitted: a second Enter sends it.
    fn menu_accept(&mut self) {
        let Some(menu) = self.menu.take() else { return };
        if let Some(name) = menu.candidates.get(menu.selected) {
            self.input = (*name).to_owned();
        }
    }

    // ── transcript ─────────────────────────────────────────────────────
    /// Short session identity for the top bar: title, else store-id tail.
    fn marker_for(&self, title: Option<&str>, sid: Option<&str>) -> String {
        if let Some(t) = title {
            if !t.is_empty() {
                return t.to_owned();
            }
        }
        match sid {
            Some(s) if !s.is_empty() => s.chars().rev().take(8).collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect(),
            _ => String::new(),
        }
    }

    /// Drop the picker and its search state. Clearing `await_list` means a
    /// list reply still on the wire is dropped, not painted over whatever
    /// replaced the picker.
    fn close_picker(&mut self) {
        self.picker = None;
        self.pick = 0;
        self.picker_page = 0;
        self.picker_filter.clear();
        self.picker_query.clear();
        self.picker_shown_query.clear();
        self.picker_filter_at = Instant::now();
        self.picker_capped = false;
        self.await_list = false;
    }

    /// Drop every row of the current session (before a new session paints).
    pub fn reset_transcript(&mut self) {
        self.blocks.clear();
        self.cur_msg = None;
        self.cur_thought = None;
        self.turn_id = None;
        self.seg_off.clear();
        self.to_bottom();
        // A new session takes over; an outstanding /resume list reply must
        // not pop a picker over it when it finally lands.
        self.close_picker();
        self.epoch += 1;
    }

    fn push(&mut self, mut b: Block) -> usize {
        // A tool call joins the current run; a prompt or reply closes it.
        match b.kind {
            Kind::Tool => b.run = self.tool_run,
            Kind::User | Kind::Agent => self.tool_run += 1,
            _ => {}
        }
        self.blocks.push(b);
        if self.blocks.len() > crate::blocks::MAX_BLOCKS {
            let drop = self.blocks.len() - crate::blocks::MAX_BLOCKS;
            self.blocks.drain(..drop);
            if let Some(i) = self.cur_msg.as_mut() {
                *i = i.saturating_sub(drop);
            }
            if let Some(i) = self.cur_thought.as_mut() {
                *i = i.saturating_sub(drop);
            }
            self.epoch += 1;
        }
        self.blocks.len() - 1
    }

    /// The streaming reply block, created on first delta.
    fn current_msg(&mut self) -> usize {
        match self.cur_msg {
            Some(i) => i,
            None => {
                let i = self.push(Block::new(Kind::Agent));
                self.cur_msg = Some(i);
                i
            }
        }
    }

    /// The streaming reasoning block, created on first delta.
    fn current_thought(&mut self) -> usize {
        match self.cur_thought {
            Some(i) => i,
            None => {
                let i = self.push(Block::new(Kind::Thought));
                self.cur_thought = Some(i);
                i
            }
        }
    }

    pub fn note(&mut self, text: &str) {
        let mut b = Block::new(Kind::Sys);
        b.set_text(text);
        self.push(b);
    }

    pub fn note_err(&mut self, text: &str) {
        let mut b = Block::new(Kind::Err);
        b.set_text(text);
        self.push(b);
    }

    /// One restored tool row: the gateway history carries the tool's name only.
    fn tool_block(row: &Value) -> Block {
        let mut name = field_text(row, "tool_name");
        if name.is_empty() {
            name = field_text(row, "name");
        }
        if name.is_empty() {
            name = "tool".to_owned();
        }
        let mut b = Block::new(Kind::Tool);
        b.name = name.clone();
        b.context = name;
        b.status = Some(ToolStatus::Done);
        b
    }

    /// Replace the transcript with the tail of a resumed session.
    ///
    /// The display projection can be long; the panel only ever shows the
    /// last rows, so restoring the last [`RESUME_TAIL`] tail slots is enough
    /// and keeps first paint fast. A consecutive run of tool rows counts as
    /// one tail slot, so a tool-heavy session still restores the conversation
    /// above it instead of a wall of `● terminal` (issue #21 §4.5); every
    /// call stays in the run for the verbose view.
    pub fn load_transcript(&mut self, rows: &Value) {
        self.blocks.clear();
        self.cur_msg = None;
        self.cur_thought = None;
        self.turn_id = None;
        self.seg_off.clear();
        self.to_bottom();
        self.state = State::Idle;
        self.epoch += 1;
        let rows = match rows {
            Value::Array(a) => a,
            _ => return,
        };
        let mut tail: Vec<Block> = Vec::new(); // newest first
        let mut budget = RESUME_TAIL;
        let mut i = rows.len();
        while i > 0 && budget > 0 {
            i -= 1;
            let row = &rows[i];
            if !row.is_object() {
                continue;
            }
            let role = field_text(row, "role");
            // session.resume/session.history rows carry the gateway's message
            // shape: `content` (and `tool_name`), not the UI's `text`.
            let mut text = field_text(row, "content");
            if text.is_empty() {
                text = field_text(row, "text");
            }
            match role.as_str() {
                "user" => {
                    let mut b = Block::new(Kind::User);
                    b.set_text(&text);
                    tail.push(b);
                    budget = budget.saturating_sub(1);
                }
                "assistant" => {
                    if !text.trim().is_empty() {
                        let mut b = Block::new(Kind::Agent);
                        b.set_text(&text);
                        tail.push(b);
                        budget = budget.saturating_sub(1);
                    }
                }
                "tool" => {
                    // The whole consecutive run is one tail slot; every call
                    // stays in the run for the verbose view.
                    let mut run = Vec::new();
                    loop {
                        run.push(Self::tool_block(&rows[i]));
                        if i == 0 {
                            break;
                        }
                        let prev = &rows[i - 1];
                        if !prev.is_object() || field_text(prev, "role") != "tool" {
                            break;
                        }
                        i -= 1;
                    }
                    tail.extend(run);
                    budget = budget.saturating_sub(1);
                }
                _ => {}
            }
        }
        for b in tail.into_iter().rev() {
            self.push(b);
        }
    }

    fn update_meta(&mut self, res: &Value) {
        for key in ["info", "usage"] {
            let Some(src) = res.get(key).filter(|v| v.is_object()) else {
                continue;
            };
            if let Some(Value::String(m)) = src.get("model") {
                if !m.is_empty() {
                    self.model = m.clone();
                }
            }
            if let Some(used) = src.get("context_used").and_then(Value::as_f64) {
                self.ctx = used as i64;
            }
        }
    }

    /// Fetch the stored transcript for a resumed live session.
    fn request_history(&mut self, link: &mut dyn Link) {
        if let Some(sid) = self.session.sid.clone() {
            link.call_armed("session.history", json!({"session_id": sid}), "history");
        }
    }

    /// `session.create` with the shared timeout: /new and every fallback.
    pub fn create_session(&mut self, link: &mut dyn Link) {
        self.state = State::Starting;
        link.call_armed("session.create", json!({"source": "cli"}), "create");
    }

    /// `session.resume` with the shared timeout; the transcript is dropped
    /// before the round-trip, never carried across the swap.
    pub fn resume_session(&mut self, sid: &str, link: &mut dyn Link) {
        self.reset_transcript();
        // The picker title survives: the reply's marker wants it (only the
        // marker itself is dropped — zeroagent's resume_session).
        self.session_marker.clear();
        self.state = State::Starting;
        link.call_armed("session.resume", json!({"session_id": sid}), "resume");
    }

    /// The startup membership check answered (`zeroagent`'s
    /// `resume_checked`).
    ///
    /// Resume the row that still carries the stored id; an id the store no
    /// longer knows means the file is stale: clear it and start fresh
    /// instead of resuming or erroring. When the list came back at its limit
    /// the absence is inconclusive (rows may exist beyond the cap), so the
    /// resume is attempted and its own not_found path clears the file.
    pub fn resume_checked(&mut self, last: &str, res: &Value, link: &mut dyn Link) {
        let rows = res.get("sessions").filter(|v| v.is_array()).and_then(Value::as_array);
        let mut row: Option<&Value> = None;
        if let Some(rows) = rows {
            for r in rows {
                if session_row_sid(r) == Some(last) {
                    row = Some(r);
                    break;
                }
            }
        }
        match row {
            None => {
                if let Some(rows) = rows {
                    if rows.len() >= PICKER_LIMIT {
                        // list truncated: absence proves nothing, let resume decide
                        self.note("last session not listed · trying resume");
                        self.resume_session(last, link);
                        return;
                    }
                }
                clear_last_session(&self.last_session);
                self.note_err("last session gone · new session");
                self.state = State::Starting;
                self.create_session(link);
            }
            Some(row) => {
                let sid = session_row_sid(row).unwrap_or(last).to_owned();
                // a store key, validated against session.list
                self.session.stored_sid = Some(sid.clone());
                self.session_title = field_text(row, "title");
                self.note("resuming last session");
                self.resume_session(&sid, link);
            }
        }
    }

    /// One handler for every session request that never answered.
    ///
    /// A socket that stays open but stops replying must not leave the panel
    /// in `starting` or `pick`: each kind has a way out.
    pub fn on_timeout(&mut self, kind: &str, link: &mut dyn Link) {
        match kind {
            "resume" => {
                // The resume round-trip died silently (startup or picker swap).
                self.session.sid = None;
                self.session.stored_sid = None;
                self.session.ready = false;
                self.reset_transcript();
                self.session_title.clear();
                self.session_marker.clear();
                self.note_err("resume timed out · new session");
                self.create_session(link);
            }
            "check" => {
                // The membership list never answered; do not resume blind,
                // and leave last_session alone (it may still be valid next
                // start). The check itself is dead: a later one validates
                // against whatever the file holds then.
                self.resume_check = None;
                self.note_err("resume check timed out · new session");
                self.create_session(link);
            }
            "create" => {
                self.note_err("session create timed out · reconnecting");
                self.forget(link);
                self.state = State::Dead;
                link.close();
                link.reconnect();
            }
            "list" => {
                self.close_picker();
                self.note_err("session list timed out");
                self.state = State::Idle;
            }
            "history" => {
                self.note_err("transcript timed out");
                self.state = State::Idle;
            }
            _ => {}
        }
    }

    fn forget(&mut self, link: &mut dyn Link) {
        self.session.ready = false;
        self.session.sid = None;
        self.session.stored_sid = None;
        link.set_session(None, None, false);
    }

    /// Show the /resume picker from a `session.list` reply.
    ///
    /// Projection (issue #38): rows with an id, minus the current session's
    /// two ids; sessions with no conversation (`message_count == 0`, the
    /// cron-created rows that crowd the page) are hidden; the rest is sorted
    /// newest-active first with a visible recency. The gateway already
    /// returns last-active descending, but sorting here keeps the rule
    /// explicit and survives an order change; `started_at` is the fallback,
    /// the store id breaks ties, and a missing timestamp sorts last instead
    /// of masquerading as "now".
    pub fn show_picker(&mut self, res: &Value) {
        // The picker owns the keys now; no completion menu may sit over it.
        self.menu = None;
        let sessions = res.get("sessions").and_then(Value::as_array);
        let fetched = sessions.map_or(0, Vec::len);
        let filtered = !self.picker_filter.is_empty();
        let mut rows: Vec<Value> = sessions
            .map(|a| {
                a.iter()
                    .filter(|r| {
                        r.is_object()
                            && session_row_sid(r)
                                .filter(|sid| {
                                    Some(*sid) != self.session.stored_sid.as_deref()
                                        && Some(*sid) != self.session.sid.as_deref()
                                })
                                .is_some()
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        // A session with no messages has no transcript to resume; a row
        // whose count is unknown is kept — it is not evidence of an empty
        // session.
        rows.retain(|r| {
            !matches!(r.get("message_count"), Some(Value::Number(n)) if n.as_u64() == Some(0))
        });
        rows.sort_by(|a, b| {
            let ta = row_active_at(a).unwrap_or(f64::NEG_INFINITY);
            let tb = row_active_at(b).unwrap_or(f64::NEG_INFINITY);
            tb.partial_cmp(&ta)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    session_row_sid(a)
                        .unwrap_or_default()
                        .cmp(session_row_sid(b).unwrap_or_default())
                })
        });
        self.picker_capped = fetched >= PICKER_LIMIT;
        self.picker_shown_query = self.picker_query.clone();
        if rows.is_empty() {
            if filtered || self.picker_capped {
                // Keep the picker open on an empty result: a filter can be
                // widened with Backspace, and a capped page may have
                // resumable sessions beyond it. The note must not replace
                // the filter line or claim the whole store is empty.
                self.picker = Some(Vec::new());
                self.pick = 0;
                self.picker_page = 0;
                self.to_bottom();
                self.state = State::Pick;
            } else {
                self.close_picker();
                self.state = State::Idle;
                self.note_err(if fetched == 0 {
                    "no stored sessions"
                } else {
                    "no sessions with messages"
                });
            }
            return;
        }
        rows.shrink_to_fit();
        self.picker = Some(rows);
        self.pick = 0;
        self.picker_page = 0;
        self.to_bottom();
        self.state = State::Pick;
    }

    /// Re-issue the picker's `session.list` with the typed query once the
    /// filter has been idle for [`PICKER_DEBOUNCE`] (issue #38). The binary
    /// calls this once per loop tick; a request already in flight blocks a
    /// second one, so a keystroke burst is one request and replies cannot
    /// arrive out of order.
    pub fn poll_picker_filter(&mut self, link: &mut dyn Link) {
        if self.picker.is_none() || self.await_list {
            return;
        }
        if self.picker_filter == self.picker_shown_query {
            return;
        }
        if self.picker_filter_at.elapsed() < PICKER_DEBOUNCE {
            return;
        }
        self.picker_query = self.picker_filter.clone();
        self.await_list = true;
        self.state = State::Pick;
        link.call_armed(
            "session.list",
            picker_list_params(&self.picker_query),
            "list",
        );
    }

    /// The picker rows' `(id, title, message_count, recency)` for the
    /// renderer.
    pub fn picker_rows(&self) -> Vec<(String, String, String, String)> {
        let now = unix_now();
        let rows = self.picker.as_deref().unwrap_or(&[]);
        rows.iter()
            .map(|r| {
                let mut title = field_text(r, "title");
                if title.is_empty() {
                    title = "(untitled)".to_owned();
                }
                let count = match r.get("message_count") {
                    Some(Value::Number(n)) => n.to_string(),
                    _ => "?".to_owned(),
                };
                (
                    session_row_sid(r).unwrap_or_default().to_owned(),
                    title,
                    count,
                    recency_label(r, now),
                )
            })
            .collect()
    }

    /// Resume the picker row `self.pick` points at.
    pub fn resume_selected(&mut self, link: &mut dyn Link) {
        // Copy what the row says before the picker is dropped: the borrow
        // cannot outlive the reassignment below.
        let Some(rows) = self.picker.as_deref() else { return };
        if self.pick >= rows.len() {
            return;
        }
        if !self.session.ready {
            self.close_picker();
            self.state = State::Idle;
            self.note_err("gateway not ready");
            return;
        }
        let row = &rows[self.pick];
        let sid = session_row_sid(row).unwrap_or_default().to_owned();
        let mut title = field_text(row, "title");
        if title.is_empty() {
            title = "(untitled)".to_owned();
        }
        let row_title = field_text(row, "title");
        self.close_picker();
        self.to_bottom();
        if sid.is_empty() {
            self.note_err("session has no id");
            self.state = State::Idle;
            return;
        }
        // Drop the previous session's rows before the resume round-trip; the
        // resumed transcript replaces them when the reply lands. Waiting for
        // the reply would leave the old dialog on screen.
        self.forget(link);
        // a store key, straight from session.list
        self.session.stored_sid = Some(sid.clone());
        self.session_title = row_title;
        self.note(&format!("resuming: {}", title.chars().take(60).collect::<String>()));
        self.resume_session(&sid, link);
    }

    // ── gateway events in ──────────────────────────────────────────────
    /// A server→client request (method + id): `approval` / `clarify` inline,
    /// or anything else — which is answered `-32601`, because an empty `{}`
    /// result would look like success and let the agent act on an answer
    /// nobody gave.
    pub fn on_server_request(
        &mut self,
        id: u64,
        method: &str,
        params: &Value,
        link: &mut dyn Link,
    ) {
        if method == "approval" || method == "clarify" {
            self.on_request(method, params, Some(id), Via::Request, link);
        } else {
            self.note_err(&format!("{method} requested (unsupported)"));
            link.respond_err(id, -32601, &format!("no handler for {method} on this client"));
        }
    }

    /// A gateway event (method with no id) — the reducer.
    ///
    /// The wire shape is an envelope: `{"method": "event", "params":
    /// {"type": "message.delta", "payload": {…}}}` — zeroagent's `_on_rpc`
    /// unwraps it exactly here, and so does this entry: a `kind` of
    /// `"event"` carrying a `type` is unwrapped, anything else (the flow
    /// suite's direct calls, already-unwrapped shapes) is taken as-is.
    pub fn on_gateway_event(&mut self, kind: &str, pl: &Value, link: &mut dyn Link) {
        if kind == "event" {
            if let Some(Value::String(t)) = pl.get("type") {
                let payload = pl.get("payload").cloned().unwrap_or(Value::Null);
                return self.on_gateway_event(t, &payload, link);
            }
        }
        match kind {
            "message.start" => {
                let tid = pl.get("turn_id").and_then(Value::as_str).map(String::from);
                if tid.is_some() && tid == self.turn_id {
                    return; // re-sent frame of the turn we have
                }
                self.turn_id = tid;
                self.state = State::Working;
                self.cur_msg = None;
                // an interrupted turn's thought ends here
                self.cur_thought = None;
                self.seg_off.clear();
                self.tool_run += 1;
                let disp = field_text(pl, "display_text");
                if !disp.is_empty() {
                    self.note(&disp);
                }
            }
            "message.delta" => {
                let Some(t) = pl.get("text") else { return };
                // A null text is the segment boundary zeroagent drops; without
                // this it creates an empty agent row and leaves a tool.generating
                // placeholder stranded above the real tool row.
                if t.is_null() {
                    return;
                }
                let seg = pl.get("segment").and_then(Value::as_str).map(String::from);
                let off = pl.get("offset").and_then(Value::as_i64);
                let tid = pl
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or_else(|| self.turn_id.clone());
                if let (Some(seg), Some(off)) = (seg.clone(), off) {
                    let key = (tid.clone(), Some(seg));
                    let applied = *self.seg_off.get(&key).unwrap_or(&0);
                    if off < applied as i64 {
                        return; // already applied this chunk
                    }
                    let len = as_text(t).chars().count() as i64;
                    self.seg_off.insert(key, (off + len) as usize);
                }
                let t = as_text(t);
                let i = self.current_msg();
                self.blocks[i].add_chunk(&t);
                self.state = State::Working;
            }
            "thinking.delta" | "reasoning.delta" => {
                let Some(t) = pl.get("text") else { return };
                if as_text(t).is_empty() {
                    return;
                }
                // Buffered even when reasoning is hidden, so Tab can reveal
                // it afterwards instead of showing nothing.
                let t = as_text(t);
                let i = self.current_thought();
                self.blocks[i].add_chunk(&t);
            }
            "reasoning.available" => {
                let Some(t) = pl.get("text") else { return };
                let txt = as_text(t);
                if txt.is_empty() {
                    return;
                }
                // Same content as the reasoning.delta stream we already
                // rendered; update it in place instead of stacking a copy.
                match self.cur_thought {
                    Some(i) => self.blocks[i].set_text(&txt),
                    None => {
                        let i = self.push(Block::new(Kind::Thought));
                        self.blocks[i].set_text(&txt);
                        self.cur_thought = Some(i);
                    }
                }
            }
            "message.interim" => {
                let Some(t) = pl.get("text") else { return };
                let t = as_text(t);
                if t.is_empty() {
                    return;
                }
                let mut b = Block::new(Kind::Agent);
                b.set_text(&t);
                self.push(b);
            }
            "tool.generating" => {
                self.cur_thought = None;
                self.cur_msg = None;
                let mut b = Block::new(Kind::Tool);
                b.tool_id = None;
                b.name = pl.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned();
                b.context = field_text(pl, "context");
                b.status = Some(ToolStatus::Generating);
                self.push(b);
            }
            "tool.start" => {
                self.cur_thought = None;
                self.cur_msg = None;
                // a "generating" placeholder for this call becomes the real row
                if matches!(
                    self.blocks.last().map(|b| (&b.kind, &b.status)),
                    Some((Kind::Tool, Some(ToolStatus::Generating)))
                ) {
                    self.blocks.pop();
                }
                let tid = pl.get("tool_id").and_then(Value::as_str).map(String::from);
                // Re-sent start for a call already on screen: update, don't
                // duplicate.
                if let Some(tid) = &tid {
                    for b in self.blocks.iter_mut().rev() {
                        if b.kind == Kind::Tool && b.tool_id.as_deref() == Some(tid) {
                            b.status = Some(ToolStatus::Running);
                            b.version += 1;
                            return;
                        }
                    }
                }
                let mut b = Block::new(Kind::Tool);
                b.tool_id = tid;
                b.name = pl.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned();
                b.context = ["context", "preview", "args_text"]
                    .iter()
                    .map(|k| field_text(pl, k))
                    .find(|s| !s.is_empty())
                    .unwrap_or_default();
                b.status = Some(ToolStatus::Running);
                self.push(b);
            }
            "tool.complete" => {
                let tid = pl.get("tool_id").and_then(Value::as_str).map(String::from);
                // Newest first, then stop: a duplicate tool_id must not
                // rewrite every earlier row. A result with no matching start
                // still gets a row, so a lost tool output is never silently
                // invisible.
                let mut hit: Option<usize> = None;
                if let Some(tid) = &tid {
                    for (i, b) in self.blocks.iter().enumerate().rev() {
                        if b.kind == Kind::Tool && b.tool_id.as_deref() == Some(tid) {
                            hit = Some(i);
                            break;
                        }
                    }
                }
                let i = match hit {
                    Some(i) => i,
                    None => {
                        let mut b = Block::new(Kind::Tool);
                        b.tool_id = tid;
                        b.name =
                            pl.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned();
                        b.context = "(result with no start)".to_owned();
                        b.status = Some(ToolStatus::Running);
                        self.push(b)
                    }
                };
                let b = &mut self.blocks[i];
                b.status = Some(if tool_failed(pl) { ToolStatus::Failed } else { ToolStatus::Done });
                b.result = tool_result_text(pl);
                b.version += 1;
            }
            "message.complete" => {
                let status = field_text(pl, "status");
                let mut err = field_text(pl, "error");
                if err.is_empty() {
                    err = field_text(pl, "failure_reason");
                }
                let mut t = field_text(pl, "text");
                if t.is_empty() {
                    t = field_text(pl, "rendered");
                }
                if !t.is_empty() {
                    match self.cur_msg {
                        None => {
                            let mut b = Block::new(Kind::Agent);
                            b.set_text(&t);
                            self.push(b);
                        }
                        Some(i) => self.blocks[i].set_text(&t),
                    }
                }
                let r = field_text(pl, "reasoning");
                if !r.is_empty() && self.cur_thought.is_none() {
                    let i = self.push(Block::new(Kind::Thought));
                    self.blocks[i].set_text(&r);
                }
                let warn = field_text(pl, "warning");
                if !warn.is_empty() {
                    let warn = warn.chars().take(200).collect::<String>();
                    self.note_err(&warn);
                }
                if status == "error" || !err.is_empty() {
                    let err = if err.is_empty() { "turn failed".to_owned() } else { err };
                    self.note_err(&err.chars().take(200).collect::<String>());
                    self.state = State::Dead;
                } else if status == "interrupted" {
                    self.note_err("interrupted");
                    self.state = State::Idle;
                } else {
                    self.state = State::Idle;
                }
                self.cur_msg = None;
                self.cur_thought = None;
                self.turn_id = None;
                self.tool_run += 1;
            }
            "session.usage" => {
                let u = pl.get("usage");
                if let Some(obj) = u.filter(|v| v.is_object()) {
                    if let Some(Value::String(m)) = obj.get("model") {
                        if !m.is_empty() {
                            self.model = m.clone();
                        }
                    }
                    if let Some(cu) = obj.get("context_used").and_then(Value::as_f64) {
                        self.ctx = cu as i64; // a reported 0 is a real 0
                    }
                }
            }
            "error" => {
                let m = field_text(pl, "message");
                self.note_err(&m.chars().take(200).collect::<String>());
                self.state = State::Idle;
            }
            "session.reclaimed" => {
                self.forget(link);
                self.note_err("session reclaimed · re-creating");
                link.call("session.create", json!({"source": "cli"}));
            }
            "agent.step" => {
                self.state = State::Working;
                self.t0 = Instant::now(); // restart the status pulse phase
            }
            "approval.request" => {
                // canonical owner: an event, not a server request
                self.on_request("approval", pl, None, Via::Event, link);
            }
            "clarify.request" => {
                self.on_request("clarify", pl, None, Via::Event, link);
            }
            "approval.cancelled" | "approval.settled" | "clarify.settled" => {
                if self.pending.is_some() {
                    self.pending = None;
                    if self.state == State::Ask {
                        // never sit in ask with no prompt to answer
                        self.state = State::Working;
                    }
                    if kind.ends_with("cancelled") {
                        self.note_err(kind.replace('.', " ").as_str());
                    } else {
                        self.note(&kind.replace('.', " "));
                    }
                }
            }
            _ => {}
        }
    }

    /// Show an approval/clarify prompt (`zeroagent`'s `on_request`).
    pub fn on_request(
        &mut self,
        method: &str,
        pl: &Value,
        req_id: Option<u64>,
        via: Via,
        _link: &mut dyn Link,
    ) {
        let key = match req_id {
            Some(id) => id.to_string(),
            None => pl
                .get("prompt_id")
                .and_then(Value::as_str)
                .unwrap_or("req")
                .to_owned(),
        };
        // An approval/clarify must not stay hidden behind the /resume picker.
        self.menu = None;
        if self.picker.is_some() || self.await_list {
            self.close_picker();
            self.to_bottom();
        }
        self.pending = Some(Pending {
            key: key.clone(),
            method: method.to_owned(),
            id: req_id,
            via,
            prompt_id: pl.get("prompt_id").and_then(Value::as_str).map(String::from),
            generation: pl.get("execution_generation").cloned(),
            params: pl.clone(),
        });
        self.pick = 0;
        let mut b = Block::new(Kind::Req);
        b.name = key;
        if method == "approval" {
            let cmd = field_text(pl, "command");
            let cmd = cmd.chars().take(120).collect::<String>();
            b.context = if cmd.is_empty() {
                let d = field_text(pl, "description");
                d.chars().take(120).collect::<String>()
            } else {
                cmd
            };
            b.choices = pl
                .get("choices")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(as_text).collect())
                .unwrap_or_else(|| {
                    ["once", "session", "always", "deny"].iter().map(|s| s.to_string()).collect()
                });
            b.approval = true;
        } else {
            let questions = pl.get("questions").and_then(Value::as_array);
            let (ctx, choices, qid) = match questions {
                Some(qs) if !qs.is_empty() => {
                    let q = qs[0].as_object();
                    let ctx = q
                        .and_then(|o| o.get("question"))
                        .map(as_text)
                        .unwrap_or_default();
                    let ctx = ctx.chars().take(160).collect::<String>();
                    let choices = q
                        .and_then(|o| o.get("choices"))
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(as_text).collect::<Vec<_>>())
                        .unwrap_or_default();
                    let qid = q
                        .and_then(|o| o.get("qid"))
                        .map(as_text)
                        .filter(|s| !s.is_empty());
                    (ctx, choices, qid)
                }
                _ => {
                    // canonical single-question card
                    let ctx = field_text(pl, "question");
                    let ctx = ctx.chars().take(160).collect::<String>();
                    let choices = pl
                        .get("choices")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(as_text).collect())
                        .unwrap_or_default();
                    let qid = Some(
                        pl.get("prompt_id")
                            .and_then(Value::as_str)
                            .unwrap_or("q0")
                            .to_owned(),
                    );
                    (ctx, choices, qid)
                }
            };
            b.context = ctx;
            b.choices = choices;
            b.qid = qid;
        }
        self.push(b);
        self.state = State::Ask;
    }

    /// Answer the pending prompt (`zeroagent`'s `answer`): `None` sends the
    /// currently selected choice; a clarify with no choice sends "".
    pub fn answer(&mut self, choice: Option<&str>, link: &mut dyn Link) {
        let Some(req) = self.pending.clone() else { return };
        let pl = &req.params;
        let shown;
        if req.method == "approval" {
            let choices: Vec<String> = pl
                .get("choices")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(as_text).collect())
                .unwrap_or_else(|| {
                    ["once", "session", "always", "deny"].iter().map(|s| s.to_string()).collect()
                });
            let mut choice = choice
                .map(String::from)
                .unwrap_or_else(|| {
                    let i = self.pick.min(choices.len().saturating_sub(1));
                    choices[i].clone()
                });
            if !choices.iter().any(|c| *c == choice) {
                // never send an answer the server did not offer
                choice = "deny".to_owned();
            }
            match req.via {
                Via::Event => {
                    // zeroagent's gw_call carries the session id the gateway
                    // attributes the answer to.
                    link.call(
                        "approval.respond",
                        json!({
                            "session_id": self.session.sid,
                            "prompt_id": req.prompt_id,
                            "execution_generation": req.generation,
                            "choice": choice,
                        }),
                    );
                }
                Via::Request => {
                    let id = req.id.unwrap_or(0);
                    link.respond(id, json!({"choice": choice}));
                }
            }
            shown = choice;
        } else {
            let ans = choice.map(String::from).unwrap_or_default();
            match req.via {
                Via::Event => {
                    link.call(
                        "clarify.respond",
                        json!({
                            "session_id": self.session.sid,
                            "prompt_id": req.prompt_id,
                            "execution_generation": req.generation,
                            "answer": ans,
                        }),
                    );
                }
                Via::Request => {
                    let questions = pl.get("questions").and_then(Value::as_array);
                    let mut answers = serde_json::Map::new();
                    if let Some(qs) = questions {
                        if let Some(q) = qs.first().and_then(Value::as_object) {
                            if let Some(qid) = q.get("qid") {
                                answers.insert(as_text(qid), Value::from(ans.clone()));
                            }
                            // skipped questions answer null, so the agent is
                            // not left waiting on them
                            for extra in &qs[1..] {
                                if let Some(qid) =
                                    extra.as_object().and_then(|o| o.get("qid")).map(as_text)
                                {
                                    answers.entry(qid).or_insert(Value::Null);
                                }
                            }
                        }
                    }
                    let id = req.id.unwrap_or(0);
                    link.respond(id, json!({"answers": answers, "outcome": "submitted"}));
                }
            }
            // zeroagent records the given answer, or — when Enter confirmed
            // with no text — the 1-based digit that was selected.
            shown = choice
                .map(|s| s.to_owned())
                .unwrap_or_else(|| format!("{}", self.pick + 1));
        }
        for b in self.blocks.iter_mut() {
            if b.kind == Kind::Req && b.name == req.key {
                b.result = shown.clone();
                b.version += 1;
            }
        }
        self.pending = None;
        self.state = State::Working;
    }

    // ── responses in ───────────────────────────────────────────────────
    /// A correlated reply to one of our requests. `kind` is the watchdog
    /// name the request was armed with (the transport carries it back), so
    /// a `session.list` reply knows whether it was the startup resume-check
    /// or the /resume picker's list.
    pub fn on_response(&mut self, method: &str, kind: Option<&str>, reply: &Reply, link: &mut dyn Link) {
        match (method, reply) {
            // A session answer: the identity rules decide what is stored.
            ("session.create" | "session.resume", Reply::Result(res)) => {
                self.on_session_reply(method == "session.resume", res, link);
            }
            (who, Reply::Error { code, message })
                if who == "session.create" || who == "session.resume" =>
            {
                self.on_session_error(who, *code, message, link)
            }
            ("session.history", Reply::Error { code: _, message }) => {
                let m = message.chars().take(160).collect::<String>();
                self.note_err(&format!("transcript failed: {m}"));
                self.state = State::Idle;
            }
            ("session.list", Reply::Error { code: _, message }) => {
                if kind == Some("check") {
                    self.resume_check = None;
                    // The membership check itself failed (gateway error, bad
                    // params): do not resume blind, start fresh instead.
                    self.reset_transcript();
                    self.session_title.clear();
                    self.session_marker.clear();
                    self.note_err("resume check failed · new session");
                    self.create_session(link);
                } else {
                    self.close_picker();
                    let m = message.chars().take(160).collect::<String>();
                    self.note_err(&format!("session list failed: {m}"));
                    self.state = State::Idle;
                }
            }
            // Any other method's failure is surfaced attributed to it
            // (zeroagent's generic error row).
            (who, Reply::Error { code: _, message }) => {
                let m = message.chars().take(180).collect::<String>();
                self.note_err(&format!("{who} failed: {m}"));
                self.state = State::Idle;
            }
            ("session.history", Reply::Result(res)) => {
                self.load_transcript(&res.get("messages").cloned().unwrap_or(Value::Null));
                self.state = State::Idle;
                self.note("resumed · gateway");
            }
            ("session.list", Reply::Result(res)) => {
                if kind == Some("check") {
                    // The file is the truth about the session in use: a /new
                    // since the check was issued wrote a new store key, and
                    // the check reply is validated against the file's
                    // current key (zeroagent re-read the file on every
                    // connect). An empty file means nothing to resume:
                    // start fresh.
                    let recorded = self.resume_check.take();
                    let last = match self.last() {
                        Some(l) => l,
                        None => recorded.unwrap_or_default(),
                    };
                    if last.is_empty() {
                        self.note_err("last session gone · new session");
                        self.state = State::Starting;
                        self.create_session(link);
                    } else {
                        self.resume_checked(&last, res, link);
                    }
                    return;
                }
                if !self.await_list {
                    return; // cancelled with Esc: a late list reply
                }
                self.await_list = false;
                if self.picker_query != self.picker_filter {
                    // The filter moved while this reply was on the wire;
                    // poll_picker_filter issues the current text next tick.
                    // Painting the stale reply would show rows for the old
                    // query, or claim an empty store from a filtered miss.
                    return;
                }
                self.show_picker(res);
            }
            // A reply to something else we sent (prompt.submit): nothing to
            // draw, but it must not fall through into the event path.
            _ => {}
        }
    }

    /// A `session.create` / `session.resume` reply that carries a session id
    /// (`zeroagent`'s response block).
    fn on_session_reply(&mut self, is_resume: bool, res: &Value, link: &mut dyn Link) {
        let Some(Value::String(sid)) = res.get("session_id") else { return };
        // A duplicate create reply must not re-arm an already-live session.
        // A resume is allowed to replace the current one (the picker path).
        if !is_resume && self.session.sid.is_some() {
            return;
        }
        self.session.sid = Some(sid.clone());
        // session.resume answers with session_key/resumed (the store key);
        // session.create answers with stored_session_id. session_id is the
        // runtime id and must never become stored_sid: the picker filter and
        // last_session both need the key a restart can resume. When the
        // reply carries no store key we keep the one session.list already
        // validated (the resume was issued from it) — a store key, never a
        // runtime id.
        let stored = res
            .get("stored_session_id")
            .and_then(Value::as_str)
            .or_else(|| res.get("session_key").and_then(Value::as_str))
            .or_else(|| res.get("resumed").and_then(Value::as_str))
            .map(String::from)
            .or_else(|| self.session.stored_sid.clone());
        self.session.stored_sid = stored;
        self.session.ready = true;
        self.state = State::Idle;
        // The check is over: the session in use is this one, and the file
        // now carries its key (remember_session below), so any later
        // resume-check validates against that, not the recorded one.
        self.resume_check = None;
        link.set_session(self.session.sid.clone(), self.session.stored_sid.clone(), true);
        remember_session(&self.last_session, res);
        if is_resume {
            let msgs = res.get("messages").cloned().unwrap_or(Value::Null);
            self.update_meta(res);
            self.session_marker = self
                .marker_for(Some(&self.session_title), self.session.stored_sid.as_deref());
            if msgs.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
                self.load_transcript(&msgs);
                self.note("resumed · gateway");
            } else {
                // A live session reattached by the gateway can report no
                // display messages; session.history reads the stored
                // transcript for the live session.
                self.state = State::Starting;
                self.note("loading transcript…");
                self.request_history(link);
            }
        } else {
            self.session_title.clear();
            self.session_marker =
                self.marker_for(None, self.session.stored_sid.as_deref());
            self.note("connected · gateway");
        }
        // Without this the gateway treats us as a build older than
        // server→client requests and withdraws every approval/clarify
        // instead of sending it ("the attached client cannot answer").
        link.call("client.capabilities", json!({"server_requests": true}));
    }

    fn on_session_error(&mut self, who: &str, code: i64, message: &str, link: &mut dyn Link) {
        if who == "session.resume" {
            self.session.sid = None;
            self.session.stored_sid = None;
            self.session.ready = false;
            // The create fallback below is a different session; leaving the
            // resumed session's blocks on screen would show one session's
            // dialog while the client is in another.
            self.reset_transcript();
            self.session_title.clear();
            self.session_marker.clear();
            let low = message.to_lowercase();
            if code == 4001 || low.contains("runtime_coordination_required") {
                self.note_err("session busy · new session");
            } else if low.contains("not_found") || low.contains("not found") {
                clear_last_session(&self.last_session);
                self.note_err("last session gone · new session");
            } else {
                let m = message.chars().take(160).collect::<String>();
                self.note(&format!("resume failed: {m}"));
            }
            self.create_session(link);
            return;
        }
        // Any other armed request that failed (a session.create, say) is a
        // generic attributed row, and the panel leaves its wait.
        let m = message.chars().take(180).collect::<String>();
        self.note_err(&format!("{who} failed: {m}"));
        self.state = State::Idle;
    }

    // ── slash commands ─────────────────────────────────────────────────
    pub fn cmd_new(&mut self, link: &mut dyn Link) {
        if !self.session.ready || self.session.sid.is_none() {
            self.note_err("gateway not ready");
            return;
        }
        self.reset_transcript();
        self.session_title.clear();
        self.session_marker.clear();
        self.forget(link);
        self.note("new session");
        self.create_session(link);
    }

    pub fn cmd_resume(&mut self, link: &mut dyn Link) {
        self.menu = None;
        if !self.session.ready || self.session.sid.is_none() {
            self.note_err("gateway not ready");
            return;
        }
        self.state = State::Starting;
        // A fresh open starts from the plain listing, not the last filter.
        self.picker_filter.clear();
        self.picker_query.clear();
        self.picker_shown_query.clear();
        self.picker_filter_at = Instant::now();
        self.picker_capped = false;
        // Esc cancels the wait; a late reply is dropped
        self.await_list = true;
        link.call_armed("session.list", picker_list_params(""), "list");
    }

    pub fn cmd_help(&mut self) {
        let names: Vec<&str> = Command::ALL.iter().map(|c| c.name()).collect();
        self.note(&format!("commands: {}", names.join(" · ")));
    }

    pub fn cmd_quit(&mut self, link: &mut dyn Link) {
        self.stop = true;
        link.quit();
    }

    pub fn slash(&mut self, text: &str, link: &mut dyn Link) {
        // A slash command runs: the completion menu is gone (issue #27 §5).
        self.menu = None;
        let mut parts = text.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("").to_lowercase();
        let rest = parts.next().unwrap_or("").trim();
        let Some(command) = Command::parse(&cmd) else {
            self.note_err(&format!("unknown command: {cmd}"));
            return;
        };
        match command {
            Command::New | Command::Resume | Command::Setup | Command::Help
                if !rest.is_empty() =>
            {
                self.note_err(&format!("usage: {cmd} (no arguments)"));
            }
            Command::New => self.cmd_new(link),
            Command::Resume => self.cmd_resume(link),
            Command::Setup => {
                if self.state == State::Working {
                    self.note_err("streaming — /setup refused");
                } else {
                    self.setup_requested = true;
                }
            }
            Command::Help => self.cmd_help(),
            Command::Quit => self.cmd_quit(link),
        }
    }

    // ── input ──────────────────────────────────────────────────────────
    /// Send the prompt line (`zeroagent`'s `submit`).
    pub fn submit(&mut self, link: &mut dyn Link) {
        // A submitted line is no longer being edited: the menu closes whether
        // the line runs as a slash command or goes to the gateway.
        self.menu = None;
        let mut text = self.input.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let escaped = text.starts_with("//");
        if escaped {
            text = text[1..].to_owned(); // //text sends the literal "/text"
        }
        if self.pending.is_some() {
            if text.starts_with('/') && !escaped {
                self.note_err("finish the pending prompt first");
                self.input.clear();
                return;
            }
            let t = text.clone();
            self.answer(Some(&t), link);
            self.input.clear();
            return;
        }
        if self.picker.is_some() {
            // Same guard key() has: typed text must not slip past an open
            // picker into the gateway (the control socket can still send it).
            self.note_err("picker open — type to filter, ↑/↓ page, Enter resume, Esc cancel");
            self.input.clear();
            return;
        }
        if text.starts_with('/') && !escaped {
            self.slash(&text, link);
            self.input.clear();
            return;
        }
        if !self.session.ready {
            self.note_err("gateway not ready");
            return;
        }
        self.submissions += 1;
        let submission_id = format!(
            "th-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            self.submissions
        );
        let mut b = Block::new(Kind::User);
        b.set_text(&text);
        self.push(b);
        self.input.clear();
        self.to_bottom();
        self.state = State::Working;
        self.cur_msg = None;
        self.cur_thought = None;
        self.turn_id = None;
        self.seg_off.clear();
        self.t0 = Instant::now();
        link.call(
            "prompt.submit",
            json!({
                "session_id": self.session.sid,
                "submission_id": submission_id,
                "text": text,
            }),
        );
    }

    /// One key press (`zeroagent`'s `key`): `ch` is the char the input layer
    /// resolved (sym layer first) for `None`-named keys; the control socket
    /// passes the name and the binary resolves the char.
    pub fn key(&mut self, name: &str, ch: Option<char>, link: &mut dyn Link) {
        if self.picker.is_some() {
            match (name, ch) {
                ("KEY_ENTER", _) => self.resume_selected(link),
                ("KEY_ESC", _) => {
                    self.close_picker();
                    self.state = State::Idle;
                    self.note("resume cancelled");
                }
                ("KEY_BACKSPACE", _) => {
                    if self.picker_filter.pop().is_some() {
                        self.picker_filter_at = Instant::now();
                    }
                }
                ("KEY_UP", _) => {
                    self.picker_page = self.picker_page.saturating_sub(PICKER_ROWS);
                    self.pick = self.picker_page;
                }
                ("KEY_DOWN", _) => {
                    let rows = self.picker.as_deref().unwrap_or(&[]).len();
                    let last = (rows.saturating_sub(1) / PICKER_ROWS) * PICKER_ROWS;
                    self.picker_page = (self.picker_page + PICKER_ROWS).min(last);
                    self.pick = self.picker_page;
                }
                // Digits are a quick-select only while the filter is empty;
                // once text is typed they are ordinary filter characters, so
                // a title with a number in it stays searchable (issue #38).
                (_, Some(c)) if c.is_ascii_digit() && c != '0' && self.picker_filter.is_empty() => {
                    let idx = self.picker_page + (c as usize - '0' as usize) - 1;
                    if let Some(rows) = self.picker.as_ref() {
                        if idx < rows.len() {
                            self.pick = idx;
                        }
                    }
                }
                (_, Some(c)) if is_filter_char(c) => {
                    if self.picker_filter.chars().count() < PICKER_QUERY_MAX {
                        self.picker_filter.push(c);
                        self.picker_filter_at = Instant::now();
                    }
                }
                _ => {}
            }
            return;
        }
        // The dead state's way out: `s` opens the setup wizard. Other
        // printable keys still edit the input, so a prompt can be typed
        // once the gateway is back.
        if self.state == State::Dead && self.input.is_empty() && ch == Some('s') {
            self.setup_requested = true;
            return;
        }
        if self.pending.is_some() && name == "KEY_ENTER" {
            self.answer(None, link);
        } else if self.pending.is_some()
            && ch.map(|c| c.is_ascii_digit() && c != '0').unwrap_or(false)
        {
            self.pick = ch.unwrap() as usize - '0' as usize - 1;
            let key = self.pending.as_ref().unwrap().key.clone();
            for b in self.blocks.iter_mut() {
                if b.kind == Kind::Req && b.name == key {
                    b.version += 1;
                }
            }
        } else {
            // While the completion menu is open, its keys take precedence
            // over the panel's scroll/edit bindings (issue #27 §4). Enter
            // accepts the candidate and must not submit; Esc dismisses and
            // leaves the text alone.
            if self.menu.is_some() {
                match name {
                    "KEY_TAB" => {
                        self.menu_move(1);
                        return;
                    }
                    "KEY_SHIFT_TAB" => {
                        self.menu_move(-1);
                        return;
                    }
                    "KEY_UP" => {
                        self.menu_move(-1);
                        return;
                    }
                    "KEY_DOWN" => {
                        self.menu_move(1);
                        return;
                    }
                    "KEY_ENTER" => {
                        self.menu_accept();
                        return;
                    }
                    "KEY_ESC" => {
                        self.menu = None;
                        return;
                    }
                    _ => {}
                }
            }
            match name {
                "KEY_ENTER" => self.submit(link),
                "KEY_BACKSPACE" => {
                    self.input.pop();
                    self.refresh_menu();
                }
                "KEY_UP" => self.scroll_by(1),
                "KEY_DOWN" => self.scroll_by(-1),
                "KEY_PAGEUP" => self.scroll_by(self.body_rows as i64),
                "KEY_PAGEDOWN" => self.scroll_by(-(self.body_rows as i64)),
                "KEY_HOME" => {
                    let max = self.nlines.saturating_sub(self.body_rows);
                    self.anchor = max.saturating_sub(crate::blocks::MAX_SCROLL);
                }
                "KEY_END" => self.to_bottom(),
                "KEY_TAB" => {
                    self.verbose = !self.verbose;
                }
                // Shift-Tab is Tab's chord when no menu is open: the details
                // toggle keeps working exactly as before issue #27.
                "KEY_SHIFT_TAB" => {
                    self.verbose = !self.verbose;
                }
                "KEY_ESC" if self.await_list => {
                    // /resume's list is still outstanding: cancel it rather
                    // than leaving the panel in a wait no reply may ever end.
                    self.await_list = false;
                    self.state = State::Idle;
                    self.note("resume list cancelled");
                }
                "KEY_ESC" => self.input.clear(),
                _ => {
                    if let Some(c) = ch {
                        self.input.push(c);
                        self.refresh_menu();
                    }
                }
            }
        }
    }

    // ── control socket ─────────────────────────────────────────────────
    /// Apply one control-socket command (`zeroagent`'s `ctl_cmd`), split out
    /// of the socket reader so it can be exercised without a socket.
    pub fn ctl_cmd(&mut self, cmd: &Value, link: &mut dyn Link) {
        let c = cmd.get("cmd").and_then(Value::as_str).unwrap_or_default();
        let v = cmd.get("value");
        match c {
            "text" => {
                let s = v.map(as_text).unwrap_or_default();
                self.input.push_str(&s);
                self.refresh_menu();
            }
            "key" => {
                let name = v.map(as_text).unwrap_or_default().to_uppercase();
                // The binary's control thread resolves the char through the
                // device sym map and carries it in `ch`; the builtin layers
                // stay the fallback (single-character names only).
                let ch = cmd
                    .get("ch")
                    .and_then(Value::as_str)
                    .and_then(|s| s.chars().next())
                    .or_else(|| char_of_key_name(&name));
                self.key(&name, ch, link);
            }
            "submit" => self.submit(link),
            "answer" => {
                let choice = v.filter(|x| !x.is_null()).map(as_text);
                self.answer(choice.as_deref(), link);
            }
            "scroll" => {
                // Positive scrolls up (the old `scroll += d`), clamped so an
                // unclamped viewport cannot blank the body.
                let d = v.and_then(Value::as_i64).unwrap_or(0);
                self.scroll_by(d);
            }
            "thought" | "verbose" => {
                // Python's `bool(v)`: null/false/0/""/[] are off, anything
                // else on — including the number 1. `thought` is the old
                // name of the one details toggle (issue #21).
                self.verbose = v.map(truthy).unwrap_or(false);
            }
            "quit" => self.stop = true, // let the loop unwind its own tasks
            other => {
                self.note_err(&format!("ctl: unknown command {other:?}"));
            }
        }
    }

    /// A one-line note from the transport (`Event::Note`).
    pub fn on_note(&mut self, text: &str) {
        self.note(text);
    }

    /// The dial succeeded (`Event::Connected`): a fresh connection means a
    /// fresh session, resolved by whichever request `connect` issues.
    pub fn on_connected(&mut self) {
        self.session.sid = None;
        self.session.stored_sid = None;
        self.session.ready = false;
        self.state = State::Starting;
    }

    /// The reader ended or a send failed: the session is gone and the
    /// reconnect loop must take over (`zeroagent`'s `closed`/`sendfail`).
    pub fn on_closed(&mut self, err: Option<&str>, link: &mut dyn Link) {
        if let Some(e) = err {
            self.note_err(e);
        }
        self.forget(link);
        self.state = State::Dead;
        link.reconnect();
    }

    pub fn on_sendfail(&mut self, text: &str, link: &mut dyn Link) {
        self.note_err(text);
        self.forget(link);
        self.state = State::Dead;
        link.reconnect();
    }

    /// `Event::ReconnectFailed`: a note, and stay down.
    pub fn on_reconnect_failed(&mut self, reason: &str) {
        self.note_err(reason);
        self.state = State::Dead;
    }
}

/// Characters the picker's filter line accepts: printable ASCII and space.
/// `query` is a substring over the title, and this is the text a keypad can
/// produce; control keys stay bindings.
fn is_filter_char(c: char) -> bool {
    c.is_ascii_graphic() || c == ' '
}

/// The `session.list` params for the picker: the stored scope, the raised
/// cap, and `query` only when the filter has text — an empty query is not
/// the same request as the plain listing the gateway's `picker` flag wants.
fn picker_list_params(query: &str) -> Value {
    let mut params = json!({"scope": "stored", "limit": PICKER_LIMIT, "picker": true});
    if !query.is_empty() {
        params["query"] = Value::String(query.to_owned());
    }
    params
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The timestamp the picker sorts and labels a row by: `last_active_at`,
/// with `started_at` as the fallback when the former is null or absent.
fn row_active_at(row: &Value) -> Option<f64> {
    row.get("last_active_at")
        .and_then(Value::as_f64)
        .or_else(|| row.get("started_at").and_then(Value::as_f64))
}

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// A compact age for a picker row (issue #38 §2): `now`, `5m`, `2h`, `3d`,
/// then the UTC calendar day (`Dec 17`). A future timestamp clamps to `now`
/// rather than reading as negative, and a missing one is `—` (sorted last).
fn recency_label(row: &Value, now: f64) -> String {
    let Some(ts) = row_active_at(row) else {
        return "—".to_owned();
    };
    let age = (now - ts).max(0.0);
    if age < 60.0 {
        return "now".to_owned();
    }
    if age < 3_600.0 {
        return format!("{}m", (age / 60.0) as u64);
    }
    if age < 86_400.0 {
        return format!("{}h", (age / 3_600.0) as u64);
    }
    if age < 7.0 * 86_400.0 {
        return format!("{}d", (age / 86_400.0) as u64);
    }
    let (_, month, day) = civil_from_days((ts / 86_400.0).floor() as i64);
    format!("{} {}", MONTHS[(month - 1) as usize], day)
}

/// Howard Hinnant's `civil_from_days`: UTC year, month (1-12) and day from a
/// Unix day count. The older-than-a-week label needs a calendar day, and the
/// panel has no locale or timezone database to ask.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (y + i64::from(m <= 2), m, d)
}

/// Python truthiness over a JSON value (`bool(v)` in `ctl_cmd`).
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The char a control-socket key name types, for `{"cmd":"key"}`: the sym
/// layer is the device's business (the binary passes real `ch`), so this is
/// the builtin fallback only — enough to drive digits, Enter and the arrows
/// remotely.
fn char_of_key_name(name: &str) -> Option<char> {
    let c = name.strip_prefix("KEY_")?;
    let mut it = c.chars();
    let first = it.next()?;
    if it.next().is_some() {
        return None; // multi-char names (ENTER, BACKSPACE, …) type nothing
    }
    if first.is_ascii_alphanumeric() {
        Some(first.to_ascii_lowercase())
    } else {
        None
    }
}

// The ported session-flow suite: always compiled, so the `session_flow`
// binary can run it and print the harness output (a `#[cfg(test)]` module
// would be invisible to the binary and the CI run could not paste it).
pub mod flow;
#[cfg(test)]
mod tests;
