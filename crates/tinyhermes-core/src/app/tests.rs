//! App-level unit tests beyond the ported flow suite (which lives in
//! [`super::flow`]): the event reducer's shapes the live gateway emits, the
//! prompt bar's two transports, and the control protocol's edges.

use super::flow::FakeLink;
use super::*;
use crate::blocks::ToolStatus;
use serde_json::{json, Value};


/// The sandbox-safe temp base: bazel's `TEST_TMPDIR` (isolated per test
/// action) when present, the system temp dir otherwise.
fn base() -> PathBuf {
    // /tmp: the sandbox allows writes there (the control-socket tests bind
    // in it), and bazel's TEST_TMPDIR turned out to be intermittently
    // unwritable under the linux-sandbox.
    std::env::temp_dir()
}

fn app() -> (App, FakeLink) {
    let tag = std::thread::current().name().unwrap_or("t").replace("::", "-");
    let tag = format!("{tag}-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0));
    let dir = base()
        .join(format!("tinyhermes-app-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    (App::new(dir.join("last_session")), FakeLink::new())
}

fn ready(app: &mut App) {
    app.session = Session {
        sid: Some("runtime-live".to_owned()),
        stored_sid: Some("store-live".to_owned()),
        ready: true,
        ..Default::default()
    };
}

#[test]
fn null_message_delta_does_not_strand_a_generating_row() {
    let (mut a, mut l) = app();
    a.on_gateway_event("message.start", &json!({"turn_id": "t1"}), &mut l);
    a.on_gateway_event("tool.generating", &json!({"name": "clarify"}), &mut l);
    assert_eq!(a.blocks.len(), 1);
    assert_eq!(a.blocks[0].kind, Kind::Tool);
    assert_eq!(a.blocks[0].status, Some(ToolStatus::Generating));
    // The live gateway sends a null text delta between generating and start;
    // zeroagent drops it, so the placeholder must still be the last row.
    a.on_gateway_event("message.delta", &json!({"text": null}), &mut l);
    assert_eq!(a.blocks.len(), 1, "null delta is a segment boundary");
    a.on_gateway_event(
        "tool.start",
        &json!({"tool_id": "c1", "name": "clarify", "context": "Which directory?"}),
        &mut l,
    );
    assert_eq!(a.blocks.len(), 1, "the placeholder becomes the real row");
    assert_eq!(a.blocks[0].kind, Kind::Tool);
    assert_eq!(a.blocks[0].status, Some(ToolStatus::Running));
    assert_eq!(a.blocks[0].context, "Which directory?");
}

#[test]
fn message_stream_builds_blocks() {
    let (mut a, mut l) = app();
    a.on_gateway_event(
        "message.start",
        &json!({"turn_id": "t1", "display_text": "working"}),
        &mut l,
    );
    assert_eq!(a.state, State::Working);
    assert_eq!(a.blocks.len(), 1); // the sys note
    a.on_gateway_event(
        "thinking.delta",
        &json!({"text": "thinking"}),
        &mut l,
    );
    a.on_gateway_event("message.delta", &json!({"text": "hel", "segment": "s", "offset": 0}), &mut l);
    a.on_gateway_event("message.delta", &json!({"text": "lo", "segment": "s", "offset": 3}), &mut l);
    // a re-sent chunk is dropped by the offset dedup
    a.on_gateway_event("message.delta", &json!({"text": "lo", "segment": "s", "offset": 0}), &mut l);
    a.on_gateway_event("session.usage", &json!({"usage": {"model": "m", "context_used": 14_000}}), &mut l);
    a.on_gateway_event(
        "message.complete",
        &json!({"status": "ok", "text": "hello"}),
        &mut l,
    );
    let texts: Vec<(String, String)> = a
        .blocks
        .iter()
        .map(|b| (format!("{:?}", b.kind), b.text()))
        .collect();
    assert_eq!(
        texts,
        vec![
            ("Sys".to_owned(), "working".to_owned()),
            ("Thought".to_owned(), "thinking".to_owned()),
            ("Agent".to_owned(), "hello".to_owned()),
        ],
        "{texts:?}"
    );
    assert_eq!(a.model, "m");
    assert_eq!(a.ctx, 14_000);
    assert_eq!(a.state, State::Idle);
    assert!(a.turn_id.is_none(), "the turn closes on complete");
}

#[test]
fn tool_rows_update_in_place_and_colour_failures() {
    let (mut a, mut l) = app();
    a.on_gateway_event("tool.generating", &json!({"name": "terminal"}), &mut l);
    assert_eq!(a.blocks.len(), 1);
    assert_eq!(a.blocks[0].status, Some(ToolStatus::Generating));
    a.on_gateway_event(
        "tool.start",
        &json!({"tool_id": "c1", "name": "terminal", "context": "uname -m"}),
        &mut l,
    );
    // the generating placeholder became the real row
    assert_eq!(a.blocks.len(), 1);
    assert_eq!(a.blocks[0].status, Some(ToolStatus::Running));
    assert_eq!(a.blocks[0].context, "uname -m");
    // a re-sent start for the same call updates, not duplicates
    a.on_gateway_event(
        "tool.start",
        &json!({"tool_id": "c1", "name": "terminal", "context": "uname -m"}),
        &mut l,
    );
    assert_eq!(a.blocks.len(), 1);
    a.on_gateway_event(
        "tool.complete",
        &json!({"tool_id": "c1", "name": "terminal",
                "result": "{\"output\": \"aarch64\", \"exit_code\": 0}"}),
        &mut l,
    );
    assert_eq!(a.blocks[0].status, Some(ToolStatus::Done));
    assert_eq!(a.blocks[0].result, "aarch64");
    // a failed result turns the row red at render time
    a.on_gateway_event(
        "tool.complete",
        &json!({"tool_id": "c1", "name": "terminal",
                "result": "{\"output\": \"\", \"exit_code\": 2}"}),
        &mut l,
    );
    assert_eq!(a.blocks[0].status, Some(ToolStatus::Failed));
    assert_eq!(a.blocks[0].result, "exit 2");
    // a result with no matching start still gets a row
    a.on_gateway_event("tool.complete", &json!({"tool_id": "c9", "name": "grep", "result": "x"}), &mut l);
    assert_eq!(a.blocks.len(), 2);
    assert_eq!(a.blocks[1].context, "(result with no start)");
}

#[test]
fn failure_ends_the_turn_and_reclaimed_recreates() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.on_gateway_event("message.complete", &json!({"status": "error", "error": "boom"}), &mut l);
    assert_eq!(a.state, State::Dead);
    let (mut a, mut l) = app();
    ready(&mut a);
    a.on_gateway_event("session.reclaimed", &json!({}), &mut l);
    assert!(!a.session.ready, "the reclaimed session is forgotten");
    assert_eq!(
        l.sent.last().map(|(_, m, _)| m.as_str()),
        Some("session.create"),
        "re-creating, unarmed"
    );
}

#[test]
fn unsupported_server_request_is_answered_minus_32601() {
    let (mut a, mut l) = app();
    a.on_server_request(77, "theme.pick", &json!({"picker": "accent"}), &mut l);
    assert_eq!(l.respond_errs.len(), 1);
    assert_eq!(l.respond_errs[0], (77, -32601, "no handler for theme.pick on this client".to_owned()));
    assert!(
        a.blocks.iter().any(|b| b.text().contains("theme.pick requested (unsupported)")),
        "surfaced, never silently consumed"
    );
}

#[test]
fn approval_prompt_two_transports_and_answers() {
    // canonical: an event, answered with approval.respond
    let (mut a, mut l) = app();
    a.on_gateway_event(
        "approval.request",
        &json!({"prompt_id": "p1", "execution_generation": 3,
                "command": "rm -rf /tmp/x", "choices": ["once", "always", "deny"]}),
        &mut l,
    );
    assert_eq!(a.state, State::Ask);
    a.key("KEY_2", Some('2'), &mut l);
    assert_eq!(a.pick, 1);
    a.key("KEY_ENTER", None, &mut l);
    assert_eq!(
        l.sent.last().map(|(_, m, p)| (m.as_str(), p["choice"].as_str().unwrap().to_owned())),
        Some(("approval.respond", "always".to_owned())),
    );
    assert_eq!(a.state, State::Working);
    assert!(a.pending.is_none());
    let card = a.blocks.iter().find(|b| b.kind == Kind::Req).unwrap();
    assert_eq!(card.result, "always");

    // inline: a server request answered with the JSON-RPC id
    let (mut a, mut l) = app();
    a.on_server_request(9, "approval", &json!({"prompt_id": "p2", "command": "ls"}), &mut l);
    a.answer(Some("once"), &mut l);
    assert_eq!(l.responded.len(), 1);
    assert_eq!(l.responded[0], (9, json!({"choice": "once"})));
    assert!(!l.sent.iter().any(|(_, m, _)| m == "approval.respond"));
}

#[test]
fn clarify_prompt_with_question_cards() {
    let (mut a, mut l) = app();
    a.on_gateway_event(
        "clarify.request",
        &json!({"prompt_id": "c1", "execution_generation": 1,
                "questions": [{"qid": "q0", "question": "which colour?",
                               "choices": ["red", "blue"]}]}),
        &mut l,
    );
    assert_eq!(a.state, State::Ask);
    let card = a.blocks.iter().find(|b| b.kind == Kind::Req).unwrap();
    assert_eq!(card.context, "which colour?");
    assert_eq!(card.choices, ["red", "blue"]);
    assert_eq!(card.qid.as_deref(), Some("q0"));
    // zeroagent's clarify: a digit pick + Enter confirms with no text, so
    // the sent answer is "" and the card records the 1-based pick.
    a.key("KEY_2", Some('2'), &mut l);
    a.key("KEY_ENTER", None, &mut l);
    assert_eq!(l.sent.last().map(|(_, m, _)| m.as_str()), Some("clarify.respond"));
    let p = &l.sent.last().unwrap().2;
    assert_eq!(p["answer"], "");
    assert_eq!(p["prompt_id"], "c1");
    let card = a.blocks.iter().find(|b| b.kind == Kind::Req).unwrap();
    assert_eq!(card.result, "2");
    // a typed answer (the control socket's `answer`, or typed text + Enter)
    // goes out verbatim, with the skipped questions answered null
    let (mut a, mut l) = app();
    a.on_gateway_event(
        "clarify.request",
        &json!({"prompt_id": "c2",
                "questions": [{"qid": "q0", "question": "why?"},
                              {"qid": "q1", "question": "when?"}]}),
        &mut l,
    );
    a.answer(Some("because"), &mut l);
    assert_eq!(l.sent.last().map(|(_, m, _)| m.as_str()), Some("clarify.respond"));
    let p = &l.sent.last().unwrap().2;
    assert_eq!(p["answer"], "because");
}

#[test]
fn approval_free_text_is_coerced_to_deny() {
    // never send an answer the server did not offer: typed text that is not
    // one of the choices becomes deny (zeroagent's rule)
    let (mut a, mut l) = app();
    a.on_gateway_event("approval.request", &json!({"prompt_id": "p", "command": "ls"}), &mut l);
    a.answer(Some("plain text answer"), &mut l);
    let p = &l.sent.last().unwrap().2;
    assert_eq!(p["choice"], "deny");
}

#[test]
fn pending_prompt_guards_the_input_line() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.on_gateway_event("approval.request", &json!({"prompt_id": "p", "command": "ls"}), &mut l);
    a.input = "/resume".to_owned();
    a.submit(&mut l);
    assert!(
        a.blocks.iter().any(|b| b.text().contains("finish the pending prompt first")),
        "a slash command may not run while a prompt is open"
    );
    assert!(a.input.is_empty());
    assert!(!l.sent.iter().any(|(_, m, _)| m == "session.list"));
    a.input = "plain text answer".to_owned();
    a.submit(&mut l);
    // the text went out as the (denied) answer, not as a prompt
    assert!(l.responded.is_empty());
    assert_eq!(
        l.sent.last().map(|(_, m, p)| (m.as_str(), p["choice"].as_str().unwrap().to_owned())),
        Some(("approval.respond", "deny".to_owned())),
    );
}

#[test]
fn slash_commands_dispatch() {
    let (mut a, mut l) = app();
    a.slash("/help", &mut l);
    assert!(a.blocks.iter().any(|b| b.text().contains("commands: /new · /resume · /setup · /help · /quit")));
    a.slash("/nonsense", &mut l);
    assert!(a.blocks.iter().any(|b| b.text().contains("unknown command: /nonsense")));
    ready(&mut a);
    a.slash("/quit", &mut l);
    assert!(a.stop);
    assert_eq!(l.quits, 1);
}

#[test]
fn setup_is_refused_while_streaming_and_opens_when_idle() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.state = State::Working;
    a.slash("/setup", &mut l);
    assert!(!a.setup_requested);
    assert!(a.blocks.iter().any(|b| b.text().contains("streaming — /setup refused")));
    a.state = State::Idle;
    a.slash("/setup", &mut l);
    assert!(a.setup_requested);
}

