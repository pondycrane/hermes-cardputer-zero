//! The renderer's host-side checks: row shapes against the same inputs the
//! Python client's `block_lines` would see, and the geometry coupling the
//! core model and the panel share.

use super::*;
use std::path::PathBuf;
use tinyhermes_panel::{theme, PANEL_H, PANEL_W};
use tinyhermes_core::app::{Pending, Session, State, Via};
use tinyhermes_core::blocks::{Block, Kind, ToolStatus};


/// The sandbox-safe temp base: bazel's `TEST_TMPDIR` (isolated per test
/// action) when present, the system temp dir otherwise.
fn base() -> PathBuf {
    // /tmp: the sandbox allows writes there (the control-socket tests bind
    // in it), and bazel's TEST_TMPDIR turned out to be intermittently
    // unwritable under the linux-sandbox.
    std::env::temp_dir()
}

fn app() -> App {
    let tag = std::thread::current().name().unwrap_or("t").replace("::", "-");
    let tag = format!("{tag}-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0));
    let dir = base()
        .join(format!("tinyhermes-render-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = App::new(dir.join("last_session"));
    a.session = Session {
        sid: Some("runtime-x".to_owned()),
        stored_sid: Some("store-abcdefgh".to_owned()),
        ready: true,
        ..Default::default()
    };
    a
}

#[test]
fn quiet_shapes_show_the_conversation_not_the_trace() {
    let fonts = FontStore::load();
    let mut a = app();
    let mut user = Block::new(Kind::User);
    user.set_text("why is sym empty?");
    let mut agent = Block::new(Kind::Agent);
    agent.set_text("the keymap parser missed it");
    let mut tool = Block::new(Kind::Tool);
    tool.name = "grep".to_owned();
    tool.context = "grep -rn sym".to_owned();
    tool.status = Some(ToolStatus::Done);
    tool.result = "no matches".to_owned();
    let mut bad = Block::new(Kind::Tool);
    bad.context = "uname -m".to_owned();
    bad.status = Some(ToolStatus::Failed);
    let mut gen = Block::new(Kind::Tool);
    gen.status = Some(ToolStatus::Generating);
    let mut note = Block::new(Kind::Sys);
    note.set_text("resuming last session");
    let mut err = Block::new(Kind::Err);
    err.set_text("gateway not ready");
    a.blocks = vec![user, agent, tool, bad, gen, note, err];
    let ls = lines(&a, &fonts, theme::TEXT_W);
    let texts: Vec<&str> = ls.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts,
        vec![
            "› why is sym empty?",
            "the keymap parser missed it",
            "◐ 3 tools…",
            "resuming last session",
            "! gateway not ready",
        ],
        "{texts:?}"
    );
    // colours: user teal, agent bright, running run amber, note dim, error red
    let cols: Vec<u16> = ls.iter().map(|l| l.color).collect();
    assert_eq!(cols, vec![TEAL, FG, AMBER, DIM, RED], "{cols:?}");
}

#[test]
fn verbose_shows_each_tool_with_one_result_row() {
    let fonts = FontStore::load();
    let mut a = app();
    a.verbose = true;
    let mut user = Block::new(Kind::User);
    user.set_text("why is sym empty?");
    let mut agent = Block::new(Kind::Agent);
    agent.set_text("the keymap parser missed it");
    let mut tool = Block::new(Kind::Tool);
    tool.name = "grep".to_owned();
    tool.context = "grep -rn sym".to_owned();
    tool.status = Some(ToolStatus::Done);
    tool.result = "no matches".to_owned();
    let mut bad = Block::new(Kind::Tool);
    bad.context = "uname -m".to_owned();
    bad.status = Some(ToolStatus::Failed);
    let mut gen = Block::new(Kind::Tool);
    gen.status = Some(ToolStatus::Generating);
    let mut note = Block::new(Kind::Sys);
    note.set_text("resuming last session");
    let mut err = Block::new(Kind::Err);
    err.set_text("gateway not ready");
    a.blocks = vec![user, agent, tool, bad, gen, note, err];
    let ls = lines(&a, &fonts, theme::TEXT_W);
    let texts: Vec<&str> = ls.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts,
        vec![
            "› why is sym empty?",
            "the keymap parser missed it",
            "● grep -rn sym",
            "  no matches",
            "✗ uname -m",
            "◌ tool",
            "resuming last session",
            "! gateway not ready",
        ],
        "{texts:?}"
    );
    // colours: user teal, agent bright, done green, result dim, failed RED,
    // gen amber, note dim, error red
    let cols: Vec<u16> = ls.iter().map(|l| l.color).collect();
    assert_eq!(
        cols,
        vec![TEAL, FG, GREEN, DIM, RED, AMBER, DIM, RED],
        "failed tools render in RED (issue #10, P4)"
    );
}

#[test]
fn verbose_keeps_one_fitted_result_row() {
    let fonts = FontStore::load();
    let mut a = app();
    a.verbose = true;
    let mut tool = Block::new(Kind::Tool);
    tool.name = "terminal".to_owned();
    tool.context = "ls".to_owned();
    tool.status = Some(ToolStatus::Done);
    // The reducer normally flattens a tool result to one line; even a
    // multi-line payload must not become a dump.
    tool.result = "line one with a long result; line two; line three; line four and more text to overflow the row"
        .to_owned();
    a.blocks = vec![tool];
    let ls = lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), 2, "{:?}", ls.iter().map(|l| &l.text).collect::<Vec<_>>());
    assert_eq!(ls[0].text, "● ls");
    assert!(ls[1].text.starts_with("  "));
    assert!(ls[1].text.ends_with("…"), "the long result is fitted: {:?}", ls[1].text);
    assert_eq!(ls[1].face, Role::Tiny);
}

