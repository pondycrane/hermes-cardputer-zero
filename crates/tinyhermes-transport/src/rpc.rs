//! The gateway client: JSON-RPC correlation by id, the reader loop, the
//! 10 s watchdog and reconnect on drop — the port of zeroagent's `Gateway`
//! plus its reconnect loop (issue #10 §P3).
//!
//! The frame classification follows zeroagent exactly:
//!
//! - a frame with a `method` and an `id` is a **server→client request**
//!   (`approval`, `clarify`, anything else). The app answers it with
//!   [`Gateway::respond`] — or, for a method it cannot render, with
//!   [`Gateway::respond_err`] using `-32601`: an empty `{}` result would
//!   read as success and let the agent act on an answer nobody gave.
//! - a frame with a `method` and no `id` is a **gateway event**
//!   (`message.delta`, `session.usage`, …). The canonical owner publishes
//!   approvals/clarify as `approval.request` / `clarify.request` *events*
//!   answered with the `approval.respond` / `clarify.respond` *methods*;
//!   the older inline server-request form is handled too, so a client that
//!   only knows one shape never loses the prompt.
//! - anything else with an `id` is a **response** to one of our requests,
//!   correlated by id so an error is attributed to the method that caused
//!   it instead of a generic row.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::tunnel::Tunnel;
use crate::ws::{Frame, WebSocket};

/// The 10 s watchdog (zeroagent `RESUME_TIMEOUT = 10.0`): a session request
/// that is not answered in time fires [`Event::Timeout`].
pub const RESUME_TIMEOUT: Duration = Duration::from_secs(10);
/// The startup resume-check's stored-list page size: the gateway's measured
/// ceiling (200; no limit returns 200 and `limit` 500 is `invalid_params`).
/// It matches the picker's `PICKER_LIMIT`, so `resume_checked`'s "a full
/// page is inconclusive" rule holds for the check as well (issue #38).
const STORED_LIST_LIMIT: usize = 200;
/// Ping interval (zeroagent's `websockets.connect(ping_interval=20)`).
const PING_INTERVAL: Duration = Duration::from_secs(20);
/// Ping timeout (the Python client's `ping_timeout` default): a keepalive
/// ping the peer does not answer within this closes the socket and the
/// reconnect loop takes over, instead of the client sitting "ready" forever.
const PING_TIMEOUT: Duration = Duration::from_secs(20);
/// Reader wakeup cadence: watchdog scan + ping check.
const READER_TICK: Duration = Duration::from_millis(250);
/// Reconnect backoff: start (zeroagent: 2.0 s), cap (zeroagent: 30 s).
const RECONNECT_DELAY_START: Duration = Duration::from_secs(2);
const RECONNECT_DELAY_MAX: Duration = Duration::from_secs(30);

/// JSON-RPC "method not found" — what an unsupported server request gets
/// instead of an empty success.
pub const ERROR_METHOD_NOT_FOUND: i64 = -32601;

/// The correlated result of one of our requests.
#[derive(Debug, Clone)]
pub enum Reply {
    Result(Value),
    Error { code: i64, message: String },
}

/// What the app loop consumes.
#[derive(Debug, Clone)]
pub enum Event {
    /// The dial succeeded and the subprotocol was accepted.
    Connected,
    /// A response to one of our requests, attributed to its method. `kind`
    /// is the watchdog name the request was armed with ("check" vs "list"
    /// for a `session.list`, say) — the app layer routes on it, the way
    /// zeroagent's `list_purpose` did.
    Response { id: u64, method: String, kind: Option<String>, reply: Reply },
    /// A gateway event (method with no id): `message.delta`,
    /// `approval.request`, `session.usage`, …
    GatewayEvent { kind: String, params: Value },
    /// A server→client request (method + id): `approval` / `clarify` inline,
    /// or anything else the app must answer with -32601.
    ServerRequest { id: u64, method: String, params: Value },
    /// The watchdog fired for one armed request (`kind` names it: "create",
    /// "resume", "check", "history", "list").
    Timeout { kind: String, payload: Option<Value> },
    /// A send failed: the socket is dead and the session is gone.
    SendFail(String),
    /// The reader ended. The string is the scrubbed socket error, when there
    /// was one.
    Closed(Option<String>),
    /// The reconnect loop failed once more (`attempt`, scrubbed reason).
    ReconnectFailed { attempt: u64, reason: String },
    /// The reconnect loop brought the gateway back up.
    Reconnected,
    /// A one-line note for the panel/log (zeroagent's `note` queue items).
    Note { text: String, err: bool },
}

