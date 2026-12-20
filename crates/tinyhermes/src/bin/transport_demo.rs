//! The P3 demo target: the transport exit criterion on a real stream
//! (issue #10 §P3) — tunnel up, ticket minted over the same ssh session,
//! the hand-rolled WebSocket dialed, a prompt submitted, the turn streamed,
//! and a killed gateway recovered **without restarting the client**.
//!
//! This is deliberately not the app: no panel, no keypad, no screens (P4).
//! It prints the observed stream as timestamped lines, which is the
//! evidence `docs/p3/` captures.
//!
//!     transport-demo [--config PATH] [--host H]… [--user U] [--key PATH]
//!                    [--hermes PATH] [--prompt TEXT] [--resume SID]
//!                    [--watch] [--settle SECS]
//!
//! `--watch` keeps the client alive after the turn (the reconnect
//! evidence), `--settle N` exits N seconds after the turn completes
//! (default: exit immediately). A ticket is a credential: it is minted at
//! runtime, held in memory only, and scrubbed from every line printed.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tinyhermes_input::signals;
use tinyhermes_transport::rpc::{Reconnect, Reply, ERROR_METHOD_NOT_FOUND};
use tinyhermes_transport::{Event, Gateway, GatewayConfig, Tunnel};

const USAGE: &str = "transport-demo [--config PATH] [--host H]… [--user U] [--key PATH] \
[--hermes PATH] [--prompt TEXT] [--resume SID] [--watch] [--settle SECS]";

/// The picker/list limit the client uses: the gateway's measured ceiling
/// (200). A list at the cap makes a missing stored id inconclusive.
const PICKER_LIMIT: usize = 200;

struct Args {
    config: Option<String>,
    hosts: Vec<String>,
    user: Option<String>,
    key: Option<String>,
    hermes: Option<String>,
    prompt: String,
    resume: Option<String>,
    watch: bool,
    settle: u64,
    /// Submit the prompt again every N seconds (the recovery evidence: a
    /// turn on each side of a killed gateway).
    reprompt: u64,
}

fn parse_args() -> Args {
    let mut a = Args {
        config: None,
        hosts: vec![],
        user: None,
        key: None,
        hermes: None,
        prompt: "Reply with exactly: tinyhermes transport ok".to_string(),
        resume: None,
        watch: false,
        settle: 0,
        reprompt: 0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--config" => a.config = it.next(),
            "--host" => {
                if let Some(h) = it.next() {
                    a.hosts.push(h)
                }
            }
            "--user" => a.user = it.next(),
            "--key" => a.key = it.next(),
            "--hermes" => a.hermes = it.next(),
            "--prompt" => {
                if let Some(p) = it.next() {
                    a.prompt = p
                }
            }
            "--resume" => a.resume = it.next(),
            "--watch" => a.watch = true,
            "--reprompt" => {
                if let Some(v) = it.next() {
                    a.reprompt = v.parse().unwrap_or(0)
                }
            }
            "--settle" => {
                if let Some(s) = it.next() {
                    a.settle = s.parse().unwrap_or(0)
                }
            }
            other => {
                eprintln!("transport-demo: unknown argument {other}\n{USAGE}");
                std::process::exit(2);
            }
        }
    }
    a
}

