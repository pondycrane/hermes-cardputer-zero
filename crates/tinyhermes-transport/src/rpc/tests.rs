use super::*;
use crate::ws::WebSocket;
use crate::GatewayConfig;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

/// A scripted gateway stand-in: performs the server side of the WS handshake
/// and hands the stream to the scenario closure.
fn serve(port: u16, scenario: impl FnOnce(std::net::TcpStream) + Send + 'static) {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .ok();
        let mut head = Vec::new();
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
        stream
            .write_all(
                format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\nSec-WebSocket-Protocol: hermes-gateway-v1\r\n\r\n",
                    crate::ws::accept_hash(&key)
                )
                .as_bytes(),
            )
            .unwrap();
        scenario(stream);
    });
}

/// Read one masked client frame as the server.
fn read_client_frame(stream: &mut std::net::TcpStream) -> (u8, Value) {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).unwrap();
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
    let v = serde_json::from_slice(&payload).unwrap_or(Value::Null);
    (opcode, v)
}

fn server_send(stream: &mut std::net::TcpStream, v: &Value) {
    let body = serde_json::to_vec(v).unwrap();
    let mut out = vec![0x81];
    if body.len() < 126 {
        out.push(body.len() as u8);
    } else {
        out.push(126);
        out.push((body.len() >> 8) as u8);
        out.push((body.len() & 0xff) as u8);
    }
    out.extend_from_slice(&body);
    stream.write_all(&out).unwrap();
}

/// A Gateway pointed at the scripted stand-in, bypassing the tunnel: the
/// dial goes straight to the stand-in's port with a fixed "ticket".
fn gateway_against(port: u16) -> (Gateway, std::sync::mpsc::Receiver<Event>) {
    let (gw, rx) = Gateway::with_request_timeout(Duration::from_millis(500));
    gw.shared
        .ticket
        .lock()
        .unwrap()
        .replace("TESTTICKET".to_string());
    let url = format!("ws://127.0.0.1:{}/ws?ticket=TESTTICKET", port);
    let (host, p, pq) = {
        let (_, netloc, path, query, _) = crate::urlsplit(&url).unwrap();
        let (h, p) = netloc.split_once(':').unwrap();
        (h.to_string(), p.parse().unwrap(), format!("{}?{}", path, query))
    };
    let ws = WebSocket::connect(&host, p, &pq, &["hermes-gateway-v1".to_string()]).expect("handshake");
    assert_eq!(ws.subprotocol.as_deref(), Some("hermes-gateway-v1"));
    *gw.shared.writer.lock().unwrap() =
        Some(WebSocket::from_stream(ws.stream().try_clone().expect("clone"), None));
    gw.shared.closed.store(false, Ordering::SeqCst);
    let shared = gw.shared.clone();
    let events = gw.events.clone();
    let reader = WebSocket::from_stream(ws.stream().try_clone().expect("clone"), None);
    std::thread::spawn(move || {
        crate::rpc::reader_loop(shared, events, reader, 1);
    });
    (gw, rx)
}

#[test]
fn responses_correlate_by_id_and_events_classify() {
    const PORT: u16 = 49351;
    serve(PORT, move |mut stream| {
        // first client frame: session.create; reply with a session id
        let (op, req) = read_client_frame(&mut stream);
        assert_eq!(op, 0x1);
        assert_eq!(req["method"], "session.create");
        let rid = req["id"].as_i64().unwrap();
        server_send(
            &mut stream,
            &json!({"jsonrpc": "2.0", "id": rid,
                    "result": {"session_id": "live-1", "stored_session_id": "stored-1"}}),
        );
        // an event (method, no id)
        server_send(&mut stream, &json!({"method": "message.delta", "params": {"text": "hi"}}));
        // an unknown server request (method + id)
        server_send(
            &mut stream,
            &json!({"method": "theme.pick", "id": 77, "params": {"picker": "accent"}}),
        );
        // a late reply to nothing: dropped
        server_send(&mut stream, &json!({"id": 999, "result": {"no": "one"}}));
        // the client must answer the unsupported request with a JSON-RPC
        // error (-32601), never an empty success: read until it arrives and
        // assert the frame's shape.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_err = false;
        while Instant::now() < deadline {
            stream
                .set_read_timeout(Some(Duration::from_millis(500)))
                .ok();
            match read_client_frame(&mut stream) {
                (opcode, v) if v.get("error").is_some() => {
                    assert_eq!(opcode, 0x1);
                    assert_eq!(v["jsonrpc"], "2.0");
                    assert_eq!(v["id"], 77);
                    assert_eq!(v["error"]["code"], ERROR_METHOD_NOT_FOUND);
                    assert!(v["error"]["message"].is_string());
                    assert!(v.get("result").is_none());
                    saw_err = true;
                    break;
                }
                _ => continue,
            }
        }
        assert!(saw_err, "the -32601 error frame never reached the stand-in");
    });

    let (gw, rx) = gateway_against(PORT);
    let rid = gw.call_armed("session.create", json!({"source": "cli"}), "create", None).unwrap();
    // apply the session like the app layer would; do not stop at `ready` —
    // the theme.pick server request that follows must be consumed and
    // answered before the stand-in can see the error frame.
    let mut saw_ready = false;
    let mut answered_request = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !(saw_ready && answered_request) {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Event::Response { id, method, kind: _, reply }) => {
                assert_eq!(id, rid);
                assert_eq!(method, "session.create");
                match reply {
                    Reply::Result(res) => {
                        gw.apply_session_result(&res, false);
                        saw_ready = gw.ready();
                    }
                    Reply::Error { .. } => panic!("create failed"),
                }
            }
            Ok(Event::ServerRequest { id, method, .. }) => {
                // the unsupported server request must be answered with
                // -32601, never {}
                assert_eq!(method, "theme.pick");
                assert_eq!(id, 77);
                gw.respond_err(id, ERROR_METHOD_NOT_FOUND, "no handler for theme.pick on this client");
                answered_request = true;
            }
            Ok(Event::GatewayEvent { kind, params }) => {
                assert_eq!(kind, "message.delta");
                assert_eq!(params["text"], "hi");
            }
            Ok(Event::Connected) => {}
            Ok(other) => panic!("unexpected event: {:?}", other),
            Err(_) => break,
        }
    }
    assert!(saw_ready, "session never became ready");
    assert!(answered_request, "the server request was never consumed");
    assert_eq!(gw.sid().as_deref(), Some("live-1"));
    assert_eq!(gw.stored_sid().as_deref(), Some("stored-1"));
}