#[test]
fn quiet_fallback_keeps_a_reasoning_only_body_visible() {
    let fonts = FontStore::load();
    let mut a = app();
    let mut t = Block::new(Kind::Thought);
    t.set_text("reasoning without prose yet");
    a.blocks = vec![t];
    let ls = lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), 1);
    assert_eq!(ls[0].text, "working…");
    assert_eq!(ls[0].color, DIM);
    // The same transcript in verbose is the reasoning row, not the fallback.
    a.verbose = true;
    let ls = lines(&a, &fonts, theme::TEXT_W);
    assert!(ls[0].text.starts_with("~ "));
}

#[test]
fn quiet_fixture_line_dump() {
    // The DoD's live-turn fixture: a two-line prompt, reasoning, three tool
    // calls (one with a four-line result) and a two-line answer. Quiet shows
    // the prompt, one run row and the answer; the dump is what the sim
    // harness reports.
    let fonts = FontStore::load();
    let mut a = app();
    let mut user = Block::new(Kind::User);
    user.set_text("find why the sym key is empty on the cardputer and fix the keymap parser");
    let mut thought = Block::new(Kind::Thought);
    thought.set_text("the keymap parser missed the sym row. check the table and the fallback.");
    let mut grep = Block::new(Kind::Tool);
    grep.name = "grep".to_owned();
    grep.context = "grep -rn sym crates".to_owned();
    grep.status = Some(ToolStatus::Done);
    grep.result = "no matches".to_owned();
    let mut terminal = Block::new(Kind::Tool);
    terminal.name = "terminal".to_owned();
    terminal.context = "sed -n '1,4p' keymap.map".to_owned();
    terminal.status = Some(ToolStatus::Done);
    terminal.result = "line one; line two; line three; line four".to_owned();
    let mut read = Block::new(Kind::Tool);
    read.name = "read".to_owned();
    read.context = "read keymap.map".to_owned();
    read.status = Some(ToolStatus::Failed);
    let mut agent = Block::new(Kind::Agent);
    agent.set_text("the keymap parser missed the sym row. i fixed the table and the fallback.");
    a.blocks = vec![user, thought, grep, terminal, read, agent];

    let ls = lines(&a, &fonts, theme::TEXT_W);
    let dump: Vec<&str> = ls.iter().map(|l| l.text.as_str()).collect();
    println!("quiet fixture rows:\n{}", dump.join("\n"));
    assert_eq!(dump.iter().filter(|t| t.starts_with("› ")).count(), 1);
    assert_eq!(dump.iter().filter(|t| t.starts_with("✗ 3 tools · 1 failed")).count(), 1);
    assert!(
        !dump.iter().any(|t| t.starts_with("~ ") || t.starts_with("  line one")),
        "quiet hides reasoning and tool results: {dump:?}"
    );
    // A tool run is one row, so the whole fixture is prompt + run + answer.
    assert_eq!(ls.len(), 2 + 1 + 2, "{dump:?}");

    a.verbose = true;
    let ls = lines(&a, &fonts, theme::TEXT_W);
    let dump: Vec<&str> = ls.iter().map(|l| l.text.as_str()).collect();
    println!("verbose fixture rows:\n{}", dump.join("\n"));
    assert!(dump.iter().any(|t| t.starts_with("~ ")), "reasoning returns");
    assert_eq!(dump.iter().filter(|t| t.starts_with("● grep")).count(), 1);
    assert_eq!(dump.iter().filter(|t| t.starts_with("● sed")).count(), 1);
    assert_eq!(dump.iter().filter(|t| t.starts_with("✗ read")).count(), 1);
    // Exactly one fitted result row per tool with a result (the user
    // prompt's continuation rows are prose, not tiny).
    assert_eq!(
        ls.iter().filter(|l| l.face == Role::Tiny && l.text.starts_with("  ")).count(),
        2,
        "{dump:?}"
    );
}