#[test]
fn the_dead_states_s_key_opens_setup_without_typing() {
    let (mut a, mut l) = app();
    a.state = State::Dead;
    a.key("", Some('s'), &mut l);
    assert!(a.setup_requested);
    assert_eq!(a.input, "");
    a.setup_requested = false;
    a.key("", Some('x'), &mut l);
    assert_eq!(a.input, "x", "other keys still edit the input");
}

#[test]
fn control_socket_commands_apply() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.ctl_cmd(&json!({"cmd": "text", "value": "he"}), &mut l);
    a.ctl_cmd(&json!({"cmd": "text", "value": "llo"}), &mut l);
    assert_eq!(a.input, "hello");
    a.ctl_cmd(&json!({"cmd": "key", "value": "KEY_BACKSPACE"}), &mut l);
    assert_eq!(a.input, "hell");
    a.ctl_cmd(&json!({"cmd": "submit"}), &mut l);
    assert_eq!(
        l.sent.last().map(|(_, m, p)| (m.as_str(), p["text"].as_str().unwrap().to_owned())),
        Some(("prompt.submit", "hell".to_owned())),
        "the control path submits like a keypress"
    );
    a.ctl_cmd(&json!({"cmd": "scroll", "value": 5}), &mut l);
    assert_eq!(a.scroll_rows(), 0, "clamped: nothing to scroll with an empty transcript");
    a.ctl_cmd(&json!({"cmd": "thought", "value": 1}), &mut l);
    assert!(a.verbose, "bool(1) is true, like Python");
    a.ctl_cmd(&json!({"cmd": "verbose", "value": 0}), &mut l);
    assert!(!a.verbose, "`verbose` is the same toggle as `thought`");
    a.ctl_cmd(&json!({"cmd": "quit"}), &mut l);
    assert!(a.stop);
}

