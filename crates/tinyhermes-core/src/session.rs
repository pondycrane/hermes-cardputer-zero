//! `last_session` and the session-identity helpers — the port of
//! `zeroagent`'s `read_last_session` / `write_last_session` /
//! `clear_last_session` / `remember_session` / `session_row_sid`
//! (issue #10, P4).
//!
//! The rules this phase must get right, from zeroagent and the issue:
//!
//! - a `local-…` id is a **store key**, not a bug: `session.create` answers
//!   with `session_id` and `stored_session_id` holding the same `local-…`
//!   value, and those ids appear in `session.list` and resume. The defect
//!   to avoid is *which* id is persisted, not its shape.
//! - only a store key may be persisted: a runtime id in `last_session`
//!   cannot be resumed after a restart, so when the reply carries no store
//!   key we simply do not write — the old value stays what the next start
//!   resumes.
//! - the file is one id, 0600, written by atomic replace; a corrupt file is
//!   not a credential — losing it costs one new session — and a
//!   whitespace-laden file is refused, never half-resumed.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Oldest id the file accepts (`len(sid) < 8` in zeroagent).
pub const MIN_ID: usize = 8;
/// Longest id the file accepts (`len(sid) > 128` in zeroagent).
pub const MAX_ID: usize = 128;

/// `zeroagent`'s `read_last_session`: one id, `0600`, else `None`.
///
/// A file with inner whitespace (`"store-x\nstore two"`) is refused, not
/// trimmed: a half-written or doubled file must not yield an id that looks
/// valid and resumes the wrong session.
pub fn read_last_session(path: &Path) -> Option<String> {
    let data = fs::read(path).ok()?;
    let text = String::from_utf8(data).ok()?;
    // f.read(256): the first 256 *characters*, then strip. Lengths below are
    // character counts, like Python's len() on str.
    let sid: String = text.chars().take(256).collect();
    let sid = sid.trim();
    let chars = sid.chars().count();
    if sid.is_empty() || chars < MIN_ID || chars > MAX_ID {
        return None;
    }
    if sid.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    Some(sid.to_owned())
}

/// `zeroagent`'s `write_last_session`: atomic replace, mode 0600, one id and
/// a newline. Failures are swallowed — losing it costs one new session.
pub fn write_last_session(path: &Path, sid: &str) {
    if sid.is_empty() {
        return;
    }
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let tmp: PathBuf = dir.join(format!(".{}.tmp{}", file_name(path), std::process::id()));
    let ok = (|| -> std::io::Result<()> {
        // 0700: create_dir_all cannot set the mode, so repair it after.
        fs::create_dir_all(&dir)?;
        let _ = fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(format!("{}\n", sid).as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })()
    .is_ok();
    if !ok {
        let _ = fs::remove_file(&tmp);
    }
}

/// `zeroagent`'s `clear_last_session`: the file is gone, or nothing.
pub fn clear_last_session(path: &Path) {
    let _ = fs::remove_file(path);
}

/// Persist the store key a session reply carried, never a runtime id
/// (`zeroagent`'s `remember_session`).
///
/// `session.resume` answers with `session_key` (and `resumed`),
/// `session.create` with `stored_session_id`. A reply with none of them
/// writes nothing — the previous value stays what the next start resumes.
pub fn remember_session(path: &Path, res: &Value) {
    let sid = res
        .get("stored_session_id")
        .and_then(Value::as_str)
        .or_else(|| res.get("session_key").and_then(Value::as_str))
        .or_else(|| res.get("resumed").and_then(Value::as_str));
    if let Some(sid) = sid {
        if !sid.is_empty() {
            write_last_session(path, sid);
        }
    }
}

/// The stored session id from a `session.list` row (`zeroagent`'s
/// `session_row_sid`).
///
/// `session.list` rows are store-scope; `id` is the key to resume. A row may
/// also carry a `session_id` from a previous gateway run, and resuming that
/// runtime id lands in the wrong (often empty) session. Prefer the stored
/// keys and fall back to `session_id` only when nothing else exists.
pub fn session_row_sid(row: &Value) -> Option<&str> {
    for key in ["id", "session_key", "resolved_id", "session_id"] {
        if let Some(Value::String(v)) = row.get(key) {
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

/// The automated-source deny-list every other Hermes picker applies
/// (`hermes_cli/sessions_cmd.py`, `_AUTOMATED_SOURCES`; Desktop's picker
/// reads the same rows through the REST endpoint). A row from one of these
/// is a job run, a webhook or a tool call — not a conversation to resume.
pub const AUTOMATED_SOURCES: [&str; 6] = ["cron", "webhook", "push", "kanban", "tool", "oneshot"];

/// Whether a `session.list` row is a human conversation the picker may
/// offer (issue #40).
///
/// Mirrors the CLI's human list: the source must not be automated, and the
/// row must carry at least one message. A row whose `message_count` is
/// absent is kept — an unknown count is not evidence of an empty session.
///
/// This is the picker's rule only. `resume_checked` must **not** apply it:
/// the startup check has to see a stored id whose row is automated, or
/// [`clear_last_session`] would silently discard the session the user
/// resumed last.
pub fn resumable_row(row: &Value) -> bool {
    let source = row.get("source").and_then(Value::as_str).unwrap_or_default();
    if AUTOMATED_SOURCES.contains(&source) {
        return false;
    }
    !matches!(
        row.get("message_count"),
        Some(Value::Number(n)) if n.as_f64().is_some_and(|count| count < 1.0)
    )
}

/// Adopt the Python client's `last_session` on first run: the file this
/// client reads (`~/.config/tinyhermes/last_session`) is empty until the
/// first session, but a device that ran `zeroagent` has a valid store key in
/// `~/.config/zeroagent/last_session`. Copy it once (validated by the same
/// rules) so resume-on-launch continues the real session.
pub fn migrate_legacy(legacy: &Path, path: &Path) {
    if read_last_session(path).is_some() {
        return;
    }
    if let Some(sid) = read_last_session(legacy) {
        write_last_session(path, &sid);
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "last_session".to_owned())
}

#[cfg(test)]
mod tests;