/// A submission id in uuid4 shape, from /dev/urandom (no uuid crate).
fn submission_id() -> String {
    let mut b = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex = b.iter().map(|x| format!("{:02x}", x)).collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// One accumulated assistant turn: reply chunks with zeroagent's offset
/// dedup (`(turn_id, segment) -> offset`), and the buffered reasoning.
struct Turn {
    text: String,
    seg_off: HashMap<(String, i64), i64>,
    thought: String,
}

impl Turn {
    fn new() -> Turn {
        Turn {
            text: String::new(),
            seg_off: HashMap::new(),
            thought: String::new(),
        }
    }
}

/// Everything the event handlers need, so no handler signature grows a wall
/// of parameters.
struct Ctx {
    gw: Gateway,
    tunnel: Arc<Mutex<Tunnel>>,
    /// The store key the next reconnect resumes (zeroagent's
    /// `last_session`, in memory for the demo).
    last: Arc<Mutex<Option<String>>>,
    rec: Mutex<Option<Reconnect>>,
    args: Args,
    t0: Instant,
}

impl Ctx {
    fn ts(&self) -> String {
        format!("[{:>7.2}s]", self.t0.elapsed().as_secs_f32())
    }

    fn ensure_reconnect(&self) {
        let mut slot = self.rec.lock().unwrap();
        let running = slot.as_ref().map(|r| r.is_running()).unwrap_or(false);
        if !running {
            *slot = Some(Reconnect::spawn(
                self.tunnel.clone(),
                self.gw.clone(),
                self.last.clone(),
                self.gw.event_sender(),
            ));
        }
    }
}

fn main() {
    let args = parse_args();
    let _term = signals::install();
    let t0 = Instant::now();

    let mut cfg = match &args.config {
        Some(p) => GatewayConfig::load_from(Some(p)),
        None => GatewayConfig::load(),
    };
    if !args.hosts.is_empty() {
        cfg.hosts = args.hosts.clone();
    }
    if let Some(u) = &args.user {
        cfg.user = u.clone();
    }
    if let Some(k) = &args.key {
        cfg.ssh_key = tinyhermes_transport::config::expanduser(k);
    }
    if let Some(h) = &args.hermes {
        cfg.hermes = h.clone();
    }

    println!(
        "transport-demo: hosts={:?} user={} local_port={} remote_port={} ctl={}",
        cfg.hosts, cfg.user, cfg.local_port, cfg.remote_port, cfg.ssh_ctl
    );

    let reprompt_secs = args.reprompt;
    let tunnel = Arc::new(Mutex::new(Tunnel::new(cfg)));
    let (gw, rx) = Gateway::new();
    let ctx = Ctx {
        gw: gw.clone(),
        tunnel: tunnel.clone(),
        last: Arc::new(Mutex::new(args.resume.clone())),
        rec: Mutex::new(None),
        args,
        t0,
    };

    // The first connect runs on the reconnect thread too, so the initial
    // path is the same loop a dropped gateway hits (zeroagent: run() spawns
    // reconnect() for the first attempt as well).
    ctx.ensure_reconnect();

    let mut turn = Turn::new();
    let mut submitted = false;
    let mut completed_at: Option<Instant> = None;
    let mut closes: u64 = 0;
    let mut next_reprompt = if reprompt_secs > 0 {
        Some(Instant::now() + Duration::from_secs(reprompt_secs))
    } else {
        None
    };

    loop {
        if signals::requested() {
            println!("{} signal — exiting", ctx.ts());
            break;
        }
        let ev = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(ev) => ev,
            Err(_) => {
                if let Some(done) = completed_at {
                    if !ctx.args.watch && done.elapsed() >= Duration::from_secs(ctx.args.settle) {
                        println!("{} turn complete — exiting", ctx.ts());
                        break;
                    }
                    if let (Some(when), true) = (next_reprompt, reprompt_secs > 0) {
                        if Instant::now() >= when && ctx.gw.ready() {
                            next_reprompt = Some(Instant::now() + Duration::from_secs(reprompt_secs));
                            println!("{} prompt.submit (again): {:?}", ctx.ts(), ctx.args.prompt);
                            ctx.gw.submit(&ctx.args.prompt, &submission_id());
                        }
                    }
                }
                continue;
            }
        };
        match ev {
            Event::Connected => {
                println!("{} ws: connected (subprotocol accepted)", ctx.ts());
            }
            Event::Response { method, reply, .. } => {
                on_response(&ctx, &method, reply, &mut turn, &mut submitted);
            }
            Event::GatewayEvent { kind, params } => {
                if on_gateway_event(&ctx, &kind, params, &mut turn) {
                    completed_at = Some(Instant::now());
                }
            }
            Event::ServerRequest { id, method, params } => {
                on_server_request(&ctx, id, &method, params);
            }
            Event::Timeout { kind, payload: _ } => {
                on_timeout(&ctx, &kind);
            }
            Event::SendFail(e) => {
                println!("{} sendfail: {}", ctx.ts(), e);
                ctx.gw.forget();
                ctx.ensure_reconnect();
            }
            Event::Closed(err) => {
                closes += 1;
                println!(
                    "{} ws closed (#{}) — reconnecting without a restart: {}",
                    ctx.ts(),
                    closes,
                    err.unwrap_or_else(|| "no error".into())
                );
                ctx.gw.forget();
                ctx.ensure_reconnect();
            }
            Event::ReconnectFailed { attempt, reason } => {
                println!(
                    "{} reconnect #{} failed: {} — retrying with backoff",
                    ctx.ts(),
                    attempt,
                    reason
                );
            }
            Event::Reconnected => {
                println!("{} reconnected: tunnel + ticket + ws are back", ctx.ts());
            }
            Event::Note { text, err } => {
                println!("{} note{}: {}", ctx.ts(), if err { "(err)" } else { "" }, text);
            }
        }
    }

    // Cleanup: stop the reconnect loop, close the ws, close the tunnel —
    // no ssh left behind.
    ctx.rec.lock().unwrap().take();
    gw.close();
    if let Ok(mut t) = tunnel.lock() {
        t.down();
    }
    // Grace plus one more sweep: a long-lived `ssh -N -L` can only be
    // spawned while its loop holds the tunnel mutex (up() via ensure or
    // reforward), and this path waits on that mutex before sweeping, so
    // the first down() ran after such a spawn. The second sweep catches a
    // straggler anyway before the process exits; it is cheap when nothing
    // is left. (A control-path `ssh` the loop might still mint with is
    // short-lived and fails fast once the master is gone.)
    std::thread::sleep(Duration::from_millis(300));
    if let Ok(mut t) = tunnel.lock() {
        t.down();
    }
    println!("{} transport-demo: gone", ctx.ts());
}

