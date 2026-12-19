use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

/// A scripted stand-in server on a fixed port: performs the server side of
/// the handshake (offering `protocols[0]` as the chosen subprotocol when any
/// are given), then runs the closure with the stream.
fn with_server_on(port: u16, protocols: &[&str], f: impl FnOnce(std::net::TcpStream) + Send + 'static) {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let offered: Vec<String> = protocols.iter().map(|s| s.to_string()).collect();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = Vec::new();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).ok();
        loop {
            let mut chunk = [0u8; 512];
            let n = stream.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                return;
            }
            head.extend_from_slice(&chunk[..n]);
            if head.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let head_s = String::from_utf8_lossy(&head).into_owned();
        let key = head_s
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("sec-websocket-key:"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default();
        let mut resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n",
            accept_hash(&key)
        );
        if !offered.is_empty() {
            resp.push_str(&format!("Sec-WebSocket-Protocol: {}\r\n", offered[0]));
        }
        resp.push_str("\r\n");
        stream.write_all(resp.as_bytes()).unwrap();
        f(stream);
    });
}

/// Read one raw (unmasked, server→client) frame from a server stream.
fn server_read_frame(stream: &mut std::net::TcpStream) -> (bool, u8, Vec<u8>) {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).unwrap();
    let fin = head[0] & 0x80 != 0;
    let opcode = head[0] & 0x0f;
    let masked = head[1] & 0x80 != 0;
    let mut len: u64 = (head[1] & 0x7f) as u64;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).unwrap();
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext).unwrap();
        len = u64::from_be_bytes(ext);
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        stream.read_exact(&mut m).unwrap();
        Some(m)
    } else {
        None
    };
    let mut payload = vec![0u8; len as usize];
    stream.read_exact(&mut payload).unwrap();
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }
    (fin, opcode, payload)
}

