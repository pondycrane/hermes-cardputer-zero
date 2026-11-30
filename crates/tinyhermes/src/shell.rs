//! The gh0st shell link (`docs/apps.md`, "Shell link"; the SDK's
//! `gh0st-core/src/link.rs`): one `SOCK_SEQPACKET` socketpair end whose fd
//! number arrives in `GH0ST_SHELL_FD`, one message per packet, UTF-8 fields
//! split by tabs.
//!
//! **Speaking on it is what hands the panel over.** The shell treats an app
//! that never says `hello 2` as a *stock* app — one that does not own the
//! screen — and keeps painting the launcher grid behind it, so the panel
//! flickers between the grid and the app's frames. `pause` / `resume` /
//! `redraw` are the shell's control of a front/behind app; `pause` must be
//! answered `paused`, and while paused the app must draw nothing.
//!
//! The fd is the only handle: no path, no listener, nothing privileged on
//! it. It is marked `FD_CLOEXEC` here so the SSH child never inherits it.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

/// Where an app finds its end: the fd number, in its env.
pub const ENV: &str = "GH0ST_SHELL_FD";
/// The link version we speak. Version 2 messages may be 8 KB; a version 1
/// peer reads at most 512 B, so long messages wait for its `hello`.
pub const VERSION: u32 = 2;
/// The longest message either side sends (Linux; a datagram host carries
/// less). A message over this is never cut — it is not sent.
pub const MAX: usize = 8192;

/// Our end of the link. Dropping it closes the socket, which is how the
/// shell learns the app is gone.
pub struct ShellLink {
    fd: OwnedFd,
}

impl ShellLink {
    /// The end from the env the shell set, or `None` when there is no
    /// shell (a hand start over SSH) or the fd it names is not open.
    ///
    /// The variable is taken out of the env once the fd is claimed, so a
    /// child of ours never sees a number it does not own.
    pub fn from_env() -> Option<ShellLink> {
        let n: RawFd = std::env::var(ENV).ok()?.parse().ok()?;
        // 0-2 are the std streams; the shell never hands one of those.
        if n < 3 {
            return None;
        }
        Self::from_fd(n)
    }

    /// Claims the fd `n` as the link, or `None` when it is not open or not
    /// a message socket.
    fn from_fd(n: RawFd) -> Option<ShellLink> {
        // SAFETY: F_GETFD only reports whether the fd is open, and does not
        // take ownership.
        if unsafe { libc::fcntl(n, libc::F_GETFD) } < 0 {
            return None;
        }
        // The shell hands a message socket, never a file. Claiming by
        // number alone is a trap: fd 3 is the framebuffer in a hand start,
        // and a `hello` written there would paint over the panel.
        let mut ty: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: getsockopt writes one int into `ty`, whose length is set.
        let rc = unsafe {
            libc::getsockopt(
                n,
                libc::SOL_SOCKET,
                libc::SO_TYPE,
                (&mut ty as *mut libc::c_int).cast(),
                &mut len,
            )
        };
        if rc != 0 || !matches!(ty, libc::SOCK_SEQPACKET | libc::SOCK_DGRAM) {
            return None;
        }
        // SAFETY: fcntl on an fd we are about to own.
        unsafe { libc::fcntl(n, libc::F_SETFD, libc::FD_CLOEXEC) };
        let _ = std::env::remove_var(ENV);
        // SAFETY: the shell gave us this fd and nothing else owns it.
        Some(ShellLink { fd: unsafe { OwnedFd::from_raw_fd(n) } })
    }

    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// One message, never blocking and never raising `SIGPIPE`. False when
    /// it did not go: the shell is gone or not reading, or the message is
    /// over [`MAX`].
    pub fn send(&self, fields: &[&str]) -> bool {
        let msg = fields.join("\t");
        if msg.len() > MAX {
            return false;
        }
        let flags = libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT;
        // SAFETY: sends from a live buffer of the length given.
        unsafe { libc::send(self.fd(), msg.as_ptr().cast(), msg.len(), flags) >= 0 }
    }

    /// The next message split into fields, or `None` when nothing waits or
    /// the shell hung up ([`hung_up`](Self::hung_up) tells which).
    pub fn recv(&self) -> Option<Vec<String>> {
        let mut buf = [0u8; MAX];
        // SAFETY: receives into a buffer of its own length.
        let n = unsafe {
            libc::recv(self.fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT)
        };
        if n <= 0 {
            return None;
        }
        let s = String::from_utf8_lossy(&buf[..n as usize]);
        Some(s.split('\t').map(String::from).collect())
    }

    /// True when the other end is gone: its fd then polls readable for
    /// good, so a caller drops the link rather than spin.
    pub fn hung_up(&self) -> bool {
        let mut pfd = libc::pollfd { fd: self.fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: polls one pollfd we own, with no wait.
        let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
        rc > 0 && pfd.revents & libc::POLLIN != 0 && self.recv().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both ends of a fresh pair, the app's end wrapped as a link.
    fn pair() -> (OwnedFd, ShellLink) {
        let mut fds = [0i32; 2];
        // SAFETY: socketpair fills a two-int array.
        assert_eq!(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0, fds.as_mut_ptr()) }, 0);
        // SAFETY: both fds are fresh and owned from here.
        let (shell, app) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        (shell, ShellLink { fd: app })
    }

    fn say(fd: RawFd, msg: &str) -> bool {
        // SAFETY: sends from a live buffer.
        unsafe { libc::send(fd, msg.as_ptr().cast(), msg.len(), libc::MSG_NOSIGNAL) >= 0 }
    }

    #[test]
    fn messages_keep_their_bounds_and_fields() {
        let (shell, app) = pair();
        assert!(say(shell.as_raw_fd(), "pause"));
        assert!(say(shell.as_raw_fd(), "toast\tCopied 3 lines"));
        assert_eq!(app.recv().unwrap(), ["pause"]);
        assert_eq!(app.recv().unwrap(), ["toast", "Copied 3 lines"]);
        assert!(app.recv().is_none(), "nothing waits");
        assert!(app.send(&["paused"]));
    }

    #[test]
    fn a_message_over_the_cap_is_not_sent() {
        let (_shell, app) = pair();
        assert!(!app.send(&["open", &"x".repeat(MAX)]));
        assert!(app.send(&["open", &"x".repeat(MAX - 6)]));
    }

    #[test]
    fn a_hang_up_is_seen() {
        let (shell, app) = pair();
        assert!(!app.hung_up(), "both ends live");
        drop(shell);
        assert!(app.hung_up());
    }

    /// A stray fd number must not become the link: fd 3 is the framebuffer
    /// in a hand start, and `hello` written there would paint the panel.
    #[test]
    fn only_a_message_socket_is_claimed() {
        let mut s = [0i32; 2];
        // SAFETY: socketpair fills a two-int array.
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0, s.as_mut_ptr()) },
            0
        );
        let link = ShellLink::from_fd(s[1]);
        assert!(link.is_some(), "a seqpacket pair end");
        std::mem::forget(link); // the link owns s[1] from here
        // SAFETY: closing the other end we created.
        unsafe { libc::close(s[0]) };

        let mut p = [0i32; 2];
        // SAFETY: pipe fills a two-int array.
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        assert!(ShellLink::from_fd(p[0]).is_none(), "a pipe is not a socket");
        // SAFETY: closing fds we created.
        unsafe {
            libc::close(p[0]);
            libc::close(p[1]);
        }
        assert!(ShellLink::from_fd(9999).is_none(), "an fd that is not open");
    }
}
