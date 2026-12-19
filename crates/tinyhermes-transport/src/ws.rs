//! A hand-rolled WebSocket client — plain `ws://` over a forwarded localhost
//! port, no TLS, a fixed frame set (issue #10 §8, decision 3: ~no dependency
//! tree, and it keeps the `-C target-cpu=cortex-a53` build honest).
//!
//! What it implements, and no more: the opening handshake with subprotocol
//! offer and `Sec-WebSocket-Accept` verification (RFC 6455 §4.1 — a client
//! MUST verify, so SHA-1 is here), client-side masking, text/binary data
//! frames, and the reader side of fragmentation. The Python client's
//! `websockets.connect(max_size=MAX_FRAME, ping_interval=20, open_timeout=15)`
//! maps onto [`MAX_FRAME`], the ping the RPC reader sends through the shared
//! writer, and [`OPEN_TIMEOUT`].
//!
//! `read()` never writes: a peer ping, pong or close is surfaced to the
//! caller, which answers through the ONE writer everyone shares. A reader
//! that wrote from its own stream clone could interleave a pong inside
//! another writer's half-sent frame and corrupt the stream.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Cap a single gateway frame (zeroagent `MAX_FRAME` = 4 MiB).
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
/// Open timeout for the whole dial + handshake (zeroagent `open_timeout=15`).
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(15);

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// A data or control frame payload.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    /// The peer's close: its code, and its reason when the code is present.
    Close(Option<(u16, String)>),
}

#[derive(Debug)]
pub enum WsError {
    Io(std::io::Error),
    /// The TCP connection answered, but not with a 101 upgrade.
    BadHandshake(String),
    /// The server's `Sec-WebSocket-Accept` does not match the key we sent.
    BadAccept,
    /// The server picked a subprotocol we did not offer (the caller checks;
    /// [`WebSocket::connect`] reports the choice through it).
    BadSubprotocol(String),
    /// A frame larger than [`MAX_FRAME`]: the connection cannot be trusted
    /// to fit the client's memory.
    FrameTooLarge,
    /// A protocol violation (bad opcode, unexpected continuation, …).
    Protocol(String),
}

impl From<std::io::Error> for WsError {
    fn from(e: std::io::Error) -> WsError {
        WsError::Io(e)
    }
}

impl std::fmt::Display for WsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WsError::Io(e) => write!(f, "{}", e),
            WsError::BadHandshake(s) => write!(f, "bad handshake: {}", s),
            WsError::BadAccept => write!(f, "bad Sec-WebSocket-Accept"),
            WsError::BadSubprotocol(s) => write!(f, "server selected subprotocol {:?}", s),
            WsError::FrameTooLarge => write!(f, "frame exceeds the 4 MiB cap"),
            WsError::Protocol(s) => write!(f, "protocol error: {}", s),
        }
    }
}

/// A connected WebSocket. Reads and writes go through one struct; the RPC
/// layer takes clones of the stream for its reader thread and writer mutex.
#[derive(Debug)]
pub struct WebSocket {
    stream: TcpStream,
    /// The subprotocol the server selected, if any.
    pub subprotocol: Option<String>,
    /// Mid-message reassembly state: `(first fragment's opcode, bytes so
    /// far)`. Kept ACROSS read() calls, because a surfaced control frame
    /// (ping/pong) ends one read() without finishing the message — RFC 6455
    /// §5.4 lets a peer interleave control frames between fragments, and
    /// losing the state here would abort the message as a protocol error.
    assembling: Option<(u8, Vec<u8>)>,
    /// Bytes already read off the socket but not yet consumed as a frame.
    /// Kept so a read timeout (the reader's 250 ms tick) that lands MID-frame
    /// does not throw away what already arrived: losing those bytes desyncs
    /// the stream, and the next parse then starts inside a payload — which
    /// surfaces as a bogus "reserved opcode". A high-latency link (cellular
    /// over a tunnel) splits frames across segments routinely, so this is not
    /// a corner case off-LAN.
    buf: Vec<u8>,
}