#[test]
fn thought_is_capped_and_dimmed() {
    let fonts = FontStore::load();
    let mut a = app();
    a.verbose = true;
    let mut t = Block::new(Kind::Thought);
    t.set_text(&(0..200).map(|_| "word ").collect::<String>());
    a.blocks = vec![t];
    let ls = lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), THOUGHT_LINES);
    assert!(ls[0].text.starts_with("~ "));
    assert!(ls[1].text.starts_with("  "));
    assert!(ls[1].text.ends_with("…"), "the cap is marked: {:?}", ls[1].text);
    assert_eq!(ls[0].color, THOUGHT);
}

#[test]
fn approval_card_lists_choices_with_the_pick_marked() {
    let fonts = FontStore::load();
    let mut a = app();
    let mut card = Block::new(Kind::Req);
    card.approval = true;
    card.name = "p1".to_owned();
    card.context = "rm -rf /tmp/x".to_owned();
    card.choices = ["once", "session", "always", "deny"].iter().map(|s| s.to_string()).collect();
    a.blocks = vec![card];
    a.pending = Some(Pending {
        key: "p1".to_owned(),
        method: "approval".to_owned(),
        id: None,
        via: Via::Event,
        prompt_id: None,
        generation: None,
        params: serde_json::json!({}),
    });
    a.pick = 1;
    let ls = lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls[0].text, "⚑ approve");
    assert_eq!(ls[0].color, AMBER);
    assert!(ls[1].text.contains("rm -rf /tmp/x"));
    let choices = &ls[2];
    assert!(choices.text.contains("[1]once"), "{:?}", choices.text);
    assert!(choices.text.contains("[2]session*"), "the pick is starred: {:?}", choices.text);
    assert_eq!(choices.color, TEAL, "the card is live while the prompt pends");
}

#[test]
fn picker_rows_number_and_page() {
    let fonts = FontStore::load();
    let mut a = app();
    let rows: Vec<serde_json::Value> = (0..12)
        .map(|i| serde_json::json!({"id": format!("s{i}"), "title": format!("t{i}"), "message_count": i}))
        .collect();
    a.picker = Some(rows);
    a.state = State::Pick;
    let ls = picker_lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), PICKER_ROWS + 1, "9 rows + the count hint");
    assert!(
        ls[0].text.starts_with("1. t0 · — · 0 msgs"),
        "a missing timestamp is not 'now': {:?}",
        ls[0].text
    );
    assert!(ls[8].text.starts_with("9. t8 · — · 8 msgs"), "{:?}", ls[8].text);
    assert!(ls[9].text.contains("page 1/2 · 12 sessions"), "{:?}", ls[9].text);
    assert_eq!(ls[0].color, TEAL, "row 0 is picked");
    a.picker_page = PICKER_ROWS;
    a.pick = PICKER_ROWS;
    let ls = picker_lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), 4, "the last page has 3 rows + the hint");
    assert!(ls[0].text.starts_with("1. t9 · — · 9 msgs"), "{:?}", ls[0].text);
    assert_eq!(ls[0].color, TEAL, "the highlight follows the pick to page 2");
    assert!(ls[1].color == FG, "unpicked rows stay bright");
    assert!(ls[3].text.contains("page 2/2"), "{:?}", ls[3].text);
}