#[test]
fn watchdog_fires_on_a_silent_session_request() {
    const PORT: u16 = 49352;
    serve(PORT, move |mut stream| {
        // accept the create request but never answer it
        let _ = read_client_frame(&mut stream);
        thread::sleep(Duration::from_millis(1500));
    });
    let (gw, rx) = gateway_against(PORT);
    let _rid = gw
        .call_armed("session.create", json!({"source": "cli"}), "create", None);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut fired = false;
    while Instant::now() < deadline {
        if let Ok(Event::Timeout { kind, payload }) = rx.recv_timeout(Duration::from_millis(200)) {
            assert_eq!(kind, "create");
            assert!(payload.is_none());
            fired = true;
            break;
        }
    }
    assert!(fired, "the watchdog never fired");
    // the request was popped: a late reply attributes to nothing
    if let Some(rid) = _rid {
        assert!(!gw.shared.inflight.lock().unwrap().contains_key(&rid));
    }
}

#[test]
fn apply_session_result_follows_zeroagents_stored_key_rules() {
    let (gw, _rx) = Gateway::with_request_timeout(Duration::from_millis(100));
    // create: session_id + stored_session_id
    let sid = gw
        .apply_session_result(&json!({"session_id": "live-A", "stored_session_id": "stored-A"}), false)
        .unwrap();
    assert_eq!(sid, "live-A");
    assert_eq!(gw.stored_sid().as_deref(), Some("stored-A"));
    // a duplicate create reply must not re-arm an already-live session
    assert!(gw
        .apply_session_result(&json!({"session_id": "live-B", "stored_session_id": "stored-B"}), false)
        .is_none());
    assert_eq!(gw.sid().as_deref(), Some("live-A"));
    // a resume replaces the runtime id and takes the store key from the reply
    gw.apply_session_result(&json!({"session_id": "live-C", "session_key": "stored-C"}), true)
        .unwrap();
    assert_eq!(gw.sid().as_deref(), Some("live-C"));
    assert_eq!(gw.stored_sid().as_deref(), Some("stored-C"));
    // a reply with no store key keeps the one already validated
    gw.apply_session_result(&json!({"session_id": "live-D", "resumed": false}), true)
        .unwrap();
    assert_eq!(gw.stored_sid().as_deref(), Some("stored-C"));
}

#[test]
fn submit_refuses_when_not_ready() {
    let (gw, rx) = Gateway::with_request_timeout(Duration::from_millis(100));
    assert!(gw.submit("hello", "sub-1").is_none());
    match rx.recv_timeout(Duration::from_millis(500)) {
        Ok(Event::Note { text, err }) => {
            assert!(err);
            assert_eq!(text, "gateway not ready");
        }
        other => panic!("unexpected: {:?}", other),
    }
}

#[test]
fn reconnect_loop_uses_backoff_and_reports_failures() {
    // A gateway url that cannot dial: the tunnel is up (a real session is
    // covered by the device run), so connect fails on the websocket dial.
    let (gw, rx) = Gateway::with_request_timeout(Duration::from_millis(100));
    // No hosts configured: up() tries nothing and fails immediately — the
    // loop is exercised without spawning a single real ssh session. (The
    // loop against a REAL tunnel is the device evidence: the killed-gateway
    // recovery run.)
    let tunnel = Tunnel::new(GatewayConfig {
        hosts: vec![],
        ..GatewayConfig::default()
    });
    let events = gw.event_sender();
    let last: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let t = Arc::new(Mutex::new(tunnel));
    let rec = Reconnect::spawn(t.clone(), gw.clone(), last.clone(), events);
    // With no ssh child, tunnel.ensure() fails fast and the loop retries;
    // observe at least one ReconnectFailed within the deadline.
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut seen = 0;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(Event::ReconnectFailed { .. }) => seen += 1,
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break, // all senders gone
        }
        if seen >= 2 {
            break;
        }
    }
    rec.stop.store(true, Ordering::SeqCst);
    assert!(seen >= 2, "expected repeated reconnect failures, saw {}", seen);
    let _ = t;
}
