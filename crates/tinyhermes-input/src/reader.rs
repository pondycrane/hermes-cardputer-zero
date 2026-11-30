//! The evdev read loop: the keypad devices opened non-blocking, `poll`ed
//! with a timeout, read in `input_event` records — and **never grabbed**.
//!
//! There is no `EVIOCGRAB` anywhere in this crate. The Python client grabs
//! the keypad when no gh0st shell runs; the gh0st rule is that an app must
//! not, or Fn+K, ESC held, the volume keys and the screen timeout stop
//! working (issue #10 §4). Reading a device that someone else also reads is
//! fine: we only ever consume, never capture.

use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::IntoRawFd;

/// One EV_KEY event, narrowed to what the chord tracker consumes. The
/// kernel timestamp is dropped: our clocks are the caller's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub code: u16,
    pub value: i32,
}

/// One `input_event` record on this ABI: the kernel prepends `struct
/// timeval` (two longs — 16 bytes on every 64-bit target we build) to
/// `type`, `code`, `value`.
fn record_len() -> usize {
    std::mem::size_of::<libc::timeval>() + 8
}

/// Parse a read buffer into EV_KEY events. Foreign event types, unknown
/// record tails (a short trailing read) and unrelated devices' traffic
/// drop out here.
pub fn parse_events(buf: &[u8]) -> Vec<Event> {
    let len = record_len();
    let mut out = Vec::new();
    let mut off = 0;
    while off + len <= buf.len() {
        let rec = &buf[off..off + len];
        let type_ = u16::from_le_bytes([rec[len - 8], rec[len - 7]]);
        let code = u16::from_le_bytes([rec[len - 6], rec[len - 5]]);
        let value = i32::from_le_bytes([
            rec[len - 4],
            rec[len - 3],
            rec[len - 2],
            rec[len - 1],
        ]);
        off += len;
        if type_ != 1 {
            // 1 = EV_KEY
            continue;
        }
        out.push(Event { code, value });
    }
    out
}

/// The evdev devices to read: `/dev/input/event*`, sorted. An injected
/// `uinput` device appears there too and is read like any other — the gh0st
/// shell ignores uinput, we do not (we grab nothing, so nothing is taken
/// from it). Unreadable entries are skipped.
pub fn scan_keypads() -> Vec<String> {
    let mut paths: Vec<String> = std::fs::read_dir("/dev/input")
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .filter_map(|p| p.into_os_string().into_string().ok())
        .collect();
    paths.sort();
    paths
}

/// The opened keypad fds. Open read-only, `O_NONBLOCK` + `O_CLOEXEC`, no
/// grab; devices that fail to open (another reader made one busy? — cannot
/// happen without a grab — or a missing group membership) are skipped.
pub struct Reader {
    fds: Vec<i32>,
    pollfds: Vec<libc::pollfd>,
    buf: [u8; 8192],
}

impl Reader {
    /// Open each path; empty input is an error, so a caller that found no
    /// keypad devices can say so instead of polling nothing forever.
    pub fn open_paths(paths: &[String]) -> io::Result<Reader> {
        let mut fds = Vec::new();
        for path in paths {
            match std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(path)
            {
                Ok(f) => fds.push(f.into_raw_fd()),
                Err(e) => eprintln!("keypad: {path}: {e} (skipped)"),
            }
        }
        if fds.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no evdev keypad device could be opened",
            ));
        }
        Ok(Self::from_fds(fds))
    }

    /// Open [`scan_keypads`]' devices.
    pub fn open() -> io::Result<Reader> {
        let paths = scan_keypads();
        if paths.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no /dev/input/event* devices",
            ));
        }
        Reader::open_paths(&paths)
    }

    fn from_fds(fds: Vec<i32>) -> Reader {
        let pollfds = fds
            .iter()
            .map(|fd| libc::pollfd { fd: *fd, events: libc::POLLIN, revents: 0 })
            .collect();
        Reader { fds, pollfds, buf: [0u8; 8192] }
    }

    pub fn len(&self) -> usize {
        self.fds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fds.is_empty()
    }

    /// Poll all devices up to `timeout_ms`, then drain every readable one.
    /// `Ok(vec![])` on timeout, `EINTR` (a signal arrived — check it) or a
    /// poll with nothing to read. A device that hangs up or errors is
    /// dropped and the loop carries on with the rest.
    pub fn wait(&mut self, timeout_ms: i32) -> io::Result<Vec<Event>> {
        if self.fds.is_empty() {
            return Ok(vec![]);
        }
        for p in self.pollfds.iter_mut() {
            p.revents = 0;
        }
        let n = unsafe {
            libc::poll(self.pollfds.as_mut_ptr(), self.pollfds.len() as _, timeout_ms)
        };
        if n < 0 {
            let err = io::Error::last_os_error();
            return match err.kind() {
                io::ErrorKind::Interrupted => Ok(vec![]), // signal — check it
                _ => Err(err),
            };
        }
        if n == 0 {
            return Ok(vec![]); // timeout
        }
        let mut events = Vec::new();
        let mut kept: Vec<i32> = Vec::with_capacity(self.pollfds.len());
        for p in self.pollfds.iter() {
            let dead = p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0;
            let ready = p.revents & libc::POLLIN != 0;
            if dead && !ready {
                continue; // device gone; drop it
            }
            if ready {
                loop {
                    let got = unsafe { libc::read(p.fd, self.buf.as_mut_ptr() as _, self.buf.len()) };
                    if got < 0 {
                        let err = io::Error::last_os_error();
                        match err.kind() {
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => break,
                            // Anything else: stop reading this device this
                            // round (a persistent error must not spin the
                            // read loop).
                            _ => break,
                        }
                    }
                    if got == 0 {
                        break;
                    }
                    events.extend(parse_events(&self.buf[..got as usize]));
                    if got < self.buf.len() as isize {
                        break; // drained
                    }
                }
            }
            kept.push(p.fd);
        }
        if kept.len() != self.fds.len() {
            self.fds = kept;
            self.pollfds = self
                .fds
                .iter()
                .map(|fd| libc::pollfd { fd: *fd, events: libc::POLLIN, revents: 0 })
                .collect();
            if self.fds.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    "every keypad device went away",
                ));
            }
        }
        Ok(events)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        for fd in self.fds.drain(..) {
            unsafe { libc::close(fd) };
        }
    }
}
