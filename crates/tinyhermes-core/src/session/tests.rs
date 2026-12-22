//! The `last_session` rules, over a temp directory (the port of the
//! `last_session round-trip through the real path` block in the Python
//! harness; the same assertions live in the ported flow suite too).

use super::*;
use serde_json::json;

/// One temp dir per test: the tests run in parallel threads of one process,
/// and a shared name would let one test's cleanup delete another's file.

/// The sandbox-safe temp base: bazel's `TEST_TMPDIR` (isolated per test
/// action) when present, the system temp dir otherwise.
fn base() -> PathBuf {
    // /tmp: the sandbox allows writes there (the control-socket tests bind
    // in it), and bazel's TEST_TMPDIR turned out to be intermittently
    // unwritable under the linux-sandbox.
    std::env::temp_dir()
}

fn dir() -> PathBuf {
    let tag = std::thread::current().name().unwrap_or("t").replace("::", "-");
    let tag = format!("{tag}-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0));
    let d = base()
        .join(format!("tinyhermes-session-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn write_is_atomic_0600_and_reads_back() {
    let d = dir();
    fs::create_dir_all(&d).unwrap();
    let p = d.join("last_session");
    write_last_session(&p, "store-round-1234");
    assert_eq!(read_last_session(&p).as_deref(), Some("store-round-1234"));
    assert_eq!(mode_of(&p), 0o600);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn rules_reject_short_long_and_whitespace_ids() {
    let d = dir();
    fs::create_dir_all(&d).unwrap();
    let p = d.join("last_session");
    for (content, why) in [
        ("short", "too short"),
        (&"x".repeat(129), "too long"),
        ("store-round-1234\nstore two", "whitespace-laden"),
        ("", "empty"),
    ] {
        fs::write(&p, content).unwrap();
        assert_eq!(read_last_session(&p), None, "{why}");
    }
    // the 128-char cap holds: a 200-char id is refused, a 100-char one is
    // fine (the file is read through Python's 256-char window either way)
    fs::write(&p, "a".repeat(200)).unwrap();
    assert_eq!(read_last_session(&p), None);
    fs::write(&p, "a".repeat(100)).unwrap();
    assert!(read_last_session(&p).is_some());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn clear_removes_the_file() {
    let d = dir();
    fs::create_dir_all(&d).unwrap();
    let p = d.join("last_session");
    write_last_session(&p, "store-gone-123");
    clear_last_session(&p);
    assert!(!p.exists());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn remember_session_persists_only_store_keys() {
    let d = dir();
    fs::create_dir_all(&d).unwrap();
    let p = d.join("last_session");
    clear_last_session(&p);
    // a runtime id alone is never written
    remember_session(&p, &json!({"session_id": "runtime-12345678"}));
    assert!(!p.exists());
    // stored_session_id wins; empty reply keeps the old value
    remember_session(&p, &json!({"stored_session_id": "store-abc12345",
                                 "session_id": "runtime-12345678"}));
    assert_eq!(read_last_session(&p).as_deref(), Some("store-abc12345"));
    remember_session(&p, &json!({"session_key": "store-key-99"}));
    assert_eq!(read_last_session(&p).as_deref(), Some("store-key-99"));
    remember_session(&p, &json!({}));
    assert_eq!(read_last_session(&p).as_deref(), Some("store-key-99"));
    // resumed (a resume reply's store key) is persisted too
    remember_session(&p, &json!({"session_id": "runtime-x", "resumed": "store-resumed-1"}));
    assert_eq!(read_last_session(&p).as_deref(), Some("store-resumed-1"));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn session_row_sid_prefers_the_store_keys() {
    let row = json!({"session_id": "runtime-old", "id": "store-key"});
    assert_eq!(session_row_sid(&row), Some("store-key"));
    let row = json!({"session_key": "store-k2", "session_id": "runtime-old"});
    assert_eq!(session_row_sid(&row), Some("store-k2"));
    let row = json!({"resolved_id": "store-r", "session_id": "runtime-old"});
    assert_eq!(session_row_sid(&row), Some("store-r"));
    // only a runtime id: the fallback, exactly zeroagent's
    let row = json!({"session_id": "runtime-only"});
    assert_eq!(session_row_sid(&row), Some("runtime-only"));
    // no id at all
    assert_eq!(session_row_sid(&json!({"title": "no id"})), None);
    assert_eq!(session_row_sid(&json!({"id": ""})), None);
}

#[test]
fn resumable_row_mirrors_the_cli_human_list() {
    // Every automated source is denied, whatever its message count.
    for source in AUTOMATED_SOURCES {
        assert!(
            !resumable_row(&json!({"source": source, "message_count": 5})),
            "{source} is a job run, not a conversation"
        );
    }
    // A human row survives; an unknown source is not evidence of a job.
    assert!(resumable_row(&json!({"source": "local", "message_count": 2})));
    assert!(resumable_row(&json!({"source": "telegram", "message_count": 69})));
    assert!(resumable_row(&json!({"title": "no source"})));
    // The message floor: anything below one is empty, a missing count is kept.
    assert!(!resumable_row(&json!({"source": "local", "message_count": 0})));
    assert!(!resumable_row(&json!({"source": "local", "message_count": 0.0})));
    assert!(resumable_row(&json!({"source": "local"})));
    assert!(resumable_row(&json!({"source": "local", "message_count": 1})));
}

#[test]
fn legacy_file_is_adopted_once() {
    let d = dir();
    fs::create_dir_all(&d).unwrap();
    let legacy = d.join("zeroagent_last");
    let ours = d.join("tinyhermes_last");
    fs::write(&legacy, "store-legacy-01\n").unwrap();
    migrate_legacy(&legacy, &ours);
    assert_eq!(read_last_session(&ours).as_deref(), Some("store-legacy-01"));
    // an existing file of ours wins; the legacy one is left alone
    write_last_session(&ours, "store-ours-123");
    migrate_legacy(&legacy, &ours);
    assert_eq!(read_last_session(&ours).as_deref(), Some("store-ours-123"));
    // an invalid legacy file is not adopted
    let ours2 = d.join("tinyhermes_last2");
    fs::write(&legacy, "bad").unwrap();
    migrate_legacy(&legacy, &ours2);
    assert!(!ours2.exists());
    let _ = fs::remove_dir_all(&d);
}
