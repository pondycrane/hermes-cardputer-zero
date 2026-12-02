//! The control socket: one JSON object per line at `/tmp/tinyhermes.sock`
//! (0600, created under a 0177 umask so the socket is private from the
//! instant it exists), with the pidfile, the single-writer lock and the log
//! alongside (issue #10, P4).
//!
//! The protocol is zeroagent's — `{"cmd":"text","value":…}`,
//! `{"cmd":"key","value":"KEY_UP"}`, `{"cmd":"submit"}`, `{"cmd":"answer",
//! "value":"once"}`, `{"cmd":"scroll","value":-1}`,
//! `{"cmd":"thought","value":false}`, `{"cmd":"quit"}` — so `zremote`'s
//! driving surface (`text` `key` `submit` `answer` `scroll` `thought` `say`
//! `wait` `shell`) carries over unchanged; the app keeps `quit` too.
//! `thought` is the old name of the one details toggle and still works;
//! `verbose` is its new name (issue #21).
//!
//! The payload arrives on the socket, never argv: a prompt can contain a
//! token, and `ps` on either host must not show it.

use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixListener;
use std::time::Duration;

use serde_json::Value;

/// How long one control client may take to finish its line.
const READ_DEADLINE: Duration = Duration::from_millis(500);
/// The largest payload one connection may deliver.
const MAX_PAYLOAD: usize = 64 * 1024;

/// The bound socket. Drop closes the listener; the path is unlinked by the
/// caller's cleanup (or by the next `open`, over a stale file).
pub struct Control {
    listener: UnixListener,
    pub path: String,
}

impl Control {
    /// Bind `path` 0600: unlink a stale socket first (as zeroagent does),
    /// bind, then force the mode down.
    ///
    /// zeroagent closed the bind→chmod window with a process-global 0177
    /// umask; that is only safe in a single-threaded window, and this
    /// module is also driven from tests that run its tests concurrently
    /// with the filesystem tests of the other modules — a racing umask
    /// strips the `x` bit off directories those tests create in the same
    /// window, and their writes die with EACCES. So the mode is forced on
    /// the bound fd and the path here, and the caller that owns the whole
    /// startup (the binary, before any thread exists) wraps this call in
    /// the 0177 umask dance to keep the window closed in production.
    pub fn open(path: &str) -> std::io::Result<Control> {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(std::io::Error::other(format!(
                "control socket path unusable: {e}"
            ))),
        }
        let listener = UnixListener::bind(path)?;
        let rc = unsafe { libc::fchmod(listener.as_raw_fd(), 0o600) };
        if rc != 0 {
            let e = std::io::Error::last_os_error();
            drop(listener);
            let _ = std::fs::remove_file(path);
            return Err(std::io::Error::other(format!(
                "cannot lock down the control socket: {e}"
            )));
        }
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        Ok(Control { listener, path: path.to_owned() })
    }

    /// Accept one connection (blocking: the control thread has nothing
    /// else to do) and read its lines — each a JSON object with a `cmd` —
    /// until the newline, the deadline or the close.
    pub fn read_commands(&self) -> Vec<Value> {
        let Some((mut conn, _)) = self.listener.accept().ok() else {
            return Vec::new();
        };
        conn.set_read_timeout(Some(READ_DEADLINE)).ok();
        let mut buf: Vec<u8> = Vec::new();
        loop {
            if buf.ends_with(b"\n") || buf.len() > MAX_PAYLOAD {
                break;
            }
            let mut chunk = [0u8; 4096];
            match conn.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(_) => break,
            }
        }
        let _ = conn.write_all(b"ok\n").ok(); // zremote prints the reply
        let _ = conn.flush();
        drop(conn);
        buf.split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_slice::<Value>(l).ok())
            .flatten()
            .filter(|v| {
                v.is_object()
                    && v.get("cmd").and_then(Value::as_str).is_some()
            })
            .collect()
    }
}

/// The single-writer guard (`zeroagent`'s `acquire_lock`): refuse a second
/// writer before touching the socket or the panel. `flock` is released by
/// the kernel on exit (including SIGKILL), so a stale lock file is
/// harmless; the pidfile is written for `pgrep`-style checks and the fd is
/// kept open for the process's lifetime.
#[derive(Debug)]
pub struct InstanceLock {
    /// Held open for the process's lifetime: the flock dies with this fd.
    _file: std::fs::File,
    pub path: String,
}

impl InstanceLock {
    /// Take the exclusive lock or explain who holds it. `Err` carries the
    /// message the caller prints before exiting.
    pub fn acquire(path: &str) -> Result<InstanceLock, String> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("instance lock unusable ({path}): {e}"))?;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Err(format!("tinyhermes already running (lock {path} held)"));
        }
        let _ = file.set_len(0);
        let _ = writeln!(&file, "{}", std::process::id());
        Ok(InstanceLock { _file: file, path: path.to_owned() })
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // The flock dies with the fd; the pidfile may stay (a stale one is
        // harmless and pid-reuse is checked by command line).
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Append one line to the run log alongside the socket. Best effort: the
/// log is evidence, not a dependency.
pub fn log_line(path: &str, line: &str) {
    use std::fs::OpenOptions;
    use std::io::Write as _;
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
mod tests;