struct Inflight {
    method: String,
    /// The armed watchdog deadline, when the request has one.
    deadline: Option<Instant>,
    kind: Option<String>,
    payload: Option<Value>,
}

pub struct GatewayState {
    /// The runtime session id — the one `prompt.submit` wants.
    pub sid: Option<String>,
    /// The store key — what session.list rows carry and what survives a
    /// restart. Never the runtime id.
    pub stored_sid: Option<String>,
    pub ready: bool,
}

struct Shared {
    /// The ONE writer everyone shares: requests, answers, keepalive pings,
    /// pong replies and close frames all go through this lock, so two
    /// `write_all`s can never interleave mid-frame on the same socket.
    writer: Mutex<Option<WebSocket>>,
    inflight: Mutex<HashMap<u64, Inflight>>,
    next_id: AtomicU64,
    state: Mutex<GatewayState>,
    /// The ticket secret currently in use, for scrubbing.
    ticket: Mutex<Option<String>>,
    /// Set by `close()` so the reader stops cleanly.
    closed: AtomicBool,
    /// Bumped by `connect()` before it dials; a reader whose generation no
    /// longer matches exits silently instead of feeding events from a
    /// replaced socket into the new session.
    generation: AtomicU64,
}

/// The gateway client. Cheap to clone; the reader thread holds one half.
#[derive(Clone)]
pub struct Gateway {
    shared: Arc<Shared>,
    events: std::sync::mpsc::Sender<Event>,
    /// The watchdog bound; 10 s in production, shrunk in tests.
    request_timeout: Duration,
}

impl Gateway {
    /// Build a client; events land on the returned receiver.
    pub fn new() -> (Gateway, std::sync::mpsc::Receiver<Event>) {
        Self::with_request_timeout(RESUME_TIMEOUT)
    }

    /// A different watchdog bound (tests shrink it).
    pub fn with_request_timeout(d: Duration) -> (Gateway, std::sync::mpsc::Receiver<Event>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let gw = Gateway {
            shared: Arc::new(Shared {
                writer: Mutex::new(None),
                inflight: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(10), // zeroagent starts ids at 10
                state: Mutex::new(GatewayState {
                    sid: None,
                    stored_sid: None,
                    ready: false,
                }),
                ticket: Mutex::new(None),
                closed: AtomicBool::new(false),
                generation: AtomicU64::new(1),
            }),
            events: tx,
            request_timeout: d,
        };
        (gw, rx)
    }

    /// Clone the event sender, for a caller-side note.
    pub fn event_sender(&self) -> std::sync::mpsc::Sender<Event> {
        self.events.clone()
    }

    // ── state ───────────────────────────────────────────────────────────
    pub fn sid(&self) -> Option<String> {
        self.shared.state.lock().unwrap().sid.clone()
    }

    pub fn stored_sid(&self) -> Option<String> {
        self.shared.state.lock().unwrap().stored_sid.clone()
    }

    pub fn set_session(&self, sid: Option<String>, stored_sid: Option<String>, ready: bool) {
        let mut s = self.shared.state.lock().unwrap();
        s.sid = sid;
        s.stored_sid = stored_sid;
        s.ready = ready;
    }

    pub fn ready(&self) -> bool {
        self.shared.state.lock().unwrap().ready
    }

    /// zeroagent `forget`: the session is gone, however alive the socket is.
    pub fn forget(&self) {
        let mut s = self.shared.state.lock().unwrap();
        s.ready = false;
        s.sid = None;
        s.stored_sid = None;
    }