#[test]
fn scroll_clamps_against_the_last_render() {
    let (mut a, mut l) = app();
    // the renderer reported 30 lines: 20 scrollable
    a.sync_lines(30);
    a.ctl_cmd(&json!({"cmd": "scroll", "value": 5}), &mut l);
    assert_eq!(a.scroll_rows(), 5);
    a.ctl_cmd(&json!({"cmd": "scroll", "value": 50}), &mut l);
    assert_eq!(a.scroll_rows(), 20);
    a.ctl_cmd(&json!({"cmd": "scroll", "value": -100}), &mut l);
    assert_eq!(a.scroll_rows(), 0);
    // an unclamped negative end would blank the transcript for good
    a.scroll_by(1);
    assert_eq!(a.scroll_rows(), 1);
    a.ctl_cmd(&json!({"cmd": "scroll", "value": -5}), &mut l);
    assert_eq!(a.scroll_rows(), 0);
}

#[test]
fn tab_toggles_verbose_and_survives_a_resume() {
    let (mut a, mut l) = app();
    assert!(!a.verbose, "quiet is the default");
    a.key("KEY_TAB", None, &mut l);
    assert!(a.verbose);
    a.key("KEY_TAB", None, &mut l);
    assert!(!a.verbose);
    a.key("KEY_TAB", None, &mut l);
    a.load_transcript(&json!([{"role": "user", "content": "hi"}]));
    assert!(a.verbose, "the details toggle survives a resume");
}

#[test]
fn page_keys_move_one_screen_and_home_end_jump() {
    let (mut a, mut l) = app();
    a.sync_lines(50); // 40 scrollable
    assert_eq!(a.scroll_rows(), 0);
    a.key("KEY_PAGEUP", None, &mut l);
    assert_eq!(a.scroll_rows(), 10);
    a.key("KEY_PAGEUP", None, &mut l);
    assert_eq!(a.scroll_rows(), 20);
    a.key("KEY_PAGEDOWN", None, &mut l);
    assert_eq!(a.scroll_rows(), 10);
    a.key("KEY_HOME", None, &mut l);
    assert_eq!(a.scroll_rows(), 40);
    a.key("KEY_END", None, &mut l);
    assert_eq!(a.scroll_rows(), 0);
    // Up/Down keep moving one row.
    a.key("KEY_UP", None, &mut l);
    assert_eq!(a.scroll_rows(), 1);
    a.key("KEY_DOWN", None, &mut l);
    assert_eq!(a.scroll_rows(), 0);
}

