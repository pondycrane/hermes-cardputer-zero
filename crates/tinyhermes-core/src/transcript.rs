//! The transcript projection: blocks → the rows the panel draws (issue #21).
//!
//! The default (quiet) view shows the conversation, not the trace. A run of
//! consecutive tool calls collapses to one summary row; reasoning rows are
//! hidden. The verbose view (Tab) draws every block: the tool rows with their
//! one fitted result line, and the reasoning rows.
//!
//! The projection is pure over [`Block`]s so the host-side tests can pin the
//! row sequence without a panel, and the renderer only has to turn a row into
//! a [`Line`].

use crate::blocks::{Block, Kind, ToolStatus};

/// One row of the projected transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Draw block `index` as it is.
    Block(usize),
    /// Draw one summary row for the tool blocks in `[start, end)`.
    ToolRun { start: usize, end: usize },
}

/// The state a tool run settles in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Running,
    Done,
    Failed,
}

/// What one tool run's summary row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolSummary {
    pub state: RunState,
    /// Calls in the run.
    pub count: usize,
    /// Calls that completed with a failure signal.
    pub failed: usize,
    /// Text after the mark (`● 3 tools · ✓`, `✗ terminal · failed`, …).
    pub label: String,
}

impl ToolSummary {
    /// The leading glyph (`zeroagent`'s tool marks).
    pub fn mark(&self) -> &'static str {
        match self.state {
            RunState::Running => "◐",
            RunState::Done => "●",
            RunState::Failed => "✗",
        }
    }

    /// The whole row text.
    pub fn text(&self) -> String {
        format!("{} {}", self.mark(), self.label)
    }
}

/// Project the blocks into rows. `verbose` is the Tab details toggle: when
/// true every block is its own row; when false reasoning is hidden and each
/// run of consecutive tool calls is one [`Row::ToolRun`].
pub fn project(blocks: &[Block], verbose: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut run: Option<(u64, usize, usize)> = None;
    for (i, b) in blocks.iter().enumerate() {
        match b.kind {
            Kind::Tool => {
                if verbose {
                    rows.push(Row::Block(i));
                    continue;
                }
                match run {
                    Some((id, start, _)) if id == b.run => {
                        run = Some((id, start, i + 1));
                    }
                    Some((_, start, end)) => {
                        rows.push(Row::ToolRun { start, end });
                        run = Some((b.run, i, i + 1));
                    }
                    None => run = Some((b.run, i, i + 1)),
                }
            }
            Kind::Thought => {
                if verbose {
                    rows.push(Row::Block(i));
                }
                // Quiet hides reasoning and does not close a tool run: a
                // thought between two calls is still one visible run.
            }
            Kind::User | Kind::Agent => {
                if b.is_empty_text() {
                    continue;
                }
                flush(&mut rows, &mut run);
                rows.push(Row::Block(i));
            }
            Kind::Sys | Kind::Err | Kind::Req => {
                flush(&mut rows, &mut run);
                rows.push(Row::Block(i));
            }
        }
    }
    flush(&mut rows, &mut run);
    rows
}

fn flush(rows: &mut Vec<Row>, run: &mut Option<(u64, usize, usize)>) {
    if let Some((_, start, end)) = run.take() {
        rows.push(Row::ToolRun { start, end });
    }
}

/// Summarize the tool blocks in `[start, end)`: running wins over failed
/// (a run still in flight is not settled), failed wins over done. Non-tool
/// blocks in the range (a thought between two calls) are skipped, so a
/// settled run is not made to look running by its reasoning.
pub fn summarize(blocks: &[Block], start: usize, end: usize) -> ToolSummary {
    let mut count = 0;
    let mut failed = 0;
    let mut running = false;
    let mut name = String::new();
    for b in &blocks[start.min(blocks.len())..end.min(blocks.len())] {
        if b.kind != Kind::Tool {
            continue;
        }
        count += 1;
        match b.status {
            Some(ToolStatus::Failed) => failed += 1,
            Some(ToolStatus::Done) => {}
            _ => running = true, // Generating / Running / a row with no status
        }
        if name.is_empty() {
            name = if b.name.is_empty() { "tool".to_owned() } else { b.name.clone() };
        }
    }
    let state = if running {
        RunState::Running
    } else if failed > 0 {
        RunState::Failed
    } else {
        RunState::Done
    };
    let label = if count <= 1 {
        let name = if name.is_empty() { "tool" } else { name.as_str() };
        match state {
            RunState::Running => format!("{name}…"),
            RunState::Done => name.to_owned(),
            RunState::Failed => format!("{name} · failed"),
        }
    } else {
        match state {
            RunState::Running => format!("{count} tools…"),
            RunState::Done => format!("{count} tools · ✓"),
            RunState::Failed => format!("{count} tools · {failed} failed"),
        }
    };
    ToolSummary { state, count, failed, label }
}

#[cfg(test)]
mod tests;
