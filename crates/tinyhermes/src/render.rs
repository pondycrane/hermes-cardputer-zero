//! The panel: line composition and drawing — `zeroagent`'s `block_lines`,
//! `lines`, `picker_lines` and `render`, ported over
//! [`tinyhermes_panel`]'s layout primitives and faces (issue #10, P4).
//!
//! The projection is the same one the Python client draws: a top bar with
//! the session identity and the context counter, a body of transcript rows
//! (each block kind with its own mark, colour and font), the resume picker
//! over the body, and the input strip with the caret and the hint.

use tinyhermes_core::app::{App, State, PICKER_ROWS};
use tinyhermes_core::blocks::{Kind, ToolStatus, MAX_SCROLL, THOUGHT_LINES};
use tinyhermes_core::transcript::{project, summarize, Row, RunState};
use tinyhermes_panel::canvas::Canvas;
use tinyhermes_panel::font::{FontStore, BOLD_PX, MONO_PX, PROSE_PX, SMALL_PX, TINY_PX};
use tinyhermes_panel::layout::{fit, short, wrap};
use tinyhermes_panel::metrics::Metrics;
use tinyhermes_panel::theme::*;
use tinyhermes_panel::{PANEL_H, PANEL_W};

/// One composed row: text, colour, face. Drawn top-down at [`LINE_H`] pitch.
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub color: u16,
    pub face: Role,
}

/// Which face a row draws with (zeroagent's F_PROSE/F_MONO/F_BOLD/F_SMALL).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Prose,
    Mono,
    Bold,
    Small,
    Tiny,
}

/// The one screen row cap the body shows (`MAX_LINES`).
pub const MAX_LINES: usize = 10;

/// The tool row's mark and colour by status (`zeroagent`'s maps).
fn tool_mark(status: Option<&ToolStatus>) -> &'static str {
    match status {
        Some(ToolStatus::Generating) => "◌",
        Some(ToolStatus::Running) => "◐",
        Some(ToolStatus::Done) => "●",
        Some(ToolStatus::Failed) => "✗",
        _ => "○",
    }
}

fn tool_color(status: Option<&ToolStatus>) -> u16 {
    match status {
        Some(ToolStatus::Done) => GREEN,
        Some(ToolStatus::Failed) => RED,
        _ => AMBER,
    }
}