#[test]
fn picker_label_carries_recency_and_fits() {
    let fonts = FontStore::load();
    let mut a = app();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    a.picker = Some(vec![
        serde_json::json!({"id": "s-new", "title": "Fleet Notify", "message_count": 64,
                           "last_active_at": now - 7_200.0}),
        serde_json::json!({"id": "s-old", "title": "Off-LAN connectivity check", "message_count": 2,
                           "last_active_at": now - 10.0 * 86_400.0}),
        serde_json::json!({"id": "s-none", "title": "no timestamp", "message_count": 1}),
    ]);
    a.state = State::Pick;
    let ls = picker_lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), 4, "3 rows + the count hint");
    assert!(
        ls[0].text.contains("Fleet Notify") && ls[0].text.contains("2h"),
        "recent rows show an age: {:?}",
        ls[0].text
    );
    let rec = ls[1].text.split(" · ").nth(1).unwrap_or_default();
    assert!(
        rec.contains(' ') && rec.chars().next().is_some_and(|c| c.is_ascii_uppercase()),
        "an old row shows its UTC day, not an age: {:?}",
        rec
    );
    assert!(
        ls[2].text.contains("—"),
        "a missing timestamp is not 'now': {:?}",
        ls[2].text
    );
    let small = fonts.small.px(SMALL_PX);
    for line in &ls {
        assert!(
            small.width(&line.text) <= theme::TEXT_W as f64 + 0.5,
            "overflows the panel: {:?}",
            line.text
        );
    }
    assert!(ls[3].text.contains("3 sessions"), "{:?}", ls[3].text);
}

#[test]
fn picker_hint_marks_a_capped_page() {
    let fonts = FontStore::load();
    let mut a = app();
    let rows: Vec<serde_json::Value> = (0..12)
        .map(|i| serde_json::json!({"id": format!("s{i}"), "title": format!("t{i}"), "message_count": 1}))
        .collect();
    a.picker = Some(rows);
    a.state = State::Pick;
    a.picker_capped = true;
    let ls = picker_lines(&a, &fonts, theme::TEXT_W);
    assert!(
        ls.last().unwrap().text.contains("capped at 200"),
        "a capped page says it is a subset: {:?}",
        ls.last().unwrap().text
    );
}

#[test]
fn picker_filter_empty_result_says_no_matches_not_gone() {
    let fonts = FontStore::load();
    let mut a = app();
    a.picker = Some(Vec::new());
    a.picker_filter = "zzz".to_owned();
    a.state = State::Pick;
    let ls = picker_lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), 1);
    assert!(
        ls[0].text.contains("no matches for \"zzz\""),
        "{:?}",
        ls[0].text
    );
    assert!(!ls[0].text.contains("no stored sessions"));
}

#[test]
fn picker_capped_empty_page_names_the_cap() {
    let fonts = FontStore::load();
    let mut a = app();
    a.picker = Some(Vec::new());
    a.picker_capped = true;
    a.state = State::Pick;
    let ls = picker_lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), 1);
    assert!(
        ls[0].text.contains("newest 200") && ls[0].text.contains("capped at 200"),
        "a capped empty page must name the cap, not claim the store is empty: {:?}",
        ls[0].text
    );
    assert!(!ls[0].text.contains("no stored sessions"));
}

#[test]
fn picker_capped_filtered_empty_page_names_the_cap() {
    let fonts = FontStore::load();
    let mut a = app();
    a.picker = Some(Vec::new());
    a.picker_filter = "zzz".to_owned();
    a.picker_capped = true;
    a.state = State::Pick;
    let ls = picker_lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), 1);
    assert!(
        ls[0].text.contains("newest 200") && ls[0].text.contains("capped at 200"),
        "a capped filtered miss must name the cap, not imply no matches in the store: {:?}",
        ls[0].text
    );
    assert!(!ls[0].text.contains("no stored sessions"));
}