#[test]
fn the_viewport_holds_while_scrolled_up_and_follows_at_the_bottom() {
    let (mut a, mut _l) = app();
    a.sync_lines(30);
    assert_eq!(a.scroll_rows(), 0);
    a.scroll_by(5);
    assert_eq!(a.scroll_rows(), 5);
    // Rows arriving while the reader is in history do not move the viewport.
    a.sync_lines(31);
    assert_eq!(a.anchor, 15, "the viewport holds its absolute row");
    a.sync_lines(40);
    assert_eq!(a.anchor, 15);
    assert_eq!(a.scroll_rows(), 15);
    // Back at the bottom, new rows are followed.
    a.to_bottom();
    a.sync_lines(41);
    assert_eq!(a.scroll_rows(), 0);
    // A shrinking transcript clamps the anchor to the new bottom.
    a.scroll_by(10);
    a.sync_lines(12);
    assert_eq!(a.scroll_rows(), 0);
}

#[test]
fn a_grown_input_strip_keeps_the_newest_rows_and_the_reader_in_place() {
    // issue #32: the strip takes rows from the body. At the bottom the view
    // follows the newest row; a reader in history holds the absolute row.
    let (mut a, mut l) = app();
    a.sync_lines(30);
    assert_eq!(a.scroll_rows(), 0);
    a.set_body_rows(8);
    assert_eq!(a.body_rows, 8);
    assert_eq!(a.anchor, 22, "the bottom followed the two rows the strip took");
    a.sync_lines(31);
    assert_eq!(a.anchor, 23);
    assert_eq!(a.scroll_rows(), 0);

    // Shrinking the strip back follows the bottom again.
    a.set_body_rows(MAX_LINES);
    assert_eq!(a.anchor, 21);
    assert_eq!(a.scroll_rows(), 0);

    // A reader in history holds the absolute row across the strip change.
    a.sync_lines(50); // bottom 40
    a.scroll_by(10);
    assert_eq!(a.anchor, 30);
    a.set_body_rows(8); // bottom 42
    assert_eq!(a.anchor, 30, "scrolled-up viewport holds");
    assert_eq!(a.scroll_rows(), 12);
    // PageUp moves one current screen, not the full-panel ten.
    a.key("KEY_PAGEUP", None, &mut l);
    assert_eq!(a.scroll_rows(), 20);
}

#[test]
fn load_transcript_keeps_the_conversation_above_a_tool_run() {
    let (mut a, _l) = app();
    let mut rows = vec![json!({"role": "user", "content": "why is sym empty?"})];
    for _ in 0..60 {
        rows.push(json!({"role": "tool", "tool_name": "terminal"}));
    }
    rows.push(json!({"role": "assistant", "content": "fixed"}));
    a.load_transcript(&Value::Array(rows));
    assert_eq!(a.blocks.first().map(|b| b.kind.clone()), Some(crate::blocks::Kind::User));
    assert_eq!(
        a.blocks.first().map(|b| b.text()),
        Some("why is sym empty?".to_owned()),
        "the prompt survives a long tool run"
    );
    assert_eq!(a.blocks.last().map(|b| b.text()), Some("fixed".to_owned()));
    assert_eq!(a.blocks.iter().filter(|b| b.kind == crate::blocks::Kind::Tool).count(), 60);
    assert_eq!(crate::transcript::project(&a.blocks, false).len(), 3);
}

#[test]
fn marker_uses_the_title_then_the_id_tail() {
    let (a, _l) = app();
    assert_eq!(a.marker_for(Some("sym notes"), Some("store-abcdefgh")), "sym notes");
    assert_eq!(a.marker_for(None, Some("store-abcdefgh")), "abcdefgh");
    assert_eq!(a.marker_for(None, None), "");
}

// ── slash-command completion (issue #27) ────────────────────────────────────

#[test]
fn slash_menu_candidates_come_from_the_command_table() {
    // One source of truth: every candidate is a Command::ALL name, and the
    // dispatch table parses every one of them.
    for c in Command::ALL {
        assert_eq!(Command::parse(c.name()), Some(c), "{}", c.name());
    }
    let names: Vec<&str> = Command::ALL.iter().map(|c| c.name()).collect();
    assert_eq!(names, vec!["/new", "/resume", "/setup", "/help", "/quit"]);

    assert_eq!(menu_candidates("/"), names);
    assert_eq!(menu_candidates("/r"), vec!["/resume"]);
    assert_eq!(menu_candidates("/re"), vec!["/resume"]);
    assert_eq!(menu_candidates("/res"), vec!["/resume"]);
    // An exact command is not a menu: Enter must still submit it.
    assert!(menu_candidates("/resume").is_empty());
    assert!(menu_candidates("/quit").is_empty());
    assert_eq!(menu_candidates("/n"), vec!["/new"]);
    assert_eq!(menu_candidates("/h"), vec!["/help"]);
    assert_eq!(menu_candidates("/q"), vec!["/quit"]);
    // No match, an argument, and an empty line are all no-menu.
    assert!(menu_candidates("/x").is_empty());
    assert!(menu_candidates("/resume extra").is_empty());
    assert!(menu_candidates("").is_empty());
}

