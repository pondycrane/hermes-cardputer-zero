//! Printable coercion for contract fields — `zeroagent`'s `as_text`.
//!
//! A `message.complete.text` (or a tool `result`) may arrive typed
//! `str | JsonValue`; calling `.strip()` on a list would have killed the
//! Python render loop, and the Rust port will not do it either. `as_text`
//! turns any value into something printable, with Python-compatible
//! `json.dumps` formatting for the container cases so the parity tests can
//! compare strings directly.

/// The slice of JSON the contract can put in a render path.
///
/// Object keys keep insertion order (Python dicts do); floats are `f64`.
#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

/// `zeroagent`'s `as_text`: `None` → `""`, strings verbatim, numbers via
/// `str()` (so a bare `True` prints Python-style, bools being ints), anything
/// else via `json.dumps(…, ensure_ascii=False)`.
pub fn as_text(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => String::new(),
        JsonValue::Str(s) => s.clone(),
        JsonValue::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        JsonValue::Int(n) => n.to_string(),
        JsonValue::Float(f) => py_float_repr(*f),
        JsonValue::List(items) => {
            let parts: Vec<String> = items.iter().map(dumps).collect();
            format!("[{}]", parts.join(", "))
        }
        JsonValue::Object(entries) => {
            let parts: Vec<String> = entries
                .iter()
                .map(|(k, v)| format!("{}: {}", dumps(&JsonValue::Str(k.clone())), dumps(v)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn dumps(v: &JsonValue) -> String {
    match v {
        // json.dumps always quotes, even the strings as_text returns bare,
        // prints booleans JSON-style, and nulls as null — as_text's
        // Python-style spellings only happen for a value arriving as the
        // field itself.
        JsonValue::Str(s) => json_quote(s),
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Null => "null".to_owned(),
        other => as_text(other),
    }
}

/// JSON string escaping, `ensure_ascii=False`: shortcuts for the C0 escapes
/// CPython emits, `\u00xx` for the rest below 0x20, everything printable
/// left as-is.
fn json_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Python's `str(float)`: shortest round-trip, but `2.0` prints as `"2.0"`
/// and the exponent form starts at 1e16 / below 1e-4 — Rust's `{}` gives
/// `"2"` and `"0.00001"` for the same values.
fn py_float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".to_owned();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    let abs = f.abs();
    if f != 0.0 && (abs >= 1e16 || abs < 1e-4) {
        // Exponent form, CPython style: mantissa, e, signed 2+-digit
        // exponent — repr(1e16) = '1e+16', repr(0.00001) = '1e-05'.
        let s = format!("{f:e}"); // "1e16" / "1.5e-5"
        let (mantissa, exp) = s.split_once('e').unwrap();
        let exp: i32 = exp.parse().unwrap();
        return format!("{mantissa}e{}{:02}", if exp < 0 { "-" } else { "+" }, exp.abs());
    }
    if f.fract() == 0.0 && abs < 1e16 {
        return format!("{f:.1}");
    }
    format!("{f}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_and_strings_pass_through() {
        assert_eq!(as_text(&JsonValue::Null), "");
        assert_eq!(as_text(&JsonValue::Str("hello".into())), "hello");
        assert_eq!(as_text(&JsonValue::Str("  padded  ".into())), "  padded  ");
    }

    #[test]
    fn numbers_use_python_str() {
        assert_eq!(as_text(&JsonValue::Int(-7)), "-7");
        // A bare bool arrives as a Python bool — an int subclass — so
        // str() gives "True"; JSON containers print JSON-style.
        assert_eq!(as_text(&JsonValue::Bool(true)), "True");
        assert_eq!(as_text(&JsonValue::Bool(false)), "False");
        assert_eq!(as_text(&JsonValue::List(vec![JsonValue::Bool(true)])), "[true]");
        assert_eq!(as_text(&JsonValue::Float(2.5)), "2.5");
        assert_eq!(as_text(&JsonValue::Float(2.0)), "2.0");
        assert_eq!(as_text(&JsonValue::Float(0.00001)), "1e-05");
        assert_eq!(as_text(&JsonValue::Float(1e16)), "1e+16");
    }

    #[test]
    fn containers_match_json_dumps_defaults() {
        let v = JsonValue::List(vec![
            JsonValue::Int(1),
            JsonValue::Str("a\"b".into()),
            JsonValue::Object(vec![("k".into(), JsonValue::Bool(true))]),
        ]);
        assert_eq!(as_text(&v), "[1, \"a\\\"b\", {\"k\": true}]");
        // nulls inside containers are JSON nulls; a bare null is "".
        assert_eq!(
            as_text(&JsonValue::List(vec![JsonValue::Null])),
            "[null]"
        );
        assert_eq!(as_text(&JsonValue::Null), "");
    }

    #[test]
    fn non_ascii_is_not_escaped() {
        let v = JsonValue::Str("中文 ok".into());
        assert_eq!(as_text(&JsonValue::List(vec![v.clone()])), "[\"中文 ok\"]");
        assert_eq!(as_text(&v), "中文 ok");
    }
}