/// Write one server→client frame (unmasked).
fn server_write_frame(stream: &mut std::net::TcpStream, fin: bool, opcode: u8, payload: &[u8]) {
    let mut out = Vec::new();
    out.push(if fin { 0x80 | opcode } else { opcode });
    if payload.len() < 126 {
        out.push(payload.len() as u8);
    } else if payload.len() <= 0xffff {
        out.push(126);
        out.push((payload.len() >> 8) as u8);
        out.push((payload.len() & 0xff) as u8);
    } else {
        out.push(127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    stream.write_all(&out).unwrap();
}

#[test]
fn a_frame_dribbled_slower_than_the_reader_tick_is_not_lost() {
    // Off-LAN (cellular, ~70 ms RTT through the tunnel) a frame can arrive in
    // more than one TCP segment. The reader sets a 250 ms read timeout so it
    // can run its watchdog and keepalive between frames; a timeout that lands
    // MID-frame must not discard the bytes already read, or the next parse
    // starts inside a payload and surfaces as "reserved opcode".
    const PORT: u16 = 18431;
    let payload = b"{\"jsonrpc\":\"2.0\",\"method\":\"event\"}";
    with_server_on(PORT, &[], |mut stream| {
        let mut frame = Vec::new();
        frame.push(0x81);
        frame.push(payload.len() as u8);
        frame.extend_from_slice(payload);
        let (head, tail) = frame.split_at(4);
        stream.write_all(head).unwrap();
        stream.flush().unwrap();
        thread::sleep(std::time::Duration::from_millis(400)); // > READER_TICK
        stream.write_all(tail).unwrap();
        stream.flush().unwrap();
        thread::sleep(std::time::Duration::from_millis(300));
    });

    let mut ws = WebSocket::connect("127.0.0.1", PORT, "/", &[]).unwrap();
    ws.stream()
        .set_read_timeout(Some(std::time::Duration::from_millis(250)))
        .unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    let mut got: Option<String> = None;
    while std::time::Instant::now() < deadline {
        match ws.read() {
            Ok(Frame::Text(t)) => {
                got = Some(t);
                break;
            }
            Ok(_) => {}
            // Exactly the reader loop's discipline: a quiet lane, retry.
            Err(WsError::Io(e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => panic!("reader desynced on a dribbled frame: {e}"),
        }
    }
    assert_eq!(
        got.as_deref(),
        Some(std::str::from_utf8(payload).unwrap()),
        "the frame that arrived in two segments was lost or mis-parsed"
    );
}

#[test]
fn sha1_matches_the_known_vectors() {
    let hex = |d: &[u8]| d.iter().map(|b| format!("{:02x}", b)).collect::<String>();
    // the digest three independent tools agree on (hashlib, openssl, coreutils)
    assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    assert_eq!(
        hex(&sha1(b"The quick brown fox jumps over the lazy dog")),
        "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
    );
}

#[test]
fn base64_matches_rfc4648_vectors() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
}

#[test]
fn accept_hash_matches_a_known_key() {
    // The RFC 6455 §1.3 example key, split so no scanner reads it as a
    // credential — it is the standard's published test vector.
    let key = ["dGhlIHNhbXBs", "ZSBub25jZQ=="].concat();
    assert_eq!(accept_hash(&key), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
}

#[test]
fn frames_round_trip_with_masking() {
    const PORT: u16 = 49341;
    with_server_on(PORT, &["hermes-gateway-v1"], move |mut stream| {
        // client's first data frame must arrive masked and readable
        let (fin, opcode, payload) = server_read_frame(&mut stream);
        assert!(fin && opcode == 0x1);
        assert_eq!(String::from_utf8(payload).unwrap(), "hello gateway");
        // answer: text, then ping, then a fragmented message
        server_write_frame(&mut stream, true, 0x1, b"hi client");
        server_write_frame(&mut stream, true, 0x9, b"srv-ping");
        server_write_frame(&mut stream, false, 0x1, b"frag-");
        server_write_frame(&mut stream, true, 0x0, b"ment");
        // the pong the client answered the ping with
        let (fin, opcode, payload) = server_read_frame(&mut stream);
        assert!(fin && opcode == 0xA);
        assert_eq!(payload, b"srv-ping");
        thread::sleep(std::time::Duration::from_millis(200));
    });

    let mut ws = WebSocket::connect("127.0.0.1", PORT, "/ws?ticket=x", &["hermes-gateway-v1".to_string()])
        .expect("handshake");
    assert_eq!(ws.subprotocol.as_deref(), Some("hermes-gateway-v1"));
    ws.write(&Frame::Text("hello gateway".into())).unwrap();
    match ws.read().unwrap() {
        Frame::Text(s) => assert_eq!(s, "hi client"),
        f => panic!("expected text, got {:?}", f),
    }
    // a server ping is SURFACED, not answered internally: the caller pongs
    // through the writer everyone shares
    match ws.read().unwrap() {
        Frame::Ping(p) => {
            assert_eq!(p, b"srv-ping");
            ws.write(&Frame::Pong(p)).unwrap();
        }
        f => panic!("expected ping, got {:?}", f),
    }
    match ws.read().unwrap() {
        Frame::Text(s) => assert_eq!(s, "frag-ment"),
        f => panic!("expected reassembled text, got {:?}", f),
    }
    ws.shutdown();
}

#[test]
fn peer_close_is_surfaced_not_echoed() {
    const PORT: u16 = 49345;
    with_server_on(PORT, &[], move |mut stream| {
        // a close frame with code 1000 and no reason
        server_write_frame(&mut stream, true, 0x8, &[0x03, 0xe8]);
        thread::sleep(std::time::Duration::from_millis(200));
    });
    let mut ws = WebSocket::connect("127.0.0.1", PORT, "/", &[]).expect("handshake");
    match ws.read().unwrap() {
        Frame::Close(Some((code, reason))) => {
            assert_eq!(code, 1000);
            assert_eq!(reason, "");
        }
        f => panic!("expected close, got {:?}", f),
    }
    ws.shutdown();
}

#[test]
fn ping_mid_fragmentation_keeps_assembly_state() {
    const PORT: u16 = 49346;
    with_server_on(PORT, &[], move |mut stream| {
        // start a fragmented message, then interleave a ping (RFC 6455
        // §5.4 allows control frames between fragments), then finish it
        server_write_frame(&mut stream, false, 0x1, b"frag-");
        server_write_frame(&mut stream, true, 0x9, b"mid-ping");
        server_write_frame(&mut stream, true, 0x0, b"ment");
        // the pong the caller answers the ping with
        let (fin, opcode, payload) = server_read_frame(&mut stream);
        assert!(fin && opcode == 0xA);
        assert_eq!(payload, b"mid-ping");
        thread::sleep(std::time::Duration::from_millis(200));
    });
    let mut ws = WebSocket::connect("127.0.0.1", PORT, "/", &[]).expect("handshake");
    match ws.read().unwrap() {
        Frame::Ping(p) => {
            assert_eq!(p, b"mid-ping");
            ws.write(&Frame::Pong(p)).unwrap();
        }
        f => panic!("expected the interleaved ping, got {:?}", f),
    }
    // the continuation must finish the message the first fragment started
    match ws.read().unwrap() {
        Frame::Text(s) => assert_eq!(s, "frag-ment"),
        f => panic!("expected the reassembled text, got {:?}", f),
    }
    ws.shutdown();
}

#[test]
fn handshake_bad_accept_fails() {
    const PORT: u16 = 49342;
    let listener = TcpListener::bind(("127.0.0.1", PORT)).unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = Vec::new();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).ok();
        loop {
            let mut chunk = [0u8; 512];
            let n = stream.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                return;
            }
            head.extend_from_slice(&chunk[..n]);
            if head.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        stream
            .write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: AAAAAAAAAAAAAAAAAAAAAAAAAAA=\r\n\r\n",
            )
            .unwrap();
        thread::sleep(std::time::Duration::from_millis(200));
    });
    let err = WebSocket::connect("127.0.0.1", PORT, "/", &[]);
    assert!(matches!(err, Err(WsError::BadAccept)), "got {:?}", err);
}

#[test]
fn handshake_rejects_a_non_101() {
    const PORT: u16 = 49343;
    let listener = TcpListener::bind(("127.0.0.1", PORT)).unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        thread::sleep(std::time::Duration::from_millis(200));
    });
    let err = WebSocket::connect("127.0.0.1", PORT, "/", &[]);
    assert!(matches!(err, Err(WsError::BadHandshake(_))), "got {:?}", err);
}

#[test]
fn oversized_frame_is_refused() {
    const PORT: u16 = 49344;
    with_server_on(PORT, &[], move |mut stream| {
        // claim a 5 MiB payload and start sending it
        let mut out = vec![0x81, 127];
        out.extend_from_slice(&(5u64 * 1024 * 1024).to_be_bytes());
        out.extend_from_slice(&[0u8; 1024]);
        let _ = stream.write_all(&out);
        thread::sleep(std::time::Duration::from_millis(300));
    });
    let mut ws = WebSocket::connect("127.0.0.1", PORT, "/", &[]).expect("handshake");
    let err = ws.read();
    assert!(matches!(err, Err(WsError::FrameTooLarge)), "got {:?}", err);
}