/// `zeroagent`'s `block_lines` for one block.
pub fn block_lines<'a, M1, M2, M3, M4, M5>(
    b: &tinyhermes_core::blocks::Block,
    app: &App,
    prose: &'a M1,
    mono: &'a M2,
    small: &'a M3,
    tiny: &'a M4,
    _bold: &'a M5,
    text_w: i32,
) -> Vec<Line>
where
    M1: Metrics,
    M2: Metrics,
    M3: Metrics,
    M4: Metrics,
    M5: Metrics,
{
    let mut out = Vec::new();
    let text = b.text();
    match b.kind {
        Kind::User | Kind::Agent | Kind::Thought if text.trim().is_empty() => {
            // nothing to draw; don't emit a blank row
        }
        Kind::User => {
            let l = text.trim();
            for (i, w) in wrap(l, prose, text_w - 14).into_iter().enumerate() {
                out.push(Line {
                    text: format!("{}{}", if i == 0 { "› " } else { "  " }, w),
                    color: TEAL,
                    face: Role::Prose,
                });
            }
        }
        Kind::Agent => {
            for w in wrap(text.trim(), prose, text_w) {
                out.push(Line { text: w, color: FG, face: Role::Prose });
            }
        }
        Kind::Thought => {
            let body = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut tl = wrap(&body, small, text_w - 10);
            if tl.len() > THOUGHT_LINES {
                tl.truncate(THOUGHT_LINES);
                let last = tl.pop().unwrap_or_default();
                tl.push(fit(&format!("{last} …"), small, text_w - 10));
            }
            for (i, l) in tl.into_iter().enumerate() {
                out.push(Line {
                    text: format!("{}{}", if i == 0 { "~ " } else { "  " }, l),
                    color: THOUGHT,
                    face: Role::Small,
                });
            }
        }
        Kind::Tool => {
            let mark = tool_mark(b.status.as_ref());
            let col = tool_color(b.status.as_ref());
            let ctx = if b.context.is_empty() {
                if b.name.is_empty() { "tool".to_owned() } else { b.name.clone() }
            } else {
                b.context.clone()
            };
            out.push(Line {
                text: format!("{mark} {}", fit(&ctx, mono, text_w - 12)),
                color: col,
                face: Role::Mono,
            });
            if !b.result.is_empty() {
                // Verbose keeps one row per tool: the result is fitted, not
                // wrapped, so a long result cannot reintroduce the dump
                // (issue #21 §4.2).
                let r = b.result.split_whitespace().collect::<Vec<_>>().join(" ");
                out.push(Line {
                    text: format!("  {}", fit(&r, tiny, text_w - 14)),
                    color: DIM,
                    face: Role::Tiny,
                });
            }
        }
        Kind::Req => {
            out.push(Line {
                text: if b.approval { "⚑ approve".to_owned() } else { "⚑ clarify".to_owned() },
                color: AMBER,
                face: Role::Small,
            });
            for l in wrap(&b.context, small, text_w - 10) {
                out.push(Line { text: format!("  {l}"), color: FG, face: Role::Small });
            }
            if !b.choices.is_empty() {
                let sel = match &app.pending {
                    Some(p) if p.key == b.name => app.pick as i64,
                    _ => -1,
                };
                let parts: Vec<String> = b
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        format!("[{}]{}{}", i + 1, c, if i as i64 == sel { "*" } else { "" })
                    })
                    .collect();
                let joined = parts.join(" ");
                out.push(Line {
                    text: fit(&joined, tiny, text_w),
                    color: if sel >= 0 { TEAL } else { DIM },
                    face: Role::Tiny,
                });
            }
            if !b.result.is_empty() {
                out.push(Line {
                    text: format!("  → {}", b.result),
                    color: GREEN,
                    face: Role::Tiny,
                });
            }
        }
        Kind::Sys => {
            out.push(Line {
                text: fit(&text, small, text_w),
                color: DIM,
                face: Role::Small,
            });
        }
        Kind::Err => {
            for l in wrap(&format!("! {text}"), small, text_w) {
                out.push(Line { text: l, color: RED, face: Role::Small });
            }
        }
    }
    out
}

/// Every transcript row, in order (`zeroagent`'s `lines`, projected for the
/// quiet/verbose toggle — issue #21).
pub fn lines(app: &App, fonts: &FontStore, text_w: i32) -> Vec<Line> {
    let prose = fonts.prose.px(PROSE_PX);
    let mono = fonts.mono.px(MONO_PX);
    let small = fonts.small.px(SMALL_PX);
    let tiny = fonts.tiny.px(TINY_PX);
    let mut out = Vec::new();
    for row in project(&app.blocks, app.verbose) {
        match row {
            Row::Block(i) => {
                out.extend(block_lines(&app.blocks[i], app, &prose, &mono, &small, &tiny, &prose, text_w));
            }
            Row::ToolRun { start, end } => {
                let s = summarize(&app.blocks, start, end);
                let color = match s.state {
                    RunState::Running => AMBER,
                    RunState::Done => GREEN,
                    RunState::Failed => RED,
                };
                out.push(Line {
                    text: format!("{} {}", s.mark(), fit(&s.label, &mono, text_w - 12)),
                    color,
                    face: Role::Mono,
                });
            }
        }
    }
    // A reasoning-only phase (or a transcript of empty rows) must not leave
    // the body blank: fall back to a note row (issue #21 §4.3).
    if out.is_empty() && !app.blocks.is_empty() {
        out.push(Line {
            text: "working…".to_owned(),
            color: DIM,
            face: Role::Small,
        });
    }
    out
}

/// The resume picker's rows (`zeroagent`'s `picker_lines`): numbered
/// titles with message counts, one body line left for the page hint.
pub fn picker_lines(app: &App, fonts: &FontStore, text_w: i32) -> Vec<Line> {
    let small = fonts.small.px(SMALL_PX);
    let rows = app.picker_rows();
    let page = app.picker_page;
    let mut out = Vec::new();
    for (i, (_, title, count)) in rows.iter().enumerate().skip(page).take(PICKER_ROWS) {
        let label = format!(
            "{}. {} · {} msgs",
            i - page + 1,
            fit(title, &small, text_w - 90),
            count
        );
        // `i` is the absolute row index (the skip already applied the page),
        // and `pick` is absolute too — the highlight follows the row across
        // pages.
        out.push(Line {
            text: label,
            color: if i == app.pick { TEAL } else { FG },
            face: Role::Small,
        });
    }
    if rows.len() > PICKER_ROWS {
        let pages = rows.len().div_ceil(PICKER_ROWS);
        out.push(Line {
            text: format!(
                "↑/↓ page {}/{} · {} sessions",
                page / PICKER_ROWS + 1,
                pages,
                rows.len()
            ),
            color: DIM,
            face: Role::Small,
        });
    }
    out
}