/// The session-flow half of zeroagent's response handling: create / resume /
/// resume-check / history, each with its own fallback.
fn on_response(ctx: &Ctx, method: &str, reply: Reply, turn: &mut Turn, submitted: &mut bool) {
    let res = match reply {
        Reply::Result(v) => v,
        Reply::Error { code, message } => {
            if method == "client.capabilities" {
                // A gateway without server→client requests refuses this;
                // zeroagent's note path shows it and moves on.
                println!(
                    "{} note: client.capabilities refused ({}): {}",
                    ctx.ts(),
                    code,
                    message
                );
                return;
            }
            if method == "session.resume" {
                // zeroagent: not_found / busy → clear the stored key, start fresh.
                println!("{} resume failed: {} — new session", ctx.ts(), message);
                *ctx.last.lock().unwrap() = None;
                ctx.gw.forget();
                create_session(ctx);
                return;
            }
            println!("{} {}: error {}: {}", ctx.ts(), method, code, message);
            return;
        }
    };
    match method {
        "session.create" | "session.resume" => {
            let is_resume = method == "session.resume";
            match ctx.gw.apply_session_result(&res, is_resume) {
                Some(sid) => {
                    let stored = ctx.gw.stored_sid().unwrap_or_default();
                    // remember_session: only a store key is kept for the next
                    // reconnect's resume-check.
                    if !stored.is_empty() {
                        *ctx.last.lock().unwrap() = Some(stored.clone());
                    }
                    println!(
                        "{} {}: session_id={} stored={}{}",
                        ctx.ts(),
                        method,
                        sid,
                        if stored.is_empty() { "-" } else { &stored },
                        if is_resume { " (resumed)" } else { "" }
                    );
                    // zeroagent advertises its answer channels right after
                    // the session is live; without this a gateway older
                    // than events withdraws every approval/clarify instead
                    // of sending it.
                    ctx.gw
                        .call("client.capabilities", serde_json::json!({"server_requests": true}));
                    if !*submitted && !ctx.args.prompt.is_empty() {
                        *submitted = true;
                        println!("{} prompt.submit: {:?}", ctx.ts(), ctx.args.prompt);
                        ctx.gw.submit(&ctx.args.prompt, &submission_id());
                    }
                }
                None => {} // a duplicate create reply: the session is live
            }
        }
        "session.list" => {
            // The resume-check: resume the row that still carries the stored
            // id; an id the store no longer knows clears the key and creates.
            let want = ctx.last.lock().unwrap().clone().unwrap_or_default();
            let rows = res
                .get("sessions")
                .and_then(|r| r.as_array())
                .cloned()
                .unwrap_or_default();
            let row_sid = |r: &serde_json::Value| -> Option<String> {
                for key in ["id", "session_key", "resolved_id", "session_id"] {
                    if let Some(v) = r.get(key).and_then(|v| v.as_str()) {
                        if !v.is_empty() {
                            return Some(v.to_string());
                        }
                    }
                }
                None
            };
            let found = rows
                .iter()
                .find(|r| row_sid(r).as_deref() == Some(want.as_str()));
            if want.is_empty() {
                create_session(ctx);
            } else if found.is_some() {
                println!("{} resume-check: stored id is known — resuming", ctx.ts());
                resume_session(ctx, &want);
            } else if rows.len() >= PICKER_LIMIT {
                // list truncated: absence proves nothing, let resume decide
                println!("{} resume-check: list truncated — trying resume", ctx.ts());
                resume_session(ctx, &want);
            } else {
                println!("{} resume-check: stored id is gone — new session", ctx.ts());
                *ctx.last.lock().unwrap() = None;
                create_session(ctx);
            }
        }
        "session.history" => {
            let msgs = res
                .get("messages")
                .and_then(|m| m.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            println!("{} session.history: {} stored messages replayed", ctx.ts(), msgs);
        }
        other => {
            println!("{} {}: ok", ctx.ts(), other);
        }
    }
    let _ = turn;
}

fn create_session(ctx: &Ctx) {
    ctx.gw
        .call_armed("session.create", serde_json::json!({"source": "cli"}), "create", None);
}

fn resume_session(ctx: &Ctx, sid: &str) {
    ctx.gw.call_armed(
        "session.resume",
        serde_json::json!({"session_id": sid}),
        "resume",
        None,
    );
}

/// Returns true when the turn is complete (message.complete).
fn on_gateway_event(ctx: &Ctx, kind: &str, params: serde_json::Value, turn: &mut Turn) -> bool {
    if kind == "event" {
        // The gateway's event channel: a method named `event` whose params
        // carry `{"type": <kind>, "payload": {…}}` — unwrap it like
        // zeroagent's dispatch does and re-classify.
        let inner = params
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let pl = params.get("payload").cloned().unwrap_or(serde_json::Value::Null);
        return on_gateway_event(ctx, &inner, pl, turn);
    }
    match kind {
        "message.delta" => {
            let seg = params.get("segment").and_then(|v| v.as_i64());
            let off = params.get("offset").and_then(|v| v.as_i64());
            let tid = params
                .get("turn_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let text = params.get("text").and_then(|v| v.as_str()).unwrap_or("");
            if params.get("text").map(|v| v.is_null()).unwrap_or(false) {
                return false; // null text: the segment boundary
            }
            if let (Some(seg), Some(off)) = (seg, off) {
                let applied = turn
                    .seg_off
                    .get(&(tid.clone(), seg))
                    .copied()
                    .unwrap_or(0);
                if off < applied {
                    return false; // already applied this chunk
                }
                turn.seg_off
                    .insert((tid, seg), off + text.chars().count() as i64);
            }
            turn.text.push_str(text);
        }
        "thinking.delta" | "reasoning.delta" => {
            if let Some(t) = params.get("text").and_then(|v| v.as_str()) {
                turn.thought.push_str(t);
            }
        }
        "tool.generating" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("tool");
            println!("{} tool.generating: {}", ctx.ts(), name);
        }
        "tool.start" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("tool");
            println!("{} tool.start: {}", ctx.ts(), name);
        }
        "tool.complete" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("tool");
            println!("{} tool.complete: {}", ctx.ts(), name);
        }
        "message.complete" => {
            let final_text = params
                .get("text")
                .or_else(|| params.get("rendered"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            // The final text is the turn's authoritative reply; the streamed
            // deltas were its preview. Prefer the final when it is there.
            if !final_text.is_empty() {
                turn.text = final_text.to_string();
            }
            println!("{} message.complete: reply = {:?}", ctx.ts(), turn.text);
            if let Some(u) = params.get("usage") {
                println!("{} usage: {}", ctx.ts(), u);
            }
            return true;
        }
        "session.usage" => {
            if let Some(u) = params.get("usage") {
                if let Some(model) = u.get("model").and_then(|v| v.as_str()) {
                    println!("{} session.usage: model={}", ctx.ts(), model);
                }
            }
        }
        "session.reclaimed" => {
            println!("{} session.reclaimed — re-creating", ctx.ts());
            ctx.gw.forget();
            create_session(ctx);
        }
        "approval.request" => {
            // The canonical owner: an event, answered with the
            // approval.respond *method*.
            answer_approval(
                ctx,
                params.get("command").or_else(|| params.get("description"))
                    .and_then(|v| v.as_str()).unwrap_or(""),
                &params.get("choices")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect::<Vec<_>>())
                    .unwrap_or_default(),
            );
            let mut p = serde_json::json!({
                "prompt_id": params.get("prompt_id").cloned().unwrap_or(serde_json::Value::Null),
                "execution_generation": params.get("execution_generation").cloned().unwrap_or(serde_json::Value::Null),
                "choice": "deny",
            });
            if let Some(sid) = ctx.gw.sid() {
                p["session_id"] = serde_json::Value::String(sid);
            }
            ctx.gw.call("approval.respond", p);
        }
        "clarify.request" => {
            println!(
                "{} clarify.request (event): {:?} — answering with an empty (skipped) answer",
                ctx.ts(),
                params.get("question").and_then(|v| v.as_str()).unwrap_or("")
            );
            let mut p = serde_json::json!({
                "prompt_id": params.get("prompt_id").cloned().unwrap_or(serde_json::Value::Null),
                "execution_generation": params.get("execution_generation").cloned().unwrap_or(serde_json::Value::Null),
                "answer": "",
            });
            if let Some(sid) = ctx.gw.sid() {
                p["session_id"] = serde_json::Value::String(sid);
            }
            ctx.gw.call("clarify.respond", p);
        }
        "approval.cancelled" | "approval.settled" | "clarify.settled" | "request.cancel" => {
            println!("{} {}", ctx.ts(), kind);
        }
        "error" => {
            let m = params.get("message").and_then(|v| v.as_str()).unwrap_or("error");
            println!("{} error event: {}", ctx.ts(), m);
        }
        other => {
            // The wide event set the gateway carries; the reducer is P4.
            let brief = serde_json::to_string(&params).unwrap_or_default();
            println!(
                "{} event {}: {}",
                ctx.ts(),
                other,
                &brief[..brief.len().min(400)]
            );
        }
    }
    false
}