#[test]
fn core_and_panel_geometry_agree() {
    // the model clamps scroll against core's MAX_LINES; the panel's
    // full-body cap is the same number or the two halves disagree. A
    // one-row strip must reproduce the old INPUT_H geometry exactly.
    assert_eq!(tinyhermes_core::app::MAX_LINES, MAX_LINES);
    assert_eq!(tinyhermes_core::app::PICKER_ROWS, PICKER_ROWS);
    assert_eq!(body_row_count(1, PANEL_H), MAX_LINES);
    assert_eq!(strip_height(1), INPUT_H);
    assert_eq!(tinyhermes_core::blocks::MAX_BLOCKS, 240);
    assert_eq!(tinyhermes_core::blocks::MAX_SCROLL, 200);
}

#[test]
fn the_dead_screen_offers_the_setup_key() {
    let mut a = app();
    a.state = State::Dead;
    assert_eq!(input_hint(&a), "s: setup");
    a.state = State::Idle;
    assert_eq!(input_hint(&a), "ask hermes… · tab: details");
    a.picker = Some(Vec::new());
    assert_eq!(input_hint(&a), "type to filter · Enter resume · Esc cancel");
    // The picker swallows Tab, so its hint does not flip with the transcript
    // mode (issue #38).
    a.verbose = true;
    assert_eq!(input_hint(&a), "type to filter · Enter resume · Esc cancel");
    a.picker = None;
    assert_eq!(input_hint(&a), "ask hermes… · tab: quiet");
    // the dead screen keeps its setup key in either mode
    a.state = State::Dead;
    assert_eq!(input_hint(&a), "s: setup");
}

#[test]
fn draw_paints_the_frame_within_the_panel() {
    // a smoke render on a canvas: every row the projection yields lands in
    // bounds, the bars are painted, and nothing panics on a full transcript.
    let fonts = FontStore::load();
    let mut a = app();
    let mut tool = Block::new(Kind::Tool);
    tool.context = "long command that will need fitting onto the mono row 0123456789".to_owned();
    tool.status = Some(ToolStatus::Done);
    let mut agent = Block::new(Kind::Agent);
    agent.set_text(&(0..80).map(|_| "prose ").collect::<String>());
    a.blocks = vec![tool, agent];
    let ls = lines(&a, &fonts, theme::TEXT_W);
    a.sync_lines(ls.len());
    let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, BG);
    draw(&mut canvas, &a, &fonts, &ls, true, true);
    // the top bar and input strip are painted
    assert_eq!(canvas.get(0, 0), PANEL);
    assert_eq!(canvas.get(0, PANEL_H - 1), PANEL);
    assert_eq!(canvas.get(0, TOP_H), RULE);
    assert_eq!(canvas.get(0, PANEL_H - INPUT_H - 1), RULE);
}

#[test]
fn a_long_prompt_composes_multiple_rows_with_its_head_visible() {
    // The RED-first probe for issue #32: compose a prompt long enough to
    // wrap, then draw it on the real 320x170 panel. The old strip kept only
    // the tail of one row and dropped the head; this asserts the head is in
    // the composed rows and the strip grew past one row.
    let fonts = FontStore::load();
    let mut a = app();
    a.input = "head-visible: the strip must wrap this prompt, not truncate its head. \
                It is long enough to need more than one row on the 320 px panel."
        .to_owned();
    let (rows, hidden) = input_rows(&a, &fonts, PANEL_W);
    assert!(!hidden, "the whole prompt fits inside the row cap");
    assert!(
        rows.len() > 1,
        "the strip grew to more than one row instead of truncating: {rows:?}"
    );
    assert!(
        rows[0].contains("head-visible"),
        "the head of the prompt is present: {rows:?}"
    );
    assert!(rows.len() <= MAX_INPUT_ROWS, "the strip is capped: {rows:?}");

    let strip_h = strip_height(rows.len());
    let body = body_row_count(rows.len(), PANEL_H);
    assert!(body < MAX_LINES, "the body yields rows to the grown strip");
    a.set_body_rows(body);
    let ls = lines(&a, &fonts, theme::TEXT_W);
    a.sync_lines(ls.len());
    let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, BG);
    draw(&mut canvas, &a, &fonts, &ls, true, true);
    assert_eq!(
        canvas.get(0, PANEL_H - strip_h - 1),
        RULE,
        "the strip rule moved up with the grown strip"
    );
}

