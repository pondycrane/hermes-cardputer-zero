//! The two signals the tunnel needs: a graceful stop for a stale ssh master
//! (`SIGTERM`, zeroagent's `os.kill(pid, signal.SIGTERM)`) and the escalate
//! (`SIGKILL`). No handler installation here — the app owns its own signal
//! handling (tinyhermes-input's `signals` module).

use libc::{kill, SIGKILL, SIGTERM};

pub fn kill_term(pid: i32) -> bool {
    unsafe { kill(pid, SIGTERM) == 0 }
}

pub fn kill_hard(pid: i32) -> bool {
    unsafe { kill(pid, SIGKILL) == 0 }
}