    pub fn ticket_secret(&self) -> Option<String> {
        self.shared.ticket.lock().unwrap().clone()
    }

    /// Absorb a `session.create` / `session.resume` result into the session
    /// state (zeroagent's response handling, the transport half).
    ///
    /// `session_id` is the runtime id and must never become the stored key:
    /// the picker filter and `last_session` both need the key a restart can
    /// resume. A resume reply carries `session_key`/`resumed`, a create reply
    /// carries `stored_session_id`; when the reply carries no store key we
    /// keep the one `session.list` already validated. A duplicate create
    /// reply must not re-arm an already-live session (a resume is allowed to
    /// replace the current one — the picker path).
    ///
    /// Returns the runtime session id, or `None` for the ignored duplicate.
    pub fn apply_session_result(&self, res: &Value, is_resume: bool) -> Option<String> {
        let sid = res.get("session_id").and_then(|v| v.as_str())?;
        {
            let s = self.shared.state.lock().unwrap();
            if !is_resume && s.sid.is_some() {
                return None;
            }
        }
        let mut s = self.shared.state.lock().unwrap();
        let stored = res
            .get("stored_session_id")
            .and_then(|v| v.as_str())
            .or_else(|| res.get("session_key").and_then(|v| v.as_str()))
            .or_else(|| res.get("resumed").and_then(|v| v.as_str()))
            .map(String::from)
            .or_else(|| s.stored_sid.clone());
        s.sid = Some(sid.to_string());
        s.stored_sid = stored;
        s.ready = true;
        Some(sid.to_string())
    }

    // ── connect ─────────────────────────────────────────────────────────
    /// Mint a ticket, dial, then either check the stored session or create
    /// one (zeroagent `connect`). A stored id is resumed only after a
    /// `session.list` row confirms the gateway still knows it; an unknown id
    /// means the file is stale, and the app clears it rather than resuming.
    /// Must be called off the UI thread: the mint and the dial block.
    pub fn connect(&self, tunnel: &mut Tunnel, last: Option<&str>) -> Result<(), String> {
        // A new connection replaces any pre-existing one, FIRST: a hung-but-
        // open socket must not keep its reader alive across the reconnect,
        // feeding stale events into the new session (zeroagent's
        // create-timeout path closes the ws before it reconnects). Bumping
        // the generation before the close makes the old reader exit
        // silently, without a second Closed event.
        let gen = self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut guard = self.shared.writer.lock().unwrap();
            if let Some(old) = guard.as_mut() {
                let _ = old.write(&Frame::Close(Some((1000, String::new()))));
                old.shutdown();
            }
            *guard = None;
        }
        // Mint, and read the gateway's ACTUAL port from the ticket's URL:
        // this deployment's gateway rebinds an ephemeral port on restart, so
        // the forward the master was started with can be stale. When the
        // minted port differs from the forwarded one, re-aim the forward and
        // mint again over the new master (the ticket is single-use; a mint
        // is one round trip over the ControlMaster).
        let mut ticket = tunnel.ticket()?;
        for _ in 0..2 {
            let served = ticket.remote_port;
            if served == tunnel.forwarded_remote() {
                break;
            }
            if !tunnel.reforward(served) {
                return Err(format!(
                    "tunnel: cannot forward to the gateway on port {}",
                    served
                ));
            }
            ticket = tunnel.ticket()?;
        }
        *self.shared.ticket.lock().unwrap() = Some(ticket.secret.clone());