#[test]
fn slash_menu_opens_and_closes_with_the_input_line() {
    let (mut a, mut l) = app();
    a.key("", Some('/'), &mut l);
    assert_eq!(a.menu.as_ref().unwrap().candidates.len(), 5);
    assert_eq!(a.menu.as_ref().unwrap().selected, 0);
    a.key("", Some('r'), &mut l);
    assert_eq!(a.menu.as_ref().unwrap().candidates, vec!["/resume"]);
    a.key("KEY_BACKSPACE", None, &mut l);
    assert_eq!(a.menu.as_ref().unwrap().candidates.len(), 5);
    // A non-slash edit closes it.
    a.key("KEY_BACKSPACE", None, &mut l);
    assert_eq!(a.input, "");
    assert!(a.menu.is_none());
    // A line with arguments never shows it.
    a.input = "/resume extra".to_owned();
    a.refresh_menu();
    assert!(a.menu.is_none());
    // Submitting closes it.
    a.input = "/re".to_owned();
    a.refresh_menu();
    assert!(a.menu.is_some());
    a.submit(&mut l);
    assert!(a.menu.is_none());
    assert!(a.input.is_empty());
}

#[test]
fn slash_menu_tab_shift_tab_and_arrows_move_and_wrap() {
    let (mut a, mut l) = app();
    a.sync_lines(50);
    a.key("", Some('/'), &mut l);
    let sel = |a: &App| a.menu.as_ref().unwrap().selected;
    assert_eq!(sel(&a), 0);
    a.key("KEY_TAB", None, &mut l);
    assert_eq!(sel(&a), 1);
    a.key("KEY_TAB", None, &mut l);
    a.key("KEY_TAB", None, &mut l);
    a.key("KEY_TAB", None, &mut l);
    assert_eq!(sel(&a), 4);
    a.key("KEY_TAB", None, &mut l);
    assert_eq!(sel(&a), 0, "Tab wraps to the first");
    a.key("KEY_SHIFT_TAB", None, &mut l);
    assert_eq!(sel(&a), 4, "Shift-Tab wraps to the last");
    a.key("KEY_UP", None, &mut l);
    assert_eq!(sel(&a), 3);
    a.key("KEY_DOWN", None, &mut l);
    assert_eq!(sel(&a), 4);
    // The transcript did not scroll: Up/Down belonged to the menu.
    assert_eq!(a.scroll_rows(), 0);
    // Tab with no menu still toggles the details, and Shift-Tab follows it.
    a.key("KEY_ESC", None, &mut l);
    assert!(a.menu.is_none());
    let was = a.verbose;
    a.key("KEY_TAB", None, &mut l);
    assert_eq!(a.verbose, !was);
    a.key("KEY_SHIFT_TAB", None, &mut l);
    assert_eq!(a.verbose, was);
}

#[test]
fn slash_menu_enter_completes_without_submitting() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.key("", Some('/'), &mut l);
    a.key("", Some('r'), &mut l);
    a.key("", Some('e'), &mut l);
    assert_eq!(a.menu.as_ref().unwrap().candidates, vec!["/resume"]);
    let sent = l.sent.len();
    a.key("KEY_ENTER", None, &mut l);
    assert_eq!(a.input, "/resume");
    assert!(a.menu.is_none(), "accepting closes the menu");
    assert_eq!(l.sent.len(), sent, "the first Enter must not submit");
    // The second Enter is the submit: /resume runs (the picker list is armed).
    a.key("KEY_ENTER", None, &mut l);
    assert!(a.await_list);
    assert_eq!(a.state, State::Starting);
    assert_eq!(
        l.sent.last().map(|(_, m, _)| m.as_str()),
        Some("session.list"),
        "{:?}",
        l.sent
    );
}

#[test]
fn slash_menu_esc_dismisses_and_a_keystroke_reopens() {
    let (mut a, mut l) = app();
    a.key("", Some('/'), &mut l);
    a.key("", Some('r'), &mut l);
    a.key("", Some('e'), &mut l);
    assert!(a.menu.is_some());
    a.key("KEY_ESC", None, &mut l);
    assert!(a.menu.is_none());
    assert_eq!(a.input, "/re", "Esc leaves the text alone");
    a.key("", Some('s'), &mut l);
    assert_eq!(a.input, "/res");
    assert_eq!(a.menu.as_ref().unwrap().candidates, vec!["/resume"]);
}

#[test]
fn slash_menu_stays_closed_behind_a_prompt_or_picker() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.key("", Some('/'), &mut l);
    assert!(a.menu.is_some());
    a.on_gateway_event(
        "approval.request",
        &json!({"prompt_id": "p", "command": "ls"}),
        &mut l,
    );
    assert!(a.pending.is_some());
    assert!(a.menu.is_none(), "the prompt owns the keys");
    // Tab still toggles details (the menu is closed, not eating Tab).
    let was = a.verbose;
    a.key("KEY_TAB", None, &mut l);
    assert_eq!(a.verbose, !was);
    a.pending = None;
    a.state = State::Idle;
    a.picker = Some(vec![json!({"session_id": "s"})]);
    a.refresh_menu();
    assert!(a.menu.is_none(), "the picker owns the keys");
    a.picker = None;
    a.refresh_menu();
    assert!(a.menu.is_some(), "the input is still a qualifying prefix");
}

#[test]
fn slash_menu_keeps_the_usage_error_for_arguments() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.slash("/resume extra", &mut l);
    assert!(a
        .blocks
        .iter()
        .any(|b| b.text().contains("usage: /resume (no arguments)")));
    assert!(a.menu.is_none());
    assert!(!l.sent.iter().any(|(_, m, _)| m == "session.list"));
}