#[test]
fn input_past_the_cap_shows_the_tail_and_marks_hidden_rows() {
    // A 200-char prompt wraps past the three-row cap: the last three rows
    // stay, the head is hidden, and the prompt slot carries `…` so the
    // reader knows rows are above (issue #32, point 3).
    let fonts = FontStore::load();
    let mut a = app();
    a.input = concat!(
        "BEGIN-HIDDEN ",
        "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike ",
        "november oscar papa quebec romeo sierra tango uniform victor whiskey xray yankee ",
        "zulu END-TAIL"
    )
    .to_owned();
    let (rows, hidden) = input_rows(&a, &fonts, PANEL_W);
    assert!(hidden, "the prompt is longer than the cap");
    assert_eq!(rows.len(), MAX_INPUT_ROWS, "the strip stops at the cap");
    assert!(
        rows.last().unwrap().contains("END-TAIL"),
        "the newest line is shown: {rows:?}"
    );
    assert!(
        !rows.iter().any(|r| r.contains("BEGIN-HIDDEN")),
        "the head is above the cap: {rows:?}"
    );

    let strip_h = strip_height(rows.len());
    let cap = body_row_count(rows.len(), PANEL_H);
    a.set_body_rows(cap);
    let ls = lines(&a, &fonts, theme::TEXT_W);
    a.sync_lines(ls.len());
    let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, BG);
    draw(&mut canvas, &a, &fonts, &ls, true, true);
    let rule_y = PANEL_H - strip_h - 1;
    assert_eq!(canvas.get(0, rule_y), RULE);
    let first_y = PANEL_H - strip_h + 1;
    assert!(
        (PAD_X..PAD_X + 12)
            .any(|x| (first_y..first_y + LINE_H).any(|y| canvas.get(x, y) != PANEL)),
        "the hidden-rows marker is drawn in the prompt slot"
    );
}

#[test]
fn the_caret_follows_the_last_wrapped_row_and_stays_inside() {
    let fonts = FontStore::load();
    let mut a = app();
    a.input =
        "caret: follow the last wrapped row of this two-row prompt, inside the panel.".to_owned();
    let (rows, hidden) = input_rows(&a, &fonts, PANEL_W);
    assert!(!hidden);
    assert_eq!(rows.len(), 2, "this prompt wraps to two rows: {rows:?}");

    let strip_h = strip_height(rows.len());
    a.set_body_rows(body_row_count(rows.len(), PANEL_H));
    let ls = lines(&a, &fonts, theme::TEXT_W);
    a.sync_lines(ls.len());
    let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, BG);
    draw(&mut canvas, &a, &fonts, &ls, true, true);
    let prose = fonts.prose.px(PROSE_PX);
    let last = rows.last().unwrap();
    let cx = (PAD_X + 12 + prose.width(last) as i32).min(PANEL_W - 8);
    let last_y = PANEL_H - strip_h + 1 + (rows.len() as i32 - 1) * LINE_H;
    assert_eq!(canvas.get(cx + 2, last_y + 2), TEAL, "caret on the last row");
    assert!(cx + 3 < PANEL_W, "caret stays inside the right edge");
}

#[test]
fn the_body_yields_rows_to_a_grown_strip_and_stops_above_it() {
    let fonts = FontStore::load();
    let mut a = app();
    a.blocks = (0..20)
        .map(|_| {
            let mut b = Block::new(Kind::Agent);
            b.set_text("body row");
            b
        })
        .collect();
    a.input = concat!(
        "the strip takes three rows so the body loses two, and the newest ",
        "transcript row must stay above the strip instead of overlapping it. ",
        "This prompt is deliberately long enough to fill the cap."
    )
    .to_owned();
    let (rows, _) = input_rows(&a, &fonts, PANEL_W);
    let strip_h = strip_height(rows.len());
    let cap = body_row_count(rows.len(), PANEL_H);
    assert_eq!(cap, MAX_LINES - (rows.len() - 1));
    let rule_y = PANEL_H - strip_h - 1;
    assert!(BODY_Y + (cap as i32 - 1) * LINE_H < rule_y, "last row above the rule");
    assert!(BODY_Y + cap as i32 * LINE_H > rule_y, "the next row would cross");

    a.set_body_rows(cap);
    let ls = lines(&a, &fonts, theme::TEXT_W);
    a.sync_lines(ls.len());
    assert_eq!(a.body_rows, cap);
    assert_eq!(a.anchor, ls.len().saturating_sub(cap), "the newest row stays");
    assert_eq!(a.scroll_rows(), 0);
    let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, BG);
    draw(&mut canvas, &a, &fonts, &ls, true, true);
    assert_eq!(canvas.get(0, rule_y), RULE);
    assert_eq!(canvas.get(0, rule_y + 1), PANEL);
}

