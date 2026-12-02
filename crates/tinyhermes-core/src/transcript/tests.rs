//! The projection's host-side checks: quiet collapses a run and hides
//! reasoning, verbose keeps every row, and the summary text is the one the
//! panel draws (issue #21).

use super::*;
use crate::blocks::{Block, Kind, ToolStatus};

fn user(text: &str) -> Block {
    let mut b = Block::new(Kind::User);
    b.set_text(text);
    b
}

fn agent(text: &str) -> Block {
    let mut b = Block::new(Kind::Agent);
    b.set_text(text);
    b
}

fn thought(text: &str) -> Block {
    let mut b = Block::new(Kind::Thought);
    b.set_text(text);
    b
}

fn tool(run: u64, name: &str, status: ToolStatus) -> Block {
    let mut b = Block::new(Kind::Tool);
    b.run = run;
    b.name = name.to_owned();
    b.context = name.to_owned();
    b.status = Some(status);
    b
}

fn note(text: &str) -> Block {
    let mut b = Block::new(Kind::Sys);
    b.set_text(text);
    b
}

#[test]
fn quiet_collapses_a_run_and_hides_reasoning() {
    let blocks = vec![
        user("why is sym empty?"),
        thought("the keymap parser missed it"),
        tool(1, "grep", ToolStatus::Done),
        tool(1, "terminal", ToolStatus::Done),
        tool(1, "terminal", ToolStatus::Failed),
        agent("the keymap parser missed it"),
    ];
    assert_eq!(
        project(&blocks, false),
        vec![
            Row::Block(0),
            Row::ToolRun { start: 2, end: 5 },
            Row::Block(5),
        ]
    );
    let s = summarize(&blocks, 2, 5);
    assert_eq!(s.state, RunState::Failed);
    assert_eq!(s.count, 3);
    assert_eq!(s.failed, 1);
    assert_eq!(s.text(), "✗ 3 tools · 1 failed");
}

#[test]
fn quiet_run_is_closed_by_a_note_and_by_a_new_turn() {
    // A note breaks the visible run; the projection starts a fresh one.
    let blocks = vec![
        tool(1, "terminal", ToolStatus::Done),
        tool(1, "terminal", ToolStatus::Done),
        note("resuming"),
        tool(1, "terminal", ToolStatus::Done),
    ];
    assert_eq!(
        project(&blocks, false),
        vec![
            Row::ToolRun { start: 0, end: 2 },
            Row::Block(2),
            Row::ToolRun { start: 3, end: 4 },
        ]
    );
    // A turn boundary is a new run id, even without a note between.
    let blocks = vec![
        tool(1, "terminal", ToolStatus::Done),
        tool(2, "terminal", ToolStatus::Done),
    ];
    assert_eq!(
        project(&blocks, false),
        vec![
            Row::ToolRun { start: 0, end: 1 },
            Row::ToolRun { start: 1, end: 2 },
        ]
    );
}

#[test]
fn quiet_thought_does_not_close_a_run() {
    let blocks = vec![
        tool(1, "grep", ToolStatus::Done),
        thought("looking"),
        tool(1, "terminal", ToolStatus::Done),
    ];
    assert_eq!(project(&blocks, false), vec![Row::ToolRun { start: 0, end: 3 }]);
}

#[test]
fn a_thought_between_tools_does_not_make_a_settled_run_look_running() {
    let blocks = vec![
        tool(1, "grep", ToolStatus::Done),
        thought("looking"),
        tool(1, "terminal", ToolStatus::Done),
    ];
    let s = summarize(&blocks, 0, 3);
    assert_eq!(s.state, RunState::Done);
    assert_eq!(s.count, 2);
    assert_eq!(s.text(), "● 2 tools · ✓");
}

#[test]
fn quiet_skips_empty_prose_and_notes_are_visible() {
    let blocks = vec![
        user("prompt"),
        agent(""),
        note("one note"),
        tool(1, "terminal", ToolStatus::Done),
    ];
    assert_eq!(
        project(&blocks, false),
        vec![
            Row::Block(0),
            Row::Block(2),
            Row::ToolRun { start: 3, end: 4 },
        ]
    );
}

#[test]
fn verbose_draws_every_block() {
    let blocks = vec![
        user("prompt"),
        thought("reasoning"),
        tool(1, "grep", ToolStatus::Done),
        tool(1, "terminal", ToolStatus::Failed),
        agent("answer"),
    ];
    assert_eq!(
        project(&blocks, true),
        vec![
            Row::Block(0),
            Row::Block(1),
            Row::Block(2),
            Row::Block(3),
            Row::Block(4),
        ]
    );
}

#[test]
fn summaries_say_what_the_run_did() {
    let done = vec![tool(1, "grep", ToolStatus::Done)];
    let failed = vec![tool(1, "grep", ToolStatus::Failed)];
    let generating = vec![tool(1, "grep", ToolStatus::Generating)];
    let running = vec![tool(1, "grep", ToolStatus::Running)];
    let unnamed = vec![tool(1, "", ToolStatus::Done)];

    assert_eq!(summarize(&done, 0, 1).text(), "● grep");
    assert_eq!(summarize(&failed, 0, 1).text(), "✗ grep · failed");
    assert_eq!(summarize(&generating, 0, 1).text(), "◐ grep…");
    assert_eq!(summarize(&running, 0, 1).text(), "◐ grep…");
    assert_eq!(summarize(&unnamed, 0, 1).text(), "● tool");

    let three_done = vec![
        tool(1, "grep", ToolStatus::Done),
        tool(1, "terminal", ToolStatus::Done),
        tool(1, "read", ToolStatus::Done),
    ];
    assert_eq!(summarize(&three_done, 0, 3).text(), "● 3 tools · ✓");

    let mixed = vec![
        tool(1, "grep", ToolStatus::Done),
        tool(1, "terminal", ToolStatus::Failed),
        tool(1, "read", ToolStatus::Done),
    ];
    assert_eq!(summarize(&mixed, 0, 3).text(), "✗ 3 tools · 1 failed");

    let in_flight = vec![
        tool(1, "grep", ToolStatus::Done),
        tool(1, "terminal", ToolStatus::Running),
        tool(1, "read", ToolStatus::Failed),
    ];
    assert_eq!(summarize(&in_flight, 0, 3).text(), "◐ 3 tools…");
}

#[test]
fn an_empty_transcript_projects_to_no_rows() {
    assert!(project(&[], false).is_empty());
    assert!(project(&[], true).is_empty());
    // Only reasoning: quiet hides it all, which the renderer turns into its
    // fallback note row rather than a blank body.
    assert!(project(&[thought("only reasoning")], false).is_empty());
    assert_eq!(project(&[thought("only reasoning")], true), vec![Row::Block(0)]);
}

#[test]
fn the_issue_fixture_projects_to_the_conversation() {
    // Prompt, reasoning, three tool calls (one with a four-line result), a
    // two-line answer — the DoD's live-turn fixture.
    let blocks = vec![
        user("find why sym is empty"),
        thought("the parser missed the sym row"),
        tool(1, "grep", ToolStatus::Done),
        tool(1, "terminal", ToolStatus::Done),
        tool(1, "read", ToolStatus::Failed),
        agent("the keymap parser missed it. I fixed the row."),
    ];
    let rows = project(&blocks, false);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[0], Row::Block(0));
    assert_eq!(rows[1], Row::ToolRun { start: 2, end: 5 });
    assert_eq!(rows[2], Row::Block(5));
    assert_eq!(summarize(&blocks, 2, 5).text(), "✗ 3 tools · 1 failed");
}
