//! `SIGTERM` (and `SIGINT`) as a flag: the handler only stores into an
//! atomic — signal-async-safe, no allocation, no lock — and the main loop
//! notices it when `poll` returns `EINTR`. `poll` is never restarted across
//! a signal, so the wake is immediate.
//!
//! Cleanup on that exit path belongs to the app loop (unlink the pidfile
//! and socket, close the keypad); the handler deliberately does nothing
//! else.

use std::sync::atomic::{AtomicBool, Ordering};

static TERM: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_sig: libc::c_int) {
    TERM.store(true, Ordering::SeqCst);
}

/// Install the handlers. Idempotent; a second call is a no-op that keeps
/// the same flag.
pub fn install() -> &'static AtomicBool {
    unsafe {
        libc::signal(libc::SIGTERM, on_signal as usize);
        libc::signal(libc::SIGINT, on_signal as usize);
    }
    &TERM
}

/// True once a `SIGTERM`/`SIGINT` arrived.
pub fn requested() -> bool {
    TERM.load(Ordering::SeqCst)
}

/// Reset for tests (a test process is the only caller).
pub fn reset() {
    TERM.store(false, Ordering::SeqCst);
}
