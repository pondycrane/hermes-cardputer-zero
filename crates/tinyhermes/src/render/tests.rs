//! The renderer's host-side checks: row shapes against the same inputs the
//! Python client's `block_lines` would see, and the geometry coupling the
//! core model and the panel share.

use super::*;
use std::path::PathBuf;
use tinyhermes_panel::theme;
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
    };
    a
}

#[test]
fn block_lines_shapes_match_zeroagent() {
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
            "● grep -rn sym",
            "  no matches",
            "✗ uname -m",
            "◌ tool",
            "resuming last session",
            "! gateway not ready",
        ],
        "{texts:?}"
    );
    // colours: user teal, agent bright, done green, failed RED, gen amber,
    // note dim, error red
    let cols: Vec<u16> = ls.iter().map(|l| l.color).collect();
    assert_eq!(
        cols,
        vec![TEAL, FG, GREEN, DIM, RED, AMBER, DIM, RED],
        "failed tools render in RED (issue #10, P4)"
    );
}

#[test]
fn thought_is_capped_and_dimmed() {
    let fonts = FontStore::load();
    let mut a = app();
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
    assert_eq!(ls.len(), PICKER_ROWS + 1, "9 rows + the page hint");
    assert!(ls[0].text.starts_with("1. t0 · 0 msgs"), "{:?}", ls[0].text);
    assert!(ls[8].text.starts_with("9. t8 · 8 msgs"));
    assert!(ls[9].text.contains("page 1/2 · 12 sessions"), "{:?}", ls[9].text);
    assert_eq!(ls[0].color, TEAL, "row 0 is picked");
    a.picker_page = PICKER_ROWS;
    a.pick = PICKER_ROWS;
    let ls = picker_lines(&a, &fonts, theme::TEXT_W);
    assert_eq!(ls.len(), 4, "the last page has 3 rows + the hint");
    assert!(ls[0].text.starts_with("1. t9 · 9 msgs"), "{:?}", ls[0].text);
    assert_eq!(ls[0].color, TEAL, "the highlight follows the pick to page 2");
    assert!(ls[1].color == FG, "unpicked rows stay bright");
    assert!(ls[3].text.contains("page 2/2"), "{:?}", ls[3].text);
}

#[test]
fn core_and_panel_geometry_agree() {
    // the model clamps scroll against core's MAX_LINES; the panel draws
    // panel's. They are the same number or the two halves disagree.
    assert_eq!(tinyhermes_core::app::MAX_LINES, MAX_LINES);
    assert_eq!(tinyhermes_core::app::PICKER_ROWS, PICKER_ROWS);
    assert_eq!(tinyhermes_core::blocks::MAX_BLOCKS, 240);
    assert_eq!(tinyhermes_core::blocks::MAX_SCROLL, 200);
}

#[test]
fn the_dead_screen_offers_the_setup_key() {
    let mut a = app();
    a.state = State::Dead;
    assert_eq!(input_hint(&a), "s: setup");
    a.state = State::Idle;
    assert_eq!(input_hint(&a), "ask hermes…");
    a.picker = Some(Vec::new());
    assert_eq!(input_hint(&a), "pick 1-9, Enter");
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
    a.nlines = 0;
    let ls = lines(&a, &fonts, theme::TEXT_W);
    a.nlines = ls.len();
    let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, BG);
    draw(&mut canvas, &a, &fonts, &ls, true, true);
    // the top bar and input strip are painted
    assert_eq!(canvas.get(0, 0), PANEL);
    assert_eq!(canvas.get(0, PANEL_H - 1), PANEL);
    assert_eq!(canvas.get(0, TOP_H), RULE);
    assert_eq!(canvas.get(0, PANEL_H - INPUT_H - 1), RULE);
}