/// The slash completion menu's rows (issue #27): candidates in command-table
/// order, the selected one marked and teal. `text_w` is the row width the
/// caller can give the menu, so a narrow panel fits instead of overflowing.
pub fn menu_lines(app: &App, fonts: &FontStore, text_w: i32) -> Vec<Line> {
    let small = fonts.small.px(SMALL_PX);
    let Some(menu) = &app.menu else {
        return Vec::new();
    };
    menu.candidates
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let selected = i == menu.selected;
            Line {
                text: fit(
                    &format!("{}{name}", if selected { "› " } else { "  " }),
                    &small,
                    text_w,
                ),
                color: if selected { TEAL } else { FG },
                face: Role::Small,
            }
        })
        .collect()
}

/// The input strip's hint: the picker's keys, the dead screen's setup key,
/// or the normal prompt — each carrying the transcript's Tab toggle from
/// issue #21 (`tab: details` while quiet, `tab: quiet` while verbose).
fn input_hint(app: &App) -> &'static str {
    if app.pending.is_some() || app.picker.is_some() {
        if app.verbose {
            "pick 1-9, Enter · tab: quiet"
        } else {
            "pick 1-9, Enter · tab: details"
        }
    } else if app.state == State::Dead {
        // The dead screen's `s` opens the wizard (§3.2.1).
        "s: setup"
    } else if app.verbose {
        "ask hermes… · tab: quiet"
    } else {
        "ask hermes… · tab: details"
    }
}

/// Rows scrolled up from the bottom, out of the bounded scrollback; the top
/// bar draws it as `↑ offset/bounded_scrollback`. The indicator only exists
/// while there is history above the viewport.
pub fn scroll_indicator(app: &App, nlines: usize) -> Option<String> {
    let max_pos = nlines.saturating_sub(MAX_LINES);
    let max_scroll = max_pos.min(MAX_SCROLL);
    let scrolled = max_pos.saturating_sub(app.anchor.min(max_pos));
    (scrolled > 0).then(|| format!("↑ {scrolled}/{max_scroll}"))
}