/// Print an approval the way the demo answers it: deny, never a choice the
/// server did not offer.
fn answer_approval(ctx: &Ctx, command: &str, choices: &[String]) {
    println!(
        "{} approval: {:?} choices={:?} — answering deny",
        ctx.ts(),
        command,
        choices
    );
}

/// The inline (older owner) server-request form, plus the -32601 rule for
/// anything this client cannot render.
fn on_server_request(ctx: &Ctx, id: u64, method: &str, params: serde_json::Value) {
    match method {
        "approval" => {
            answer_approval(
                ctx,
                params.get("command").or_else(|| params.get("description"))
                    .and_then(|v| v.as_str()).unwrap_or(""),
                &params.get("choices")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect::<Vec<_>>())
                    .unwrap_or_default(),
            );
            // Never send a choice the server did not offer; deny is in the
            // default set.
            ctx.gw.respond(id, serde_json::json!({"choice": "deny"}));
        }
        "clarify" => {
            println!(
                "{} clarify (server request): {:?} — cancelling (no user on a headless run)",
                ctx.ts(),
                params
                    .get("questions")
                    .and_then(|q| q.get(0))
                    .and_then(|q| q.get("question"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
            );
            // A response without answers is cancel-all; a skipped answer.
            ctx.gw
                .respond(id, serde_json::json!({"answers": {}, "outcome": "cancelled"}));
        }
        other => {
            println!("{} {} requested (unsupported) — -32601", ctx.ts(), other);
            ctx.gw.respond_err(
                id,
                ERROR_METHOD_NOT_FOUND,
                &format!("no handler for {} on this client", other),
            );
        }
    }
}

/// zeroagent's on_session_timeout: every session request that never answered
/// has a way out, and "create" ends in a reconnect, not a hang.
fn on_timeout(ctx: &Ctx, kind: &str) {
    match kind {
        "create" => {
            println!("{} session create timed out — reconnecting", ctx.ts());
            // zeroagent closes the ws on this path first: a socket that
            // stays open but stops replying must not keep its reader alive
            // across the reconnect (a second event source, a stale session).
            ctx.gw.close();
            ctx.gw.forget();
            ctx.ensure_reconnect();
        }
        "resume" => {
            println!("{} resume timed out — new session", ctx.ts());
            ctx.gw.forget();
            create_session(ctx);
        }
        "check" => {
            println!("{} resume check timed out — new session", ctx.ts());
            create_session(ctx);
        }
        "history" => {
            println!("{} transcript timed out", ctx.ts());
        }
        "list" => {
            println!("{} session list timed out", ctx.ts());
        }
        other => {
            println!("{} {} timed out", ctx.ts(), other);
        }
    }
}
