//! The P1 demo target: a transcript-sized block of mixed Latin/CJK text
//! rendered through `tinyhermes-panel`'s layout, canvas and dirty-row
//! `Screen`, on the device's own panel. This is the exit-criterion evidence
//! for phase P1 (issue #10): the same layout the Python client produces,
//! with the frame time printed per phase.
//!
//! The run: stop APPLaunch (it owns the panel), run `panel-demo`, capture
//! `/dev/fb0` with `dd`, restore APPLaunch. The capture lands in
//! `docs/p1/`. Frames 2+ change a few rows only, so the flush stats show
//! the dirty-row flush doing its job (the Python client rewrites all 170
//! rows every frame).

use std::time::Instant;

use tinyhermes_panel::canvas::Canvas;
use tinyhermes_panel::font::{BOLD_PX, MONO_PX, PROSE_PX, SMALL_PX, TINY_PX, FontStore};
use tinyhermes_panel::layout::{fit, wrap};
use tinyhermes_panel::metrics::Metrics;
use tinyhermes_panel::screen::Screen;
use tinyhermes_panel::theme::*;

/// One laid-out row: text, colour, face, px size.
type Row = (String, u16, usize);

/// The rows zeroagent's `block_lines` would produce for a transcript block.
fn transcript_rows(fonts: &FontStore) -> Vec<Row> {
    let prose = fonts.prose.px(PROSE_PX);
    let mono = fonts.mono.px(MONO_PX);
    let small = fonts.small.px(SMALL_PX);
    let mut rows: Vec<Row> = Vec::new();

    // user line: TEAL prose with the `› ` mark
    for (i, l) in wrap("why is the panel path fast on this device?", &prose, TEXT_W - 14)
        .into_iter()
        .enumerate()
    {
        rows.push((
            format!("{}{l}", if i == 0 { "› " } else { "  " }),
            TEAL, 0,
        ));
    }

    // a finished tool row: GREEN mono mark + context, tiny dim result
    rows.push(("● uname -m".to_owned(), GREEN, 1));
    rows.push(("  aarch64".to_owned(), DIM, 4));

    // thinking rows: dim small, capped
    rows.push((
        "~ 采样到的事件流先落成 transcript 块，再按 14px 行距重排".to_owned(),
        THOUGHT, 3,
    ));

    // answer prose: wraps at full width; the long URL hard-breaks
    let answer = "The Python client spends 41.9 ms per frame; the panel layer is the part under 5 ms. Same wrap points as zeroagent: https://example.com/very/long/path/that/wraps/around?q=1#anchor — measured, not estimated.";
    for l in wrap(answer, &prose, TEXT_W) {
        rows.push((l, FG, 0));
    }

    // CJK mixed line, wrapped exactly as the Python client wraps it
    for l in wrap(
        "中文文本按行宽折行，mixed with Latin words, exactly like the Python client does it.",
        &prose,
        TEXT_W,
    ) {
        rows.push((l, FG, 0));
    }

    // a sys note and a failed tool, to show the palette roles
    rows.push((fit("gateway reconnected", &small, TEXT_W), DIM, 3));
    rows.push(("✗ make -j8".to_owned(), RED, 1));
    rows.push(("  exit code 2".to_owned(), DIM, 4));
    rows
}

fn render_frame(
    canvas: &mut Canvas,
    fonts: &FontStore,
    rows: &[Row],
    caret_on: bool,
    tool_done: bool,
) {
    let prose = fonts.prose.px(PROSE_PX);
    let bold = fonts.bold.px(BOLD_PX);
    let mono = fonts.mono.px(MONO_PX);
    let small = fonts.small.px(SMALL_PX);
    let tiny = fonts.tiny.px(TINY_PX);

    // page + status bar, as zeroagent's render()
    canvas.fill_rect(0, 0, 319, 169, BG);
    canvas.fill_rect(0, 0, 319, TOP_H - 1, PANEL);
    canvas.fill_rect(3, 5, 8, 10, AMBER); // working dot (filled)
    canvas.draw_text(11, 1, "hermes", &bold, TEAL);
    let marker_w = tiny.width("14k · working");
    let mx = 11.0 + bold.width("hermes") + 6.0;
    canvas.draw_text(mx as i32, 2, "· demo", &tiny, TEAL);
    canvas.draw_text((319.0 - marker_w - 3.0) as i32, 2, "14k · working", &tiny, AMBER);
    canvas.hline(0, 319, TOP_H, RULE);

    // transcript body: MAX_LINES rows at 14px pitch
    let mut y = BODY_Y;
    for (text, color, face) in rows
        .iter()
        .take(MAX_LINES as usize)
    {
        let face = match face {
            0 => &prose,
            1 => &mono,
            3 => &small,
            4 => &tiny,
            _ => &small,
        };
        canvas.draw_text(PAD_X, y, text, face, *color);
        y += LINE_H;
    }

    // input strip
    canvas.hline(0, 319, 169 - INPUT_H - 1, RULE);
    canvas.fill_rect(0, 169 - INPUT_H, 319, 169, PANEL);
    canvas.draw_text(PAD_X, 169 - INPUT_H + 1, "›", &bold, TEAL);
    let shown = "ask hermes…";
    canvas.draw_text(PAD_X + 12, 169 - INPUT_H + 1, shown, &prose, DIM);
    if caret_on {
        let cx = PAD_X + 12 + 12;
        canvas.fill_rect(cx + 1, 169 - INPUT_H + 2, cx + 3, 169 - 4, TEAL);
    }
    if !tool_done {
        canvas.draw_text(PAD_X, BODY_Y + 4 * LINE_H, "…", &small, AMBER);
    }
}

fn main() {
    let fonts = FontStore::load();
    for n in &fonts.notes {
        eprintln!("font: {n}");
    }
    let mut screen = Screen::open().expect("open the panel (stop APPLaunch first)");
    let mut canvas = Canvas::new(320, 170);

    // Frame 1: everything dirty on the first flush — one full-frame pwrite.
    let rows = transcript_rows(&fonts);
    let t = Instant::now();
    render_frame(&mut canvas, &fonts, &rows, true, true);
    let render_us = t.elapsed().as_secs_f64() * 1e6;
    let t = Instant::now();
    let stats = screen.show_all(&canvas).expect("first flush");
    let flush_us = t.elapsed().as_secs_f64() * 1e6;
    eprintln!(
        "frame1 render_us={render_us:.0} flush_us={flush_us:.0} rows={} bytes={} writes={}",
        stats.rows, stats.bytes, stats.writes
    );

    // Frame 2: caret off, one row's colour changes — dirty rows only.
    std::thread::sleep(std::time::Duration::from_millis(120));
    let t = Instant::now();
    render_frame(&mut canvas, &fonts, &rows, false, true);
    let render_us = t.elapsed().as_secs_f64() * 1e6;
    let t = Instant::now();
    let stats = screen.show(&canvas).expect("second flush");
    let flush_us = t.elapsed().as_secs_f64() * 1e6;
    eprintln!(
        "frame2 render_us={render_us:.0} flush_us={flush_us:.0} rows={} bytes={} writes={}",
        stats.rows, stats.bytes, stats.writes
    );

    // Steady state: 20 renders with no change at all — nothing is written.
    let t = Instant::now();
    for _ in 0..20 {
        render_frame(&mut canvas, &fonts, &rows, false, true);
        screen.show(&canvas).expect("flush");
    }
    let steady_us = t.elapsed().as_secs_f64() * 1e6;
    eprintln!(
        "steady: 20 frames in_us={steady_us:.0} per_frame_us={:.0}",
        steady_us / 20.0
    );
}