#[test]
fn picker_filter_debounces_and_requeries() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.cmd_resume(&mut l);
    let rid = l.sent.last().unwrap().0;
    let plain = l.params_last_of("session.list").unwrap();
    assert_eq!(plain["limit"], json!(200), "the raised picker cap");
    assert!(
        plain.get("query").is_none(),
        "the plain listing carries no query"
    );
    assert!(a.await_list);
    l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-a", "title": "Fleet Notify", "message_count": 64, "last_active_at": 1000.0},
            {"id": "store-b", "title": "Off-LAN", "message_count": 2, "last_active_at": 900.0}
        ]})),
    );
    assert_eq!(a.state, State::Pick);
    assert_eq!(a.picker_rows().len(), 2);

    // One letter: no request until the debounce has elapsed.
    a.key("", Some('f'), &mut l);
    assert_eq!(a.picker_filter, "f");
    let before = l.sent.len();
    a.poll_picker_filter(&mut l);
    assert_eq!(l.sent.len(), before, "a fresh keystroke waits");
    // Backdate the edit past the debounce and poll: exactly one request,
    // carrying the filter as `query` on the same stored scope and cap.
    a.picker_filter_at = Instant::now() - PICKER_DEBOUNCE - Duration::from_millis(10);
    a.poll_picker_filter(&mut l);
    assert_eq!(l.sent.len(), before + 1);
    let q = l.params_last_of("session.list").unwrap();
    assert_eq!(q["query"], json!("f"));
    assert_eq!(q["scope"], json!("stored"));
    assert_eq!(q["limit"], json!(200));
    assert_eq!(q["picker"], json!(true));
    assert!(a.await_list);
    // A second poll while the request is in flight sends nothing.
    a.poll_picker_filter(&mut l);
    assert_eq!(l.sent.len(), before + 1);
    // The filtered reply replaces the rows and resets the page.
    let rid = l.sent.last().unwrap().0;
    l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-a", "title": "Fleet Notify", "message_count": 64, "last_active_at": 1000.0}
        ]})),
    );
    assert_eq!(a.picker_rows().len(), 1);
    assert_eq!(a.picker_page, 0);
    assert_eq!(a.state, State::Pick);

    // A reply for a query the filter has since left is stale: it must not
    // paint rows for the old text, nor close the picker on a filtered miss.
    a.key("", Some('x'), &mut l);
    a.picker_filter_at = Instant::now() - PICKER_DEBOUNCE - Duration::from_millis(10);
    a.poll_picker_filter(&mut l);
    let rid = l.sent.last().unwrap().0;
    a.key("KEY_BACKSPACE", None, &mut l);
    assert_eq!(a.picker_filter, "f");
    l.deliver(&mut a, rid, Reply::Result(json!({"sessions": []})));
    assert_eq!(
        a.picker_rows().len(),
        1,
        "the stale empty reply painted nothing"
    );
    assert_eq!(a.state, State::Pick);
    assert!(!a.await_list);
}

#[test]
fn picker_filter_returning_to_a_dropped_query_reissues() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.cmd_resume(&mut l);
    let rid = l.sent.last().unwrap().0;
    l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-a", "title": "Fleet", "message_count": 3, "last_active_at": 2000.0},
            {"id": "store-b", "title": "Other", "message_count": 4, "last_active_at": 1000.0}
        ]})),
    );
    assert_eq!(a.picker_rows().len(), 2);

    // Type `f` and let the debounced request go out. The display is still the
    // plain listing while it is in flight.
    a.key("", Some('f'), &mut l);
    a.picker_filter_at = Instant::now() - PICKER_DEBOUNCE - Duration::from_millis(10);
    a.poll_picker_filter(&mut l);
    let rid = l.sent.last().unwrap().0;
    assert_eq!(a.picker_query, "f");

    // Type `x` before the `f` reply arrives: that reply is stale and must be
    // dropped, leaving the plain listing on screen.
    a.key("", Some('x'), &mut l);
    l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-a", "title": "Fleet", "message_count": 3, "last_active_at": 2000.0}
        ]})),
    );
    assert_eq!(a.picker_rows().len(), 2, "the stale reply painted nothing");

    // Backspace to `f`: `picker_query` is already `f`, but the displayed rows
    // are still the plain listing, so the dropped query must be re-issued.
    a.key("KEY_BACKSPACE", None, &mut l);
    assert_eq!(a.picker_filter, "f");
    a.picker_filter_at = Instant::now() - PICKER_DEBOUNCE - Duration::from_millis(10);
    let before = l.sent.len();
    a.poll_picker_filter(&mut l);
    assert_eq!(l.sent.len(), before + 1, "the dropped query is re-issued");
    assert!(a.await_list);
    let rid = l.sent.last().unwrap().0;
    l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-a", "title": "Fleet", "message_count": 3, "last_active_at": 2000.0}
        ]})),
    );
    assert_eq!(a.picker_rows().len(), 1, "the re-issued reply paints the match");
}

