//! The ported session-flow suite — `tools/test-session-flow.py` driven
//! against the Rust model, with the same scenario names so a reader can map
//! old to new.
//!
//! The Python harness drives `zeroagent`'s real `Gateway` + `App` with a
//! fake WebSocket and a fake screen; this drives the real [`App`] with a
//! fake [`Link`] (the transport's send half — the real one is exercised by
//! the transport's own stand-in tests and on the device). Delivery, the
//! watchdog and the late-reply drop are replayed the way the real
//! transport's reader behaves: a reply pops the request it answers, a
//! watchdog fire pops the request itself, and a reply for a popped request
//! reaches nothing.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{App, Link, Reply, Session, State, PICKER_DEBOUNCE, PICKER_LIMIT};
use crate::blocks::Kind;
use crate::session::{clear_last_session, read_last_session, remember_session, session_row_sid,
                     write_last_session};

/// The fake send half: records every request, keeps the inflight/armed
/// bookkeeping the watchdog scenarios need.
pub struct FakeLink {
    pub sent: Vec<(u64, String, Value)>,
    next_id: u64,
    inflight: HashMap<u64, (String, Option<String>)>,
    armed: HashMap<u64, (String, Instant)>,
    pub session: Session,
    pub responded: Vec<(u64, Value)>,
    pub respond_errs: Vec<(u64, i64, String)>,
    pub set_sessions: Vec<(Option<String>, Option<String>, bool)>,
    pub closes: usize,
    pub reconnects: usize,
    pub quits: usize,
    /// The watchdog bound; 50 ms in the timeout scenario, 10 s in life.
    pub timeout: Duration,
}

impl FakeLink {
    pub fn new() -> FakeLink {
        FakeLink {
            sent: Vec::new(),
            next_id: 10,
            inflight: HashMap::new(),
            armed: HashMap::new(),
            session: Session::default(),
            responded: Vec::new(),
            respond_errs: Vec::new(),
            set_sessions: Vec::new(),
            closes: 0,
            reconnects: 0,
            quits: 0,
            timeout: Duration::from_secs(10),
        }
    }

    /// Deliver a reply the way the reader does: pop the request it answers
    /// (and cancel its watchdog); a reply for a popped request is dropped.
    pub fn deliver(&mut self, app: &mut App, rid: u64, reply: Reply) -> bool {
        let Some((method, kind)) = self.inflight.remove(&rid) else {
            return false;
        };
        self.armed.remove(&rid);
        app.on_response(&method, kind.as_deref(), &reply, self);
        true
    }

    /// Fire the watchdogs that expired by `now`, the way the reader's
    /// periodic scan does: pop the request itself, so a late reply is
    /// attributed to nothing.
    pub fn fire_expired(&mut self, now: Instant) -> Vec<(u64, String)> {
        let mut fired = Vec::new();
        let ids: Vec<u64> = self
            .armed
            .iter()
            .filter(|(_, (_, at))| *at <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some((kind, _)) = self.armed.remove(&id) {
                if self.inflight.remove(&id).is_some() {
                    fired.push((id, kind));
                }
            }
        }
        fired
    }

    pub fn methods(&self) -> Vec<&str> {
        self.sent.iter().map(|(_, m, _)| m.as_str()).collect()
    }

    pub fn params_last_of(&self, method: &str) -> Option<Value> {
        self.sent
            .iter()
            .rev()
            .find(|(_, m, _)| m == method)
            .map(|(_, _, p)| p.clone())
    }

    /// An armed request of `method` is outstanding.
    pub fn armed_method(&self, method: &str) -> bool {
        self.armed
            .keys()
            .any(|id| self.inflight.get(id).map(|(m, _)| m.as_str()) == Some(method))
    }

    pub fn last_method(&self) -> Option<&str> {
        self.sent.last().map(|(_, m, _)| m.as_str())
    }
}

impl Link for FakeLink {
    fn call(&mut self, method: &str, params: Value) -> Option<u64> {
        self.next_id += 1;
        let rid = self.next_id;
        self.inflight.insert(rid, (method.to_owned(), None));
        self.sent.push((rid, method.to_owned(), params));
        Some(rid)
    }