impl WebSocket {
    /// Dial and shake hands. `protocols` are offered as
    /// `Sec-WebSocket-Protocol`; the server's choice is checked against the
    /// offer when it picks one.
    pub fn connect(
        host: &str,
        port: u16,
        path_and_query: &str,
        protocols: &[String],
    ) -> Result<WebSocket, WsError> {
        let addrs: Vec<_> = (host, port)
            .to_socket_addrs()
            .map_err(WsError::Io)?
            .collect();
        if addrs.is_empty() {
            return Err(WsError::BadHandshake(format!("no address for {}", host)));
        }
        let stream = addrs
            .iter()
            .find_map(|a| TcpStream::connect_timeout(a, OPEN_TIMEOUT).ok())
            .ok_or_else(|| {
                WsError::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("connect timeout after {:?}", OPEN_TIMEOUT),
                ))
            })?;
        stream.set_nodelay(true).ok();
        let mut ws = WebSocket {
            stream,
            subprotocol: None,
            assembling: None,
            buf: Vec::new(),
        };
        ws.handshake(host, port, path_and_query, protocols)?;
        Ok(ws)
    }

    fn handshake(
        &mut self,
        host: &str,
        port: u16,
        path_and_query: &str,
        protocols: &[String],
    ) -> Result<(), WsError> {
        let host_header = if port == 80 {
            host.to_string()
        } else {
            format!("{}:{}", host, port)
        };
        let key = random_key();
        let mut req = format!(
            "GET {} HTTP/1.1\r\n\
             Host: {}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {}\r\n\
             Sec-WebSocket-Version: 13\r\n",
            path_and_query, host_header, key
        );
        if !protocols.is_empty() {
            req.push_str(&format!(
                "Sec-WebSocket-Protocol: {}\r\n",
                protocols.join(", ")
            ));
        }
        req.push_str("\r\n");
        self.stream
            .set_write_timeout(Some(OPEN_TIMEOUT))
            .map_err(WsError::Io)?;
        self.stream.write_all(req.as_bytes())?;
        self.stream.flush()?;

        self.stream
            .set_read_timeout(Some(OPEN_TIMEOUT))
            .map_err(WsError::Io)?;
        let head = self.read_http_head()?;
        let mut lines = head.lines();
        let status = lines.next().unwrap_or_default();
        if !status.contains(" 101 ") {
            // Surface the first line: a gateway refusal is more useful than
            // a generic error.
            return Err(WsError::BadHandshake(status.chars().take(160).collect()));
        }
        let mut accept: Option<String> = None;
        let mut chosen: Option<String> = None;
        let mut is_upgrade = false;
        for line in lines {
            let (name, value) = match line.split_once(':') {
                Some(kv) => kv,
                None => continue,
            };
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            match name.as_str() {
                "sec-websocket-accept" => accept = Some(value.to_string()),
                "sec-websocket-protocol" => chosen = Some(value.to_string()),
                "upgrade" if value.eq_ignore_ascii_case("websocket") => is_upgrade = true,
                _ => {}
            }
        }
        if !is_upgrade {
            return Err(WsError::BadHandshake("missing Upgrade header".to_string()));
        }
        // RFC 6455: the client MUST verify the accept hash.
        let expected = accept_hash(&key);
        match accept {
            Some(a) if a == expected => {}
            _ => return Err(WsError::BadAccept),
        }
        self.subprotocol = chosen;
        Ok(())
    }

    fn read_http_head(&mut self) -> Result<String, WsError> {
        // Headers end at CRLFCRLF; read one byte at a time so no body byte
        // is consumed past the head (there is no body for a 101).
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        loop {
            let n = self.stream.read(&mut b)?;
            if n == 0 {
                return Err(WsError::BadHandshake("connection closed during handshake".into()));
            }
            head.push(b[0]);
            if head.ends_with(b"\r\n\r\n") || head.ends_with(b"\n\n") {
                break;
            }
            if head.len() > 32 * 1024 {
                return Err(WsError::BadHandshake("handshake headers too large".into()));
            }
        }
        Ok(String::from_utf8_lossy(&head).into_owned())
    }

    /// Send one frame. Client frames are always masked.
    pub fn write(&mut self, frame: &Frame) -> Result<(), WsError> {
        let payload: Vec<u8> = match frame {
            Frame::Text(s) => s.as_bytes().to_vec(),
            Frame::Binary(b) | Frame::Ping(b) | Frame::Pong(b) => b.clone(),
            Frame::Close(None) => Vec::new(),
            Frame::Close(Some((code, reason))) => {
                let mut b = Vec::with_capacity(2 + reason.len());
                b.push((code >> 8) as u8);
                b.push((code & 0xff) as u8);
                b.extend_from_slice(reason.as_bytes());
                b
            }
        };
        let opcode: u8 = match frame {
            Frame::Text(_) => 0x1,
            Frame::Binary(_) => 0x2,
            Frame::Ping(_) => 0x9,
            Frame::Pong(_) => 0xA,
            Frame::Close(_) => 0x8,
        };
        self.stream
            .set_write_timeout(Some(OPEN_TIMEOUT))
            .map_err(WsError::Io)?;

        let mut out = Vec::with_capacity(payload.len() + 14);
        out.push(0x80 | opcode); // FIN + opcode
        // Length + the 32-bit mask, then the mask itself (client side).
        let mask = random_mask();
        let mask_bytes = mask.to_le_bytes();
        if payload.len() < 126 {
            out.push(0x80 | payload.len() as u8);
        } else if payload.len() <= 0xffff {
            out.push(0x80 | 126);
            out.push((payload.len() >> 8) as u8);
            out.push((payload.len() & 0xff) as u8);
        } else {
            out.push(0x80 | 127);
            out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        out.extend_from_slice(&mask_bytes);
        for (i, b) in payload.iter().enumerate() {
            out.push(b ^ mask_bytes[i % 4]);
        }
        self.stream.write_all(&out)?;
        self.stream.flush()?;
        Ok(())
    }

    /// Read one frame. Ping, pong and close are SURFACED, never answered
    /// here — the caller replies through the shared writer (see the module
    /// doc). Fragmented text/binary are reassembled up to [`MAX_FRAME`];
    /// the partial state lives on the struct, so a control frame surfaced
    /// between fragments does not abort the message — the next `read()`
    /// resumes it.
    pub fn read(&mut self) -> Result<Frame, WsError> {
        loop {
            let (fin, opcode, payload) = self.read_raw()?;
            match opcode {
                0x9 => return Ok(Frame::Ping(payload)), // the caller pongs back
                0xA => return Ok(Frame::Pong(payload)), // liveness for the caller
                0x8 => {
                    let close = if payload.len() >= 2 {
                        Some((u16::from_be_bytes([payload[0], payload[1]]),
                              String::from_utf8_lossy(&payload[2..]).into_owned()))
                    } else {
                        None
                    };
                    // The connection is over either way; drop any partial
                    // message so a later read on this struct cannot resume it.
                    self.assembling = None;
                    // The caller echoes the close through the shared writer.
                    return Ok(Frame::Close(close));
                }
                0x1 | 0x2 | 0x0 => {
                    if opcode == 0x0 {
                        let Some((_, assembled)) = self.assembling.as_ref() else {
                            return Err(WsError::Protocol("continuation without a start".into()));
                        };
                        if assembled.len() + payload.len() > MAX_FRAME {
                            self.assembling = None;
                            return Err(WsError::FrameTooLarge);
                        }
                        self.assembling.as_mut().unwrap().1.extend_from_slice(&payload);
                        if fin {
                            let (first_opcode, assembled) = self.assembling.take().unwrap();
                            return Ok(match first_opcode {
                                0x1 => Frame::Text(
                                    String::from_utf8_lossy(&assembled).into_owned(),
                                ),
                                _ => Frame::Binary(assembled),
                            });
                        }
                    } else {
                        if self.assembling.is_some() {
                            return Err(WsError::Protocol("new data frame mid-message".into()));
                        }
                        if payload.len() > MAX_FRAME {
                            return Err(WsError::FrameTooLarge);
                        }
                        if fin {
                            return Ok(match opcode {
                                0x1 => Frame::Text(
                                    String::from_utf8_lossy(&payload).into_owned(),
                                ),
                                _ => Frame::Binary(payload),
                            });
                        }
                        // A fragment that starts a message: remember it and
                        // surface the next control frame or fragment later.
                        self.assembling = Some((opcode, payload));
                    }
                }
                other => {
                    return Err(WsError::Protocol(format!("reserved opcode {:#x}", other)));
                }
            }
        }
    }

    /// Read one raw frame's `(fin, opcode, payload)`.
    ///
    /// Bytes accumulate in [`WebSocket::buf`], so a read timeout that lands in
    /// the middle of a frame keeps what already arrived instead of discarding
    /// it; the next call resumes at the same offset. `read_exact` would have
    /// consumed the partial frame and left the stream desynced.
    fn read_raw(&mut self) -> Result<(bool, u8, Vec<u8>), WsError> {
        loop {
            if let Some(frame) = self.take_frame()? {
                return Ok(frame);
            }
            let mut chunk = [0u8; 16 * 1024];
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    return Err(WsError::Io(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "peer closed mid-frame",
                    )))
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    // The caller's tick, with the buffer left intact.
                    return Err(WsError::Io(e));
                }
                Err(e) => return Err(WsError::Io(e)),
            }
        }
    }

    /// Parse one complete frame out of the buffer, consuming exactly its
    /// bytes. `Ok(None)` means "not all of it has arrived yet".
    fn take_frame(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>, WsError> {
        let (fin, opcode, mask, at, len) = {
            let b = &self.buf;
            if b.len() < 2 {
                return Ok(None);
            }
            let fin = b[0] & 0x80 != 0;
            let opcode = b[0] & 0x0f;
            let masked = b[1] & 0x80 != 0;
            let mut len = (b[1] & 0x7f) as u64;
            let mut at = 2usize;
            if len == 126 {
                if b.len() < at + 2 {
                    return Ok(None);
                }
                len = u16::from_be_bytes([b[at], b[at + 1]]) as u64;
                at += 2;
            } else if len == 127 {
                if b.len() < at + 8 {
                    return Ok(None);
                }
                let mut arr = [0u8; 8];
                arr.copy_from_slice(&b[at..at + 8]);
                len = u64::from_be_bytes(arr);
                at += 8;
            }
            if len > MAX_FRAME as u64 {
                return Err(WsError::FrameTooLarge);
            }
            let mask = if masked {
                if b.len() < at + 4 {
                    return Ok(None);
                }
                let m = [b[at], b[at + 1], b[at + 2], b[at + 3]];
                at += 4;
                Some(m)
            } else {
                None
            };
            (fin, opcode, mask, at, len)
        };
        let end = at + len as usize;
        if self.buf.len() < end {
            return Ok(None);
        }
        let mut payload = self.buf[at..end].to_vec();
        if let Some(m) = mask {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= m[i % 4];
            }
        }
        self.buf.drain(..end);
        Ok(Some((fin, opcode, payload)))
    }

    /// The raw stream, for a caller that must set timeouts or clone it.
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    /// Wrap a raw stream (a clone of an existing connection's) — the RPC
    /// layer's writer mutex and reader thread each hold their own half.
    pub fn from_stream(stream: TcpStream, subprotocol: Option<String>) -> WebSocket {
        WebSocket {
            stream,
            subprotocol,
            assembling: None,
            buf: Vec::new(),
        }
    }

    /// Tear down the stream (the reader thread drops its clone on error).
    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}


/// 16 random bytes for the handshake key, from /dev/urandom, falling back to
/// a time+pid mix (this value needs entropy, not security).
fn random_key() -> String {
    let mut raw = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut raw);
    } else {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        raw[..8].copy_from_slice(&now.to_le_bytes());
        raw[8..].copy_from_slice(&(now ^ (crate::pid() as u64).rotate_left(17)).to_le_bytes());
    }
    base64(&raw)
}

fn random_mask() -> u32 {
    let mut b = [0u8; 4];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    u32::from_le_bytes(b)
}

// ── SHA-1 and base64, for the Sec-WebSocket-Accept check ───────────────────

/// Minimal SHA-1 (FIPS 180-1) — only what the accept check needs.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in msg.chunks_exact(64) {
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let tmp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

/// The `Sec-WebSocket-Accept` value for a client key.
pub fn accept_hash(key: &str) -> String {
    let mut input = key.as_bytes().to_vec();
    input.extend_from_slice(WS_GUID.as_bytes());
    base64(&sha1(&input))
}

/// Minimal base64 (RFC 4648, with padding).
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests;