#[test]
fn picker_digits_filter_backspace_and_esc() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.cmd_resume(&mut l);
    let rid = l.sent.last().unwrap().0;
    l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-a", "title": "Fleet", "message_count": 3, "last_active_at": 2000.0},
            {"id": "store-b", "title": "Other", "message_count": 4, "last_active_at": 1000.0}
        ]})),
    );
    // Empty filter: 2 quick-selects row 2 (absolute index 1).
    a.key("", Some('2'), &mut l);
    assert_eq!(a.pick, 1);
    assert_eq!(a.picker_filter, "");
    // Typed text makes digits filter characters instead of selections.
    a.key("", Some('f'), &mut l);
    a.key("", Some('2'), &mut l);
    assert_eq!(a.picker_filter, "f2");
    assert_eq!(a.pick, 1, "the pick did not jump");
    // Backspace edits the filter and re-arms the debounce.
    a.key("KEY_BACKSPACE", None, &mut l);
    assert_eq!(a.picker_filter, "f");
    a.picker_filter_at = Instant::now() - PICKER_DEBOUNCE - Duration::from_millis(10);
    a.poll_picker_filter(&mut l);
    assert!(a.await_list);
    let rid = l.sent.last().unwrap().0;
    // Esc closes the picker, clears the filter and drops the wait, so a late
    // list reply must not pop it back open.
    a.key("KEY_ESC", None, &mut l);
    assert!(a.picker.is_none());
    assert_eq!(a.state, State::Idle);
    assert!(!a.await_list);
    assert_eq!(a.picker_filter, "");
    assert!(a.blocks.iter().any(|b| b.text().contains("resume cancelled")));
    assert!(l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-z", "title": "late", "message_count": 1}
        ]})),
    ));
    assert!(a.picker.is_none(), "a late reply after Esc is dropped");
}

#[test]
fn show_picker_sorts_newest_and_hides_empty_sessions() {
    let (mut a, _l) = app();
    ready(&mut a);
    a.show_picker(&json!({"sessions": [
        {"id": "store-old", "title": "old", "message_count": 3, "last_active_at": 300.0},
        {"id": "store-empty", "title": "cron", "message_count": 0, "last_active_at": 900.0},
        {"id": "store-new", "title": "new", "message_count": 5, "last_active_at": 800.0},
        {"id": "store-null", "title": "null", "message_count": 2, "last_active_at": null, "started_at": 700.0},
        {"id": "store-missing", "title": "missing", "message_count": 1},
        {"id": "store-live", "title": "current", "message_count": 9, "last_active_at": 950.0},
        {"id": "store-tie-b", "title": "tie b", "message_count": 1, "last_active_at": 500.0},
        {"id": "store-tie-a", "title": "tie a", "message_count": 1, "last_active_at": 500.0}
    ]}));
    let ids: Vec<String> = a.picker_rows().into_iter().map(|r| r.0).collect();
    assert_eq!(
        ids,
        vec![
            "store-new",
            "store-null",
            "store-tie-a",
            "store-tie-b",
            "store-old",
            "store-missing"
        ],
        "newest first, started_at fallback, id tiebreak, missing last"
    );
    assert!(
        !ids.iter().any(|id| id == "store-empty"),
        "a 0-message session is hidden"
    );
    assert!(
        !ids.iter().any(|id| id == "store-live"),
        "the current session stays out of its own picker"
    );
}

#[test]
fn show_picker_hides_automated_sources() {
    let (mut a, _l) = app();
    ready(&mut a);
    a.show_picker(&json!({"sessions": [
        {"id": "store-canary", "title": "class-canary-watch · Dec 22 10:09",
         "source": "cron", "message_count": 1, "last_active_at": 900.0},
        {"id": "store-hook", "title": "webhook", "source": "webhook",
         "message_count": 3, "last_active_at": 850.0},
        {"id": "store-local", "title": "Fleet Notify", "source": "local",
         "message_count": 4, "last_active_at": 800.0}
    ]}));
    assert_eq!(a.state, State::Pick);
    let ids: Vec<String> = a.picker_rows().into_iter().map(|r| r.0).collect();
    assert_eq!(
        ids,
        vec!["store-local"],
        "cron/webhook runs are job history, not conversations"
    );
}

#[test]
fn show_picker_drops_empty_human_rows() {
    let (mut a, _l) = app();
    ready(&mut a);
    a.show_picker(&json!({"sessions": [
        {"id": "store-empty", "title": "empty", "source": "local",
         "message_count": 0, "last_active_at": 900.0},
        {"id": "store-two", "title": "two", "source": "local",
         "message_count": 2, "last_active_at": 800.0}
    ]}));
    let rows = a.picker_rows();
    assert_eq!(rows.len(), 1, "a 0-message session has nothing to resume");
    assert_eq!(rows[0].0, "store-two");
    assert_eq!(rows[0].2, "2");
}

#[test]
fn picker_with_only_automated_rows_says_nothing_to_resume() {
    let (mut a, _l) = app();
    ready(&mut a);
    a.show_picker(&json!({"sessions": [
        {"id": "store-canary", "title": "class-canary-watch · Dec 22 10:09",
         "source": "cron", "message_count": 1}
    ]}));
    assert!(a.picker.is_none());
    assert!(
        a.blocks.iter().any(|b| b.text().contains("no resumable sessions")),
        "{:?}",
        a.blocks.iter().map(Block::text).collect::<Vec<_>>()
    );
    assert!(
        !a.blocks.iter().any(|b| b.text().contains("no stored sessions")),
        "the store is not empty, only its rows automated"
    );
}

#[test]
fn resume_checked_still_resumes_an_automated_row() {
    let (mut a, mut l) = app();
    let last = a.last_session.clone();
    crate::session::write_last_session(&last, "store-canary");
    // The startup check must resume a stored id even when its row is a cron
    // run. Applying the picker's filter here would clear last_session and
    // lose the session the user actually resumed.
    a.resume_checked(
        "store-canary",
        &json!({"sessions": [
            {"id": "store-canary", "source": "cron", "message_count": 1}
        ]}),
        &mut l,
    );
    assert_eq!(l.last_method(), Some("session.resume"));
    assert_eq!(
        l.params_last_of("session.resume"),
        Some(json!({"session_id": "store-canary"}))
    );
    assert_eq!(a.session.stored_sid.as_deref(), Some("store-canary"));
    assert_eq!(
        crate::session::read_last_session(&last).as_deref(),
        Some("store-canary"),
        "the pointer to an automated row is not cleared by the check"
    );
}