        let (host, port, path_and_query) = match crate::urlsplit(&ticket.url) {
            Some((_, netloc, path, query, _)) => {
                let (h, p) = netloc.split_once(':').unwrap_or((&netloc, "80"));
                let pq = if query.is_empty() {
                    path
                } else {
                    format!("{}?{}", path, query)
                };
                (h.to_string(), p.parse().unwrap_or(80u16), pq)
            }
            None => return Err("bad gateway url".to_string()),
        };
        let ws = WebSocket::connect(&host, port, &path_and_query, &ticket.protocols)
            .map_err(|e| crate::scrub(&format!("websocket: {}", e), Some(&ticket.secret)))?;
        if !ticket.protocols.is_empty() {
            match &ws.subprotocol {
                Some(chosen) if ticket.protocols.iter().any(|p| p == chosen) => {}
                other => {
                    let shown = other.clone().unwrap_or_else(|| "none".to_string());
                    let shown = crate::scrub(&shown, Some(&ticket.secret));
                    ws.shutdown();
                    return Err(format!("gateway selected subprotocol {:?}", shown));
                }
            }
        }
        *self.shared.writer.lock().unwrap() = Some(ws);

        // A fresh connection means a fresh session state.
        {
            let mut s = self.shared.state.lock().unwrap();
            s.sid = None;
            s.stored_sid = None;
            s.ready = false;
        }
        self.shared.inflight.lock().unwrap().clear();
        self.shared.closed.store(false, Ordering::SeqCst);

        let reader_shared = self.shared.clone();
        let events = self.events.clone();
        let reader_stream = match self.shared.writer.lock().unwrap().as_ref() {
            Some(w) => w.stream().try_clone().map_err(|e| e.to_string())?,
            None => return Err("not connected".to_string()),
        };
        let reader_ws = WebSocket::from_stream(reader_stream, None);
        std::thread::Builder::new()
            .name("gateway-reader".into())
            .spawn(move || reader_loop(reader_shared, events, reader_ws, gen))
            .map_err(|e| format!("reader thread: {}", e))?;

        let _ = self.events.send(Event::Connected);