/// The whole frame: top bar, body (picker over transcript when open), the
/// scroll indicator, the input strip. `now_ms` is a 2 Hz blink tick source
/// (Python's `int(time.time() * 2) % 2`).
pub fn draw(
    canvas: &mut Canvas,
    app: &App,
    fonts: &FontStore,
    lines: &[Line],
    blink: bool,
    pulse: bool,
) {
    let (w, h) = (PANEL_W, PANEL_H);
    canvas.fill_rect(0, 0, w - 1, h - 1, BG);

    // ── top bar ────────────────────────────────────────────────────────
    canvas.fill_rect(0, 0, w - 1, TOP_H - 1, PANEL);
    let dot = match app.state {
        State::Starting => AMBER,
        State::Idle => TEAL,
        State::Working | State::Ask | State::Pick => AMBER,
        State::Dead => RED,
    };
    if pulse {
        // an outlined dot while the state is live and the phase blinks
        canvas.fill_ellipse(3, 5, 8, 10, dot);
        canvas.fill_ellipse(4, 6, 7, 9, PANEL);
    } else {
        canvas.fill_ellipse(3, 5, 8, 10, dot);
    }
    let bold = fonts.bold.px(BOLD_PX);
    let tiny = fonts.tiny.px(TINY_PX);
    canvas.draw_text(11, 1, "hermes", &bold, TEAL);
    let mut mx = 11 + bold.width("hermes") as i32 + 6;
    if !app.session_marker.is_empty() {
        canvas.draw_text(mx, 2, &app.session_marker, &tiny, TEAL);
        mx += tiny.width(&app.session_marker) as i32 + 6;
    }
    let mut right = match app.state {
        State::Starting => "…",
        State::Idle => "ready",
        State::Working => "working",
        State::Ask => "answer?",
        State::Pick => "resume?",
        State::Dead => "offline",
    }
    .to_owned();
    if app.ctx != 0 {
        right = format!("{} · {}", short(app.ctx), right);
    }
    let rw = tiny.width(&right) as i32;
    let ind = scroll_indicator(app, lines.len());
    let ind_w = ind.as_ref().map_or(0, |s| tiny.width(s) as i32 + 8);
    let model = app.model.rsplit('/').next().unwrap_or_default().to_owned();
    let model_w = (w - mx - rw - ind_w - 10).max(0);
    canvas.draw_text(mx, 2, &fit(&model, &tiny, model_w), &tiny, DIM);
    let right_col = match app.state {
        State::Idle => TEAL,
        State::Working | State::Ask | State::Pick => AMBER,
        _ => RED,
    };
    canvas.draw_text(w - rw - 3, 2, &right, &tiny, right_col);
    canvas.hline(0, w - 1, TOP_H, RULE);
    if let Some(ind) = ind {
        canvas.draw_text(w - rw - ind_w + 2, 2, &ind, &tiny, AMBER);
    }

    // ── body ───────────────────────────────────────────────────────────
    // `anchor` is the first visible absolute row; while scrolled up it does
    // not move as rows arrive (issue #21 §4.4). Clamp in case the renderer's
    // line count shrank under it.
    let start = app.anchor.min(lines.len());
    let end = (start + MAX_LINES).min(lines.len());
    let prose = fonts.prose.px(PROSE_PX);
    let mono = fonts.mono.px(MONO_PX);
    let small = fonts.small.px(SMALL_PX);
    let mut y = BODY_Y;
    for line in lines.iter().take(end).skip(start) {
        let face = match line.face {
            Role::Prose => &prose,
            Role::Mono => &mono,
            Role::Small => &small,
            Role::Tiny => &tiny,
            Role::Bold => &bold,
        };
        canvas.draw_text(PAD_X, y, &line.text, face, line.color);
        y += LINE_H;
    }

    // ── slash completion menu (issue #27) ─────────────────────────────
    // The menu sits above the input strip, over the body's bottom rows. Its
    // width follows the canvas, not the nominal panel: on a 240-wide display
    // the rows are fitted to 240 rather than clipped at the right edge.
    if app.menu.is_some() {
        let cw = canvas.width() as i32;
        let ch = canvas.height() as i32;
        let rows = menu_lines(app, fonts, cw - PAD_X * 2);
        let avail = ((ch - INPUT_H - 1 - BODY_Y) / LINE_H).max(1) as usize;
        let shown = rows.len().min(avail);
        let menu_h = shown as i32 * LINE_H;
        let y0 = (ch - INPUT_H - 1 - menu_h).max(BODY_Y);
        let y1 = ch - INPUT_H - 2;
        canvas.fill_rect(0, y0, cw - 1, y1, PANEL);
        canvas.hline(0, cw - 1, y0, RULE);
        for (i, line) in rows.iter().take(shown).enumerate() {
            canvas.draw_text(PAD_X, y0 + 1 + i as i32 * LINE_H, &line.text, &small, line.color);
        }
    }

    // ── input strip ────────────────────────────────────────────────────
    canvas.hline(0, w - 1, h - INPUT_H - 1, RULE);
    canvas.fill_rect(0, h - INPUT_H, w - 1, h - 1, PANEL);
    canvas.draw_text(PAD_X, h - INPUT_H + 1, "›", &bold, TEAL);
    let x0 = PAD_X + 12;
    let mut shown = app.input.clone();
    let limit = w - x0 - 8;
    while !shown.is_empty() && prose.width(&shown) as i32 > limit {
        shown.remove(0);
    }
    canvas.draw_text(x0, h - INPUT_H + 1, &shown, &prose, FG);
    let cx = x0 + prose.width(&shown) as i32;
    if blink {
        canvas.fill_rect(cx + 1, h - INPUT_H + 2, cx + 3, h - 4, TEAL);
    }
    if app.input.is_empty() {
        let hint = input_hint(app);
        canvas.draw_text(x0 + 5, h - INPUT_H + 1, hint, &prose, DIM);
    }
}

#[cfg(test)]
mod tests;