    fn call_armed(&mut self, method: &str, params: Value, kind: &str) -> Option<u64> {
        let rid = self.call(method, params)?;
        self.inflight.insert(rid, (method.to_owned(), Some(kind.to_owned())));
        self.armed.insert(rid, (kind.to_owned(), Instant::now() + self.timeout));
        Some(rid)
    }

    fn respond(&mut self, req_id: u64, result: Value) -> bool {
        self.responded.push((req_id, result));
        true
    }

    fn respond_err(&mut self, req_id: u64, code: i64, message: &str) -> bool {
        self.respond_errs.push((req_id, code, message.to_owned()));
        true
    }

    fn set_session(&mut self, sid: Option<String>, stored_sid: Option<String>, ready: bool) {
        self.session = Session { sid, stored_sid, ready, ..Default::default() };
        self.set_sessions.push((
            self.session.sid.clone(),
            self.session.stored_sid.clone(),
            self.session.ready,
        ));
    }

    fn forget(&mut self) {
        self.session = Session::default();
    }

    fn close(&mut self) {
        self.closes += 1;
    }

    fn reconnect(&mut self) {
        self.reconnects += 1;
    }

    fn quit(&mut self) {
        self.quits += 1;
    }
}


/// The checks, in the Python harness's order. Returns `(checks, failed)`.
pub fn run(out: &mut dyn std::io::Write) -> (usize, usize) {
    let mut checks: Vec<(String, bool, String)> = Vec::new();
    let mut ok = |name: &str, cond: bool, detail: String| {
        checks.push((name.to_owned(), cond, detail));
    };

    // The sandbox-safe temp base: bazel's TEST_TMPDIR when the suite runs
    // as a test, the system temp dir when the `session_flow` binary runs.
    let home = std::env::var_os("TEST_TMPDIR")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("tinyhermes-flow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let last = home.join(".config").join("tinyhermes").join("last_session");

    let mut link = FakeLink::new();
    let mut app = App::new(last.clone());

    // -- remember_session persists only a store key -----------------------
    clear_last_session(&last);
    remember_session(&last, &json!({"session_id": "runtime-12345678"}));
    ok(
        "remember_session: runtime id never persisted",
        !last.exists(),
        String::new(),
    );
    remember_session(
        &last,
        &json!({"stored_session_id": "store-abc12345", "session_id": "runtime-12345678"}),
    );
    ok(
        "remember_session: stored_session_id written",
        read_last_session(&last).as_deref() == Some("store-abc12345"),
        read_last_session(&last).unwrap_or_default(),
    );
    remember_session(&last, &json!({"session_key": "store-key-99"}));
    ok(
        "remember_session: session_key written",
        read_last_session(&last).as_deref() == Some("store-key-99"),
        read_last_session(&last).unwrap_or_default(),
    );
    remember_session(&last, &json!({}));
    ok(
        "remember_session: empty reply keeps the old value",
        read_last_session(&last).as_deref() == Some("store-key-99"),
        read_last_session(&last).unwrap_or_default(),
    );

    // -- load_transcript maps content/tool_name, skips empty assistants ---
    let rows = json!([
        {"role": "user", "content": "why is sym empty?"},
        {"role": "assistant", "content": ""},
        {"role": "tool", "tool_name": "grep", "content": "no matches"},
        {"role": "assistant", "content": "the keymap parser missed it"},
        {"role": "user", "content": ["part-a", "part-b"]},
    ]);
    app.load_transcript(&rows);
    let kinds: Vec<&str> = app.blocks.iter().map(|b| kind_name(&b.kind)).collect();
    ok(
        "load_transcript: content/tool_name mapping, empty assistant skipped",
        kinds == ["user", "tool", "agent", "user"],
        format!("{kinds:?}"),
    );
    ok(
        "load_transcript: tool row keeps its name",
        app.blocks[1].name == "grep",
        app.blocks[1].name.clone(),
    );
    ok(
        "load_transcript: list content coerced",
        blocks_text(&app).last().map(|s| s.contains("part-a")).unwrap_or(false),
        format!("{:?}", blocks_text(&app).last()),
    );
    let long_rows: Vec<Value> = (0..60)
        .map(|i| json!({"role": "user", "content": format!("u{i}")}))
        .collect();
    app.load_transcript(&Value::Array(long_rows));
    ok(
        "load_transcript: capped to the tail budget",
        app.blocks.len() == super::RESUME_TAIL,
        format!("{}", app.blocks.len()),
    );
    let text = blocks_text(&app);
    ok(
        "load_transcript: keeps the newest rows, in order",
        text.first().map(|s| s.as_str()) == Some("u20") && text.last().map(|s| s.as_str()) == Some("u59"),
        format!("{text:?}"),
    );

    // -- live resume with zero messages fetches session.history -----------
    let rid = link.call_armed("session.resume", json!({"session_id": "seed"}), "resume").unwrap();
    link.deliver(
        &mut app,
        rid,
        Reply::Result(json!({"session_id": "runtime-1",
                             "stored_session_id": "store-live",
                             "messages": []})),
    );
    ok(
        "empty resume: session.history fetched",
        link.methods().iter().any(|m| *m == "session.history"),
        format!("{:?}", link.methods()),
    );
    ok(
        "empty resume: parks in starting while it loads",
        app.state == State::Starting,
        app.state.as_str().to_owned(),
    );
    ok(
        "empty resume: timer armed",
        link.armed_method("session.history"),
        String::new(),
    );
    let hid = *link.armed.keys().max().unwrap();
    link.deliver(
        &mut app,
        hid,
        Reply::Result(json!({"messages": [
            {"role": "user", "content": "hello"},
            {"role": "assistant", "content": "hi there"},
        ]})),
    );
    let text = blocks_text(&app);
    ok(
        "history reply replaces the transcript",
        text == ["hello", "hi there"],
        format!("{text:?}"),
    );
    ok(
        "history reply returns the panel to idle",
        app.state == State::Idle,
        app.state.as_str().to_owned(),
    );
    ok(
        "history timer cancelled on reply",
        !link.armed.contains_key(&hid),
        String::new(),
    );

    // -- resume error clears the transcript and falls back to create ------
    app.picker = Some(vec![json!({"id": "store-2"})]);
    app.note("stale row");
    let rid = link.call_armed("session.resume", json!({"session_id": "seed2"}), "resume").unwrap();
    link.deliver(
        &mut app,
        rid,
        Reply::Error { code: -1, message: "session not_found".to_owned() },
    );
    ok(
        "resume error: transcript cleared immediately",
        non_sys_blocks(&app).is_empty(),
        format!("{:?}", non_sys_blocks(&app)),
    );
    ok("resume error: picker dropped", app.picker.is_none(), String::new());
    ok(
        "resume error: not_found clears last_session",
        !last.exists(),
        String::new(),
    );
    ok(
        "resume error: session.create fallback issued",
        link.last_method() == Some("session.create"),
        format!("{:?}", link.last_method()),
    );
    ok(
        "resume error: armed create timer",
        link.armed_method("session.create"),
        String::new(),
    );

    // -- the startup membership check -------------------------------------
    clear_last_session(&last);
    write_last_session(&last, "store-gone");
    app.resume_checked("store-gone", &json!({"sessions": [{"id": "store-x"}]}), &mut link);
    ok(
        "check: unknown stored id clears the file (short list)",
        !last.exists(),
        String::new(),
    );
    ok(
        "check: unknown stored id creates, does not resume",
        link.last_method() == Some("session.create"),
        format!("{:?}", link.last_method()),
    );
    write_last_session(&last, "store-ok");
    app.resume_checked(
        "store-ok",
        &json!({"sessions": [{"id": "store-ok", "title": "sym notes",
                              "message_count": 3}]}),
        &mut link,
    );
    ok(
        "check: known row resumes by the full store key",
        link.params_last_of("session.resume") == Some(json!({"session_id": "store-ok"})),
        format!("{:?}", link.params_last_of("session.resume")),
    );
    ok(
        "check: validated store key kept for the picker filter",
        app.session.stored_sid.as_deref() == Some("store-ok"),
        format!("{:?}", app.session.stored_sid),
    );
    ok(
        "check: picker title carried into the marker",
        app.session_title == "sym notes",
        app.session_title.clone(),
    );

    // a capped list makes the absence inconclusive: attempt, don't clear
    write_last_session(&last, "store-cap");
    let capped: Vec<Value> = (0..PICKER_LIMIT)
        .map(|i| json!({"id": format!("x{i}")}))
        .collect();
    app.resume_checked("store-cap", &json!({"sessions": capped}), &mut link);
    ok(
        "check: capped list falls back to a resume attempt",
        link.params_last_of("session.resume") == Some(json!({"session_id": "store-cap"}))
            && last.exists(),
        format!("{:?}", link.params_last_of("session.resume")),
    );

    // -- watchdog: an unanswered create fires the shared timeout ----------
    link.timeout = Duration::from_millis(50);
    let rid = link.call_armed("session.create", json!({"source": "cli"}), "create").unwrap();
    std::thread::sleep(Duration::from_millis(150));
    let fired = link.fire_expired(Instant::now());
    ok(
        "timeout: fired and popped the request",
        fired.iter().any(|(id, k)| *id == rid && k == "create")
            && !link.inflight.contains_key(&rid),
        format!("{fired:?}"),
    );
    // A late reply for a fired timer must arm nothing.
    link.deliver(
        &mut app,
        rid,
        Reply::Result(json!({"session_id": "runtime-late",
                             "stored_session_id": "store-late"})),
    );
    ok(
        "timeout: late reply dropped, no session armed",
        app.session.sid.is_none(),
        format!("{:?}", app.session.sid),
    );
    app.on_timeout("create", &mut link);
    ok(
        "timeout: create timeout reconnects instead of parking",
        app.state == State::Dead && link.reconnects >= 1,
        format!("{} reconnects={}", app.state.as_str(), link.reconnects),
    );

    // -- picker: filtering, Esc-cancel of an outstanding list -------------
    app.session = Session {
        sid: Some("runtime-cur".to_owned()),
        stored_sid: Some("store-cur".to_owned()),
        ready: true,
        ..Default::default()
    };
    app.show_picker(&json!({"sessions": [
        {"id": "store-cur", "title": "current"},
        {"session_id": "runtime-cur", "title": "runtime twin"},
        {"title": "no id at all"},
        {"id": "store-a", "title": "alpha"},
        {"id": "store-b", "title": "beta"},
    ]}));
    let sids: Vec<Option<&str>> = app
        .picker
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(session_row_sid)
        .collect();
    ok(
        "picker: current session and id-less rows filtered out",
        sids == [Some("store-a"), Some("store-b")],
        format!("{sids:?}"),
    );
    ok(
        "picker: state is pick",
        app.state == State::Pick,
        app.state.as_str().to_owned(),
    );
    app.input = "hello there".to_owned();
    app.submit(&mut link);
    ok(
        "picker open: typed text refused, not submitted",
        !link.methods().iter().any(|m| *m == "prompt.submit") && app.input.is_empty(),
        format!("{:?}", link.methods()),
    );
    app.key("KEY_2", Some('2'), &mut link);
    ok(
        "picker: digit 2 selects the second row",
        app.pick == 1,
        format!("{}", app.pick),
    );
    app.key("KEY_ENTER", None, &mut link);
    ok(
        "picker: Enter resumes by the store key",
        link.params_last_of("session.resume") == Some(json!({"session_id": "store-b"})),
        format!("{:?}", link.params_last_of("session.resume")),
    );
    ok(
        "picker resume: gw.forget before the swap",
        !app.session.ready && app.session.sid.is_none(),
        format!("{:?}", app.session),
    );
    ok(
        "picker resume: transcript cleared before the round-trip",
        app.blocks.is_empty(),
        format!("{}", app.blocks.len()),
    );
    ok(
        "picker resume: timer armed",
        link.armed_method("session.resume"),
        String::new(),
    );

    app.picker = None;
    app.state = State::Idle;
    app.await_list = false;
    app.session = Session {
        sid: Some("runtime-cur".to_owned()),
        stored_sid: Some("store-cur".to_owned()),
        ready: true,
        ..Default::default()
    };
    app.cmd_resume(&mut link);
    ok(
        "cmd_resume: list request sent at the raised limit",
        link.params_last_of("session.list")
            == Some(json!({"scope": "stored", "limit": PICKER_LIMIT, "picker": true})),
        format!("{:?}", link.params_last_of("session.list")),
    );
    ok("cmd_resume: wait is cancellable", app.await_list, String::new());
    app.key("KEY_ESC", None, &mut link);
    ok(
        "cmd_resume: Esc cancels the wait",
        !app.await_list && app.state == State::Idle,
        format!("await={} state={}", app.await_list, app.state.as_str()),
    );
    let list_rid = *link
        .sent
        .iter()
        .rev()
        .find(|(_, m, _)| m == "session.list")
        .map(|(id, _, _)| id)
        .unwrap();
    link.deliver(
        &mut app,
        list_rid,
        Reply::Result(json!({"sessions": [{"id": "late", "title": "late reply"}]})),
    );
    ok(
        "cmd_resume: late reply after Esc shows no picker",
        app.picker.is_none() && app.state == State::Idle,
        format!("{:?} {}", app.picker, app.state.as_str()),
    );

    // -- picker: type-to-filter (issue #38) --------------------------------
    app.picker = Some(Vec::new());
    app.state = State::Pick;
    app.await_list = false;
    app.picker_filter = "sym".to_owned();
    app.picker_filter_at = Instant::now() - PICKER_DEBOUNCE - Duration::from_millis(10);
    app.poll_picker_filter(&mut link);
    ok(
        "picker: a paused filter re-issues the list with query",
        link.params_last_of("session.list")
            == Some(json!({"scope": "stored", "limit": PICKER_LIMIT,
                           "picker": true, "query": "sym"})),
        format!("{:?}", link.params_last_of("session.list")),
    );
    ok(
        "picker: the filter request blocks a second one",
        app.await_list && link.armed_method("session.list"),
        format!("await={}", app.await_list),
    );
    let filter_rid = link.sent.last().unwrap().0;
    link.deliver(
        &mut app,
        filter_rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-sym", "title": "sym notes", "message_count": 3,
             "last_active_at": 1.0}]})),
    );
    ok(
        "picker: filtered reply replaces the rows",
        !app.await_list
            && app.picker.as_deref().map(<[Value]>::len) == Some(1)
            && app.state == State::Pick,
        format!("{:?}", app.picker),
    );
    app.close_picker();
    app.state = State::Idle;

    // -- slash edges -------------------------------------------------------
    app.session = Session {
        sid: Some("runtime-cur".to_owned()),
        stored_sid: Some("store-cur".to_owned()),
        ready: true,
        ..Default::default()
    };
    let n_sent = link.sent.len();
    app.input = "/new extra".to_owned();
    app.submit(&mut link);
    ok(
        "slash: /new with arguments prints usage and does nothing",
        blocks_text(&app).last().map(|s| s.contains("usage: /new")).unwrap_or(false)
            && !link.methods()[n_sent..].iter().any(|m| *m == "session.create"),
        format!("{:?}", &link.methods()[n_sent..]),
    );
    app.input = "//leading slash".to_owned();
    app.submit(&mut link);
    ok(
        "slash: //text sends the literal text",
        link.params_last_of("prompt.submit")
            .as_ref()
            .and_then(|p| p.get("text"))
            .and_then(Value::as_str)
            == Some("/leading slash"),
        format!("{:?}", link.params_last_of("prompt.submit")),
    );
    let lists = link
        .methods()
        .iter()
        .filter(|m| **m == "session.list")
        .count();
    app.input = "/resume extra".to_owned();
    app.submit(&mut link);
    ok(
        "slash: /resume with arguments prints usage and does nothing",
        blocks_text(&app).last().map(|s| s.contains("usage: /resume")).unwrap_or(false)
            && link
                .methods()
                .iter()
                .filter(|m| **m == "session.list")
                .count()
                == lists,
        format!("{:?}", link.methods()),
    );
    app.input = "/new".to_owned();
    app.submit(&mut link);
    let text = non_sys_blocks(&app);
    ok(
        "slash: plain /new resets and creates",
        text.is_empty()
            && link.last_method() == Some("session.create")
            && app.session_marker.is_empty(),
        format!("{text:?} last={:?} marker={:?}", link.last_method(), app.session_marker),
    );
    ok(
        "slash: /new armed its create timer",
        link.armed_method("session.create"),
        String::new(),
    );

    // -- reconnect after /new: the check validates the file's current key --
    // A drop after /new must reattach the NEW session, not the startup one:
    // the check reply is validated against whatever key the file holds now.
    let create_rid = *link
        .sent
        .iter()
        .rev()
        .find(|(_, m, _)| m == "session.create")
        .map(|(id, _, _)| id)
        .unwrap();
    link.deliver(
        &mut app,
        create_rid,
        Reply::Result(json!({"session_id": "runtime-new",
                             "stored_session_id": "store-new-99"})),
    );
    ok(
        "reconnect after /new: the new store key is persisted",
        read_last_session(&last).as_deref() == Some("store-new-99"),
        format!("{:?}", read_last_session(&last)),
    );
    // the reconnect issues a fresh resume-check; its reply must target the
    // key in the file, not the one recorded at startup
    let check_rid = link
        .call_armed(
            "session.list",
            json!({"scope": "stored", "limit": PICKER_LIMIT, "picker": true}),
            "check",
        )
        .unwrap();
    link.deliver(
        &mut app,
        check_rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-abc12345", "title": "the startup one"},
            {"id": "store-new-99", "title": "the live one"}]})),
    );
    ok(
        "reconnect after /new: check resumes the file's current key",
        link.params_last_of("session.resume") == Some(json!({"session_id": "store-new-99"})),
        format!("{:?}", link.params_last_of("session.resume")),
    );
    ok(
        "reconnect after /new: the store key followed the new session",
        app.session.stored_sid.as_deref() == Some("store-new-99")
            && app.session_title == "the live one",
        format!("{:?} {:?}", app.session.stored_sid, app.session_title),
    );

    // -- last_session round-trip through the real path ---------------------
    write_last_session(&last, "store-round-1234");
    let mode = std::os::unix::fs::PermissionsExt::mode(
        &std::fs::metadata(&last).unwrap().permissions(),
    ) & 0o777;
    ok(
        "last_session: written 0600, one line, reads back",
        read_last_session(&last).as_deref() == Some("store-round-1234") && mode == 0o600,
        format!("read={:?} mode={mode:o}", read_last_session(&last)),
    );
    std::fs::write(&last, "store-round-1234\nstore two").unwrap();
    ok(
        "last_session: whitespace-laden file refused",
        read_last_session(&last).is_none(),
        format!("{:?}", read_last_session(&last)),
    );
    clear_last_session(&last);
    ok(
        "last_session: clear removes the file",
        !last.exists(),
        String::new(),
    );

    // -- report ------------------------------------------------------------
    let _ = writeln!(out);
    let bad = checks.iter().filter(|(_, pass, _)| !pass).count();
    for (name, pass, detail) in &checks {
        let _ = if *pass {
            writeln!(out, "ok  {name}")
        } else {
            writeln!(out, "FAIL {name} — {detail}")
        };
    }
    let _ = writeln!(out, "harness: {} checks, {} failed", checks.len(), bad);
    let _ = std::fs::remove_dir_all(&home);
    (checks.len(), bad)
}

/// `blocks_text()`: joined text of every non-sys block (the Python harness
/// also drops sys/err for the row assertions, keeping both for the notes).
fn blocks_text(app: &App) -> Vec<String> {
    app.blocks
        .iter()
        .filter(|b| b.kind != Kind::Sys)
        .map(|b| b.text())
        .collect()
}

/// The transcript rows, sys/err notes excluded (they are transient).
fn non_sys_blocks(app: &App) -> Vec<String> {
    app.blocks
        .iter()
        .filter(|b| !matches!(b.kind, Kind::Sys | Kind::Err))
        .map(|b| b.text())
        .collect()
}

fn kind_name(k: &Kind) -> &'static str {
    match k {
        Kind::User => "user",
        Kind::Agent => "agent",
        Kind::Thought => "thought",
        Kind::Tool => "tool",
        Kind::Req => "req",
        Kind::Sys => "sys",
        Kind::Err => "err",
    }
}
