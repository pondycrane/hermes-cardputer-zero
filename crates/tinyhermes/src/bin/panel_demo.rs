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
use tinyhermes_panel::{PANEL_H, PANEL_W};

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
    // zeroagent's render() works in W = 320, H = 170 with endpoint-inclusive
    // rectangles, and this canvas API is endpoint-inclusive too (PIL-style),
    // so `fill_rect(0, 0, w - 1, h - 1)` covers the whole panel. Every
    // coordinate here is derived from PANEL_W/PANEL_H, never a literal
    // 319/169, so the geometry cannot drift from the panel size.
    let (w, h) = (PANEL_W, PANEL_H);

    // page + status bar, as zeroagent's render()
    canvas.fill_rect(0, 0, w - 1, h - 1, BG);
    canvas.fill_rect(0, 0, w - 1, TOP_H - 1, PANEL);
    canvas.fill_ellipse(3, 5, 8, 10, AMBER); // working dot (filled), `d.ellipse`
    canvas.draw_text(11, 1, "hermes", &bold, TEAL);
    let marker_w = tiny.width("14k · working") as f32;
    let mx = 11.0 + bold.width("hermes") + 6.0;
    canvas.draw_text(mx as i32, 2, "· demo", &tiny, TEAL);
    canvas.draw_text(
        (w as f32 - marker_w - 3.0) as i32,
        2,
        "14k · working",
        &tiny,
        AMBER,
    );
    canvas.hline(0, w - 1, TOP_H, RULE);

    // transcript body: MAX_LINES rows at 14px pitch
    let mut y = BODY_Y;
    for (text, color, face) in rows.iter().take(MAX_LINES as usize) {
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

    // input strip, as zeroagent's render(): rule at `H - INPUT_H - 1`,
    // strip fill from `H - INPUT_H`, input text at `x0`, the caret right
    // after it (`cx = x0 + getlength(shown)`, bottom `H - 4`) and the hint
    // at `x0 + 5` — with no input the caret sits left of the hint.
    canvas.hline(0, w - 1, h - INPUT_H - 1, RULE);
    canvas.fill_rect(0, h - INPUT_H, w - 1, h - 1, PANEL);
    let strip_y = h - INPUT_H + 1;
    let x0 = PAD_X + 12;
    canvas.draw_text(PAD_X, strip_y, "›", &bold, TEAL);
    // the demo never has input, so `shown` is empty and `cx = x0`
    let shown = "";
    let cx = x0 as f32 + prose.width(shown) as f32;
    if caret_on {
        canvas.fill_rect(cx as i32 + 1, strip_y + 1, cx as i32 + 3, h - 4, TEAL);
    }
    canvas.draw_text(x0 + 5, strip_y, "ask hermes…", &prose, DIM);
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
