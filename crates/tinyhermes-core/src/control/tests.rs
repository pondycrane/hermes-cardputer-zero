//! The socket against a real temp path, and the lock against a real flock.

use super::*;
use std::os::unix::net::UnixStream;
use std::thread;

fn tmp(name: &str) -> String {
    format!("/tmp/tinyhermes-ctl-test-{}-{name}", std::process::id())
}

#[test]
fn socket_is_private_and_answers_ok() {
    let path = tmp("sock");
    let ctl = Control::open(&path).expect("bind");
    let mode = std::os::unix::fs::PermissionsExt::mode(
        &std::fs::metadata(&path).unwrap().permissions(),
    ) & 0o777;
    assert_eq!(mode, 0o600, "the socket is private from the instant it exists");

    let client_path = path.clone();
    let client = thread::spawn(move || {
        let mut s = UnixStream::connect(&client_path).unwrap();
        s.write_all(b"{\"cmd\":\"text\",\"value\":\"hi\"}\n{\"cmd\":\"submit\"}\n").unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).ok();
        reply
    });
    let cmds = ctl.read_commands();
    assert_eq!(cmds.len(), 2, "{cmds:?}");
    assert_eq!(cmds[0]["cmd"], "text");
    assert_eq!(cmds[0]["value"], "hi");
    assert_eq!(cmds[1]["cmd"], "submit");
    assert_eq!(client.join().unwrap(), "ok\n");

    // a second bind over a live socket unlinks the stale file and succeeds
    // (UnixListener does not unlink on drop; the client unlinks, exactly as
    // zeroagent's start_ctl does)
    drop(ctl);
    let ctl = Control::open(&path).expect("rebind over a stale path");
    drop(ctl);
    std::fs::remove_file(&path).unwrap();
    assert!(std::fs::metadata(&path).is_err());
}

#[test]
fn malformed_lines_are_dropped_not_applied() {
    let path = tmp("sock2");
    let ctl = Control::open(&path).unwrap();
    let client_path = path.clone();
    let client = thread::spawn(move || {
        let mut s = UnixStream::connect(&client_path).unwrap();
        s.write_all(b"not json\n{\"no_cmd\":1}\n{\"cmd\":\"quit\"}\n").unwrap();
        let mut r = String::new();
        s.read_to_string(&mut r).ok();
        r
    });
    let cmds = ctl.read_commands();
    assert_eq!(cmds.len(), 1, "only the well-formed object survives: {cmds:?}");
    assert_eq!(cmds[0]["cmd"], "quit");
    client.join().unwrap();
}

#[test]
fn lock_refuses_a_second_holder() {
    let path = tmp("lock");
    let first = InstanceLock::acquire(&path).expect("first");
    let mode = std::os::unix::fs::PermissionsExt::mode(
        &std::fs::metadata(&path).unwrap().permissions(),
    ) & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), std::process::id().to_string());
    let second = InstanceLock::acquire(&path);
    assert!(second.is_err(), "the second writer must refuse");
    assert!(second.unwrap_err().contains("already running"));
    drop(first);
    let third = InstanceLock::acquire(&path).expect("the lock frees on exit");
    drop(third);
    let _ = std::fs::remove_file(&path);
}