        // session.list first when a stored id exists: resuming an id the
        // store no longer has must clear the file and create, not error.
        let rid = if last.is_some() {
            self.call_armed(
                "session.list",
                json!({"scope": "stored", "limit": STORED_LIST_LIMIT, "picker": true}),
                "check",
                None,
            )
        } else {
            self.call_armed("session.create", json!({"source": "cli"}), "create", None)
        };
        if rid.is_none() {
            return Err("send failed: socket dead".to_string());
        }
        Ok(())
    }

    // ── requests ────────────────────────────────────────────────────────
    /// Send a request and correlate its response by id (zeroagent `_rpc`).
    /// Returns the id, or `None` when the send failed (the failure is also
    /// surfaced as [`Event::SendFail`]).
    pub fn call(&self, method: &str, params: Value) -> Option<u64> {
        let rid = self.shared.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.inflight.lock().unwrap().insert(
            rid,
            Inflight {
                method: method.to_string(),
                deadline: None,
                kind: None,
                payload: None,
            },
        );
        match self.send_json(json!({
            "jsonrpc": "2.0", "id": rid, "method": method, "params": params
        })) {
            Ok(()) => Some(rid),
            Err(e) => {
                self.pop_inflight(rid);
                let _ = self.events.send(Event::SendFail(format!("send failed: {}", e)));
                None
            }
        }
    }

    /// Send a request with the watchdog armed (zeroagent `arm`): a reply
    /// cancels the timer; a fire pops the request itself, so a late reply is
    /// attributed to nothing and dropped.
    pub fn call_armed(
        &self,
        method: &str,
        params: Value,
        kind: &str,
        payload: Option<Value>,
    ) -> Option<u64> {
        let rid = self.call(method, params)?;
        self.arm(rid, kind, payload);
        Some(rid)
    }

    /// Arm the watchdog on an already-sent request (zeroagent's later `arm`).
    pub fn arm(&self, rid: u64, kind: &str, payload: Option<Value>) {
        if let Some(entry) = self.shared.inflight.lock().unwrap().get_mut(&rid) {
            entry.deadline = Some(Instant::now() + self.request_timeout);
            entry.kind = Some(kind.to_string());
            entry.payload = payload;
        }
    }

    fn pop_inflight(&self, rid: u64) -> Option<(String, Option<String>, Option<Value>)> {
        self.shared
            .inflight
            .lock()
            .unwrap()
            .remove(&rid)
            .map(|e| (e.method, e.kind, e.payload))
    }

    /// Answer a server request with a result (zeroagent `respond`).
    pub fn respond(&self, req_id: u64, result: Value) -> bool {
        match self.send_json(json!({"jsonrpc": "2.0", "id": req_id, "result": result})) {
            Ok(()) => true,
            Err(e) => {
                let _ = self.events.send(Event::SendFail(format!("answer failed: {}", e)));
                false
            }
        }
    }

    /// Answer a server request we cannot handle with a JSON-RPC error
    /// (zeroagent `respond_err`). Silently replying `{}` would tell the
    /// gateway the request succeeded and let the agent act on an answer
    /// nobody gave; `-32601` makes it fail fast instead of parking.
    pub fn respond_err(&self, req_id: u64, code: i64, message: &str) -> bool {
        match self.send_json(json!({
            "jsonrpc": "2.0", "id": req_id,
            "error": {"code": code, "message": message}
        })) {
            Ok(()) => true,
            Err(e) => {
                let _ = self.events.send(Event::SendFail(format!("answer failed: {}", e)));
                false
            }
        }
    }

    /// `prompt.submit` with the runtime session id; a no-op when the session
    /// is not ready (zeroagent `submit`).
    pub fn submit(&self, text: &str, submission_id: &str) -> Option<u64> {
        if !self.ready() {
            let _ = self.events.send(Event::Note {
                text: "gateway not ready".into(),
                err: true,
            });
            return None;
        }
        let sid = self.sid()?;
        self.call(
            "prompt.submit",
            json!({"session_id": sid, "submission_id": submission_id, "text": text}),
        )
    }

    /// One frame through the shared writer: the request, the keepalive ping,
    /// the pong reply and the close all go out under this lock, so two
    /// writers can never interleave mid-frame on the same socket.
    fn send_json(&self, v: Value) -> Result<(), String> {
        let body = serde_json::to_string(&v).map_err(|e| e.to_string())?;
        let mut guard = self.shared.writer.lock().unwrap();
        let ws = guard.as_mut().ok_or_else(|| "not connected".to_string())?;
        ws.write(&Frame::Text(body)).map_err(|e| e.to_string())
    }

    /// Close the WebSocket politely (zeroagent `close`): the reader stops
    /// without a second `Closed`, and the writer is dropped.
    pub fn close(&self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        let mut guard = self.shared.writer.lock().unwrap();
        if let Some(ws) = guard.as_mut() {
            let _ = ws.write(&Frame::Close(Some((1000, String::new()))));
            ws.shutdown();
        }
        *guard = None;
    }
}

/// One frame through the shared writer lock (the reader thread's route for
/// its pong replies, keepalive pings and close echoes).
fn send_frame(shared: &Shared, frame: Frame) -> Result<(), String> {
    let mut guard = shared.writer.lock().unwrap();
    let ws = guard.as_mut().ok_or_else(|| "not connected".to_string())?;
    ws.write(&frame).map_err(|e| e.to_string())
}