#[test]
fn scroll_indicator_reports_the_offset_from_the_bottom() {
    let fonts = FontStore::load();
    let mut a = app();
    a.blocks = (0..40)
        .map(|_| {
            let mut b = Block::new(Kind::Agent);
            b.set_text("row");
            b
        })
        .collect();
    let ls = lines(&a, &fonts, theme::TEXT_W);
    a.sync_lines(ls.len());
    assert_eq!(
        scroll_indicator(&a, ls.len(), a.body_rows),
        None,
        "at the bottom nothing is above"
    );
    a.anchor = 15;
    assert_eq!(
        scroll_indicator(&a, ls.len(), a.body_rows),
        Some("↑ 15/30".to_owned()),
        "the indicator counts rows scrolled up from the bottom, out of the bounded scrollback"
    );
    a.anchor = 0;
    assert_eq!(
        scroll_indicator(&a, ls.len(), a.body_rows),
        Some("↑ 30/30".to_owned())
    );
    assert_eq!(
        scroll_indicator(&a, 5, a.body_rows),
        None,
        "a short transcript never scrolls"
    );
}

// ── slash completion menu (issue #27) ──────────────────────────────────────

#[test]
fn menu_rows_follow_the_command_table_and_mark_the_selection() {
    let fonts = FontStore::load();
    let mut a = app();
    a.input = "/".to_owned();
    a.refresh_menu();
    let rows = menu_lines(&a, &fonts, theme::TEXT_W);
    let texts: Vec<&str> = rows.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts,
        vec!["› /new", "  /resume", "  /setup", "  /help", "  /quit"]
    );
    assert_eq!(rows[0].color, TEAL);
    assert!(rows[1..].iter().all(|l| l.color == FG));
    // Tab moves the marker and the colours, not the order.
    a.menu.as_mut().unwrap().selected = 1;
    let rows = menu_lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(rows[1].text, "› /resume");
    assert_eq!(rows[1].color, TEAL);
    assert_eq!(rows[0].color, FG);
}

#[test]
fn menu_rows_fit_a_240_wide_panel_without_overflow() {
    // A 240x135 display is narrower than the nominal 320x170 panel. The menu
    // must fit its rows to the canvas width and paint inside it, not spill
    // past the right edge.
    let fonts = FontStore::load();
    let mut a = app();
    a.input = "/re".to_owned();
    a.refresh_menu();
    let text_w = 240 - theme::PAD_X * 2;
    let rows = menu_lines(&a, &fonts, text_w);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].text, "› /resume");
    let small = fonts.small.px(SMALL_PX);
    assert!(small.width(&rows[0].text) as i32 <= text_w);
    let mut canvas = Canvas::filled(240, 135, BG);
    let body = lines(&a, &fonts, text_w);
    a.sync_lines(body.len());
    draw(&mut canvas, &a, &fonts, &body, true, true);
    // The menu's top rule and panel sit above the input strip, within 240x135.
    let y0 = 135 - INPUT_H - 1 - LINE_H;
    assert_eq!(canvas.get(0, y0), RULE);
    assert_eq!(canvas.get(239, y0), RULE);
    assert_eq!(canvas.get(0, y0 + 1), PANEL);
    // The selected row's marker is drawn somewhere on its line (glyph
    // coverage blends, so the ink is not necessarily the exact TEAL value).
    assert!(
        (0..240).any(|x| (y0 + 1..y0 + 1 + LINE_H).any(|y| canvas.get(x, y) != PANEL)),
        "the selected candidate is drawn"
    );
    // Nothing was painted outside the 240x135 canvas; `get` is the bound.
    assert_eq!(canvas.width(), 240);
    assert_eq!(canvas.height(), 135);
}