#[test]
fn picker_empty_store_and_no_matches_are_distinct() {
    let (mut a, mut l) = app();
    ready(&mut a);
    // An unfiltered empty reply closes the picker with the store's own note.
    a.show_picker(&json!({"sessions": []}));
    assert!(a.picker.is_none());
    let noted = a.blocks.len();
    assert!(a.blocks.iter().any(|b| b.text().contains("no stored sessions")));

    // A filter that matches nothing keeps the picker open so Backspace can
    // widen it, and must not claim the store is gone.
    a.cmd_resume(&mut l);
    let rid = l.sent.last().unwrap().0;
    l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-a", "title": "Fleet", "message_count": 2}
        ]})),
    );
    assert_eq!(a.state, State::Pick);
    a.key("", Some('z'), &mut l);
    a.picker_filter_at = Instant::now() - PICKER_DEBOUNCE - Duration::from_millis(10);
    a.poll_picker_filter(&mut l);
    let rid = l.sent.last().unwrap().0;
    l.deliver(&mut a, rid, Reply::Result(json!({"sessions": []})));
    assert_eq!(a.state, State::Pick, "the filter line survives an empty result");
    assert_eq!(a.picker.as_deref().map(<[Value]>::len), Some(0));
    assert_eq!(a.picker_filter, "z");
    assert!(
        !a.blocks[noted..]
            .iter()
            .any(|b| b.text().contains("no stored sessions")),
        "a no-match filter must not read as an empty store"
    );
}

#[test]
fn picker_marks_a_full_page_as_capped() {
    let (mut a, _l) = app();
    ready(&mut a);
    let rows: Vec<Value> = (0..PICKER_LIMIT)
        .map(|i| {
            json!({
                "id": format!("store-{i:03}"),
                "title": format!("t{i}"),
                "message_count": 1,
                "last_active_at": 100.0 + i as f64
            })
        })
        .collect();
    a.show_picker(&json!({"sessions": rows}));
    assert!(a.picker_capped, "a page at the cap is not the whole store");
    assert_eq!(a.picker_rows().len(), PICKER_LIMIT);
}

#[test]
fn picker_capped_empty_page_stays_open() {
    let (mut a, _l) = app();
    ready(&mut a);
    let rows: Vec<Value> = (0..PICKER_LIMIT)
        .map(|i| {
            json!({
                "id": format!("store-{i:03}"),
                "title": format!("cron-{i}"),
                "message_count": 0,
                "last_active_at": 100.0 + i as f64
            })
        })
        .collect();
    a.show_picker(&json!({"sessions": rows}));
    assert_eq!(
        a.state,
        State::Pick,
        "a capped empty page keeps the picker open so the cap is visible"
    );
    assert!(a.picker_capped);
    assert_eq!(a.picker.as_deref().map(<[Value]>::len), Some(0));
    assert!(a.picker_filter.is_empty());
}

#[test]
fn picker_capped_filtered_empty_page_stays_open() {
    let (mut a, mut l) = app();
    ready(&mut a);
    a.cmd_resume(&mut l);
    let rid = l.sent.last().unwrap().0;
    l.deliver(
        &mut a,
        rid,
        Reply::Result(json!({"sessions": [
            {"id": "store-a", "title": "Fleet", "message_count": 2, "last_active_at": 2000.0}
        ]})),
    );
    a.key("", Some('z'), &mut l);
    a.picker_filter_at = Instant::now() - PICKER_DEBOUNCE - Duration::from_millis(10);
    a.poll_picker_filter(&mut l);
    let rid = l.sent.last().unwrap().0;
    let rows: Vec<Value> = (0..PICKER_LIMIT)
        .map(|i| {
            json!({
                "id": format!("store-{i:03}"),
                "title": format!("cron-{i}"),
                "message_count": 0,
                "last_active_at": 100.0 + i as f64
            })
        })
        .collect();
    l.deliver(&mut a, rid, Reply::Result(json!({"sessions": rows})));
    assert_eq!(
        a.state,
        State::Pick,
        "a capped filtered miss keeps the picker open so the cap is visible"
    );
    assert!(a.picker_capped);
    assert_eq!(a.picker.as_deref().map(<[Value]>::len), Some(0));
    assert_eq!(a.picker_filter, "z");
    assert_eq!(a.picker_shown_query, "z");
}

#[test]
fn recency_labels_are_compact_and_clamp_future() {
    let now = 1_000_000.0;
    assert_eq!(recency_label(&json!({"last_active_at": now}), now), "now");
    assert_eq!(recency_label(&json!({"last_active_at": now - 120.0}), now), "2m");
    assert_eq!(recency_label(&json!({"last_active_at": now - 7_200.0}), now), "2h");
    assert_eq!(
        recency_label(&json!({"last_active_at": now - 3.0 * 86_400.0}), now),
        "3d"
    );
    // A future timestamp clamps to now, not a negative age.
    assert_eq!(
        recency_label(&json!({"last_active_at": now + 500.0}), now),
        "now"
    );
    // started_at is the fallback when last_active_at is null or absent.
    assert_eq!(
        recency_label(&json!({"last_active_at": null, "started_at": now - 3_600.0}), now),
        "1h"
    );
    assert_eq!(recency_label(&json!({"id": "x"}), now), "—");
    // Older than a week is a UTC calendar day; epoch day 0 is Jan 1 1970.
    assert_eq!(
        recency_label(&json!({"last_active_at": 0.0}), 10.0 * 86_400.0),
        "Jan 1"
    );
}