/// The reader loop: classify frames, correlate responses, fire the watchdog.
/// The 20 s keepalive ping AND its timeout live here, exactly where
/// `websockets.connect(ping_interval=20, ping_timeout=20)` put them for the
/// Python client: a peer that keeps the TCP connection open but never
/// answers is closed and the reconnect loop takes over.
fn reader_loop(
    shared: Arc<Shared>,
    events: std::sync::mpsc::Sender<Event>,
    mut ws: WebSocket,
    gen: u64,
) {
    ws.stream()
        .set_read_timeout(Some(READER_TICK))
        .ok();
    let mut last_ping = Instant::now();
    // The keepalive ping we sent and are waiting to see answered.
    let mut ping_sent: Option<Instant> = None;
    let replaced = |shared: &Shared| -> bool {
        shared.closed.load(Ordering::SeqCst) || shared.generation.load(Ordering::SeqCst) != gen
    };
    loop {
        if replaced(&shared) {
            return;
        }
        match ws.read() {
            Ok(Frame::Text(text)) => {
                last_ping = Instant::now();
                ping_sent = None;
                let msg: Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(_) => continue, // a malformed frame must not kill the reader
                };
                classify(&shared, &events, msg);
            }
            Ok(Frame::Pong(_)) => {
                // The peer answered our keepalive ping: it is alive.
                ping_sent = None;
            }
            Ok(Frame::Ping(payload)) => {
                // A ping from the server: the RFC wants a pong with the same
                // payload, through the shared writer.
                last_ping = Instant::now();
                ping_sent = None;
                let _ = send_frame(&shared, Frame::Pong(payload));
            }
            Ok(Frame::Close(close)) => {
                // Echo the close politely (best effort) and surface it.
                let _ = send_frame(&shared, Frame::Close(close));
                let _ = events.send(Event::Closed(None));
                return;
            }
            Ok(Frame::Binary(_)) => {
                last_ping = Instant::now();
                ping_sent = None;
            }
            Err(crate::ws::WsError::Io(e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                // Quiet lane: the keepalive ping and its timeout.
                if last_ping.elapsed() >= PING_INTERVAL {
                    last_ping = Instant::now();
                    if send_frame(&shared, Frame::Ping(b"keepalive".to_vec())).is_err() {
                        if !replaced(&shared) {
                            let _ = events.send(Event::Closed(Some("ping failed".into())));
                        }
                        return;
                    }
                    ping_sent = Some(Instant::now());
                }
                if let Some(sent) = ping_sent {
                    if sent.elapsed() >= PING_TIMEOUT {
                        if !replaced(&shared) {
                            let _ = events.send(Event::Closed(Some(format!(
                                "keepalive: no pong within {:?}",
                                PING_TIMEOUT
                            ))));
                        }
                        return;
                    }
                }
            }
            Err(e) => {
                // A deliberate close or a replaced connection ends the
                // reader silently; a real socket error is surfaced once.
                if !replaced(&shared) {
                    let secret = shared.ticket.lock().unwrap().clone();
                    let _ =
                        events.send(Event::Closed(Some(crate::scrub(&e.to_string(), secret.as_deref()))));
                }
                return;
            }
        }
        fire_expired(&shared, &events);
    }
}

fn fire_expired(shared: &Arc<Shared>, events: &std::sync::mpsc::Sender<Event>) {
    let now = Instant::now();
    let expired: Vec<(String, Option<Value>)> = {
        let mut map = shared.inflight.lock().unwrap();
        let ids: Vec<u64> = map
            .iter()
            .filter(|(_, e)| matches!(&e.deadline, Some(d) if *d <= now))
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .filter_map(|id| map.remove(&id).and_then(|e| e.kind.map(|k| (k, e.payload))))
            .collect()
    };
    for (kind, payload) in expired {
        let _ = events.send(Event::Timeout { kind, payload });
    }
}

fn classify(shared: &Arc<Shared>, events: &std::sync::mpsc::Sender<Event>, msg: Value) {
    if !msg.is_object() {
        return;
    }
    let method = msg.get("method").and_then(|m| m.as_str()).map(String::from);

    if let Some(m) = method {
        // server->client request (approval / clarify and friends): answer it
        // or the turn hangs. A method with no id is a gateway event.
        let id = msg.get("id").and_then(as_id);
        match id {
            Some(id) => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let _ = events.send(Event::ServerRequest { id, method: m, params });
            }
            None => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let _ = events.send(Event::GatewayEvent { kind: m, params });
            }
        }
        return;
    }

    // Response to one of our requests: correlate it by id so an error is
    // attributed to the method that caused it instead of a generic row.
    let rid = match msg.get("id").and_then(as_id) {
        Some(id) => id,
        None => return,
    };
    let Some(entry) = shared.inflight.lock().unwrap().remove(&rid) else {
        return; // a late reply is attributed to nothing and dropped
    };
    let reply = if let Some(err) = msg.get("error") {
        Reply::Error {
            code: err.get("code").and_then(|c| c.as_i64()).unwrap_or(-32000),
            message: err
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("request failed")
                .to_string(),
        }
    } else {
        Reply::Result(msg.get("result").cloned().unwrap_or(Value::Null))
    };
    let _ = events.send(Event::Response {
        id: rid,
        method: entry.method,
        kind: entry.kind,
        reply,
    });
}

/// A JSON-RPC id here is a number; the gateway's server-request ids are too.
fn as_id(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

/// The reconnect loop (zeroagent `reconnect` + `ensure_reconnect`): re-mint
/// a ticket and dial again — a ticket is single-use, so every attempt needs
/// a fresh one — with a doubling 2→30 s backoff. Started at most once,
/// however many close frames arrive.
pub struct Reconnect {
    handle: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Reconnect {
    /// Spawn the loop if it is not already running. `last` is the stored
    /// session id to resume (re-checked via `session.list` by `connect`).
    pub fn spawn(
        tunnel: Arc<Mutex<Tunnel>>,
        gw: Gateway,
        last: Arc<Mutex<Option<String>>>,
        events: std::sync::mpsc::Sender<Event>,
    ) -> Reconnect {
        // True the moment spawn returns: a caller that decides on
        // is_running() right after spawning (two close events arriving
        // together, say) must not spawn a second loop. zeroagent sets its
        // reconnecting flag synchronously before the task starts.
        let running = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let running = running.clone();
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("gateway-reconnect".into())
                .spawn(move || {
                    let mut delay = RECONNECT_DELAY_START;
                    let mut attempt: u64 = 0;
                    while !stop.load(Ordering::SeqCst) && !gw.ready() {
                        let ok = {
                            let mut t = tunnel.lock().unwrap();
                            t.ensure()
                        };
                        if !ok {
                            let reason = {
                                let t = tunnel.lock().unwrap();
                                tail_chars(&crate::scrub(&t.last_error(), gw.ticket_secret().as_deref()), 120)
                            };
                            let _ = events.send(Event::ReconnectFailed { attempt, reason });
                            if stopped_or_sleep(&stop, delay) {
                                break;
                            }
                            delay = (delay * 2).min(RECONNECT_DELAY_MAX);
                            attempt += 1;
                            continue;
                        }
                        let stored = last.lock().unwrap().clone();
                        match gw.connect(&mut tunnel.lock().unwrap(), stored.as_deref()) {
                            Ok(()) => {
                                let _ = events.send(Event::Reconnected);
                                break;
                            }
                            Err(err) => {
                                attempt += 1;
                                let _ = events.send(Event::ReconnectFailed { attempt, reason: err });
                                if stopped_or_sleep(&stop, delay) {
                                    break;
                                }
                                delay = (delay * 2).min(RECONNECT_DELAY_MAX);
                            }
                        }
                    }
                    running.store(false, Ordering::SeqCst);
                })
                .ok()
        };
        if handle.is_none() {
            // The loop could not be started: do not leave a stuck "running".
            running.store(false, Ordering::SeqCst);
        }
        Reconnect {
            handle,
            running,
            stop,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

/// Sleep one backoff step in small quanta, checking `stop` before each slice:
/// a drop must not wait out a 30 s sleep before it can proceed.
fn stopped_or_sleep(stop: &AtomicBool, d: Duration) -> bool {
    if stop.load(Ordering::SeqCst) {
        return true;
    }
    let deadline = Instant::now() + d;
    while Instant::now() < deadline {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    stop.load(Ordering::SeqCst)
}

fn tail_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        s.to_string()
    } else {
        s.chars().skip(count - n).collect()
    }
}

impl Drop for Reconnect {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Bounded: the loop wakes within the quantum above; after the wait
        // the handle detaches and the loop exits on its next stop check (an
        // in-flight dial or tunnel rebuild cannot be preempted, but the
        // caller is not held hostage by the backoff sleep).
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.running.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.handle.take();
    }
}

#[cfg(test)]
mod tests;
