// Throwaway framebuffer spike for the M5Stack Cardputer Zero.
//
// Opens /dev/fb0 (320x170 RGB565, stride 640), rasterizes one text line with
// real advance-width metrics from an embedded DejaVu Sans face at 12 px, writes
// the full frame, prints the in-process cold-start time and peak RSS, and exits.
//
// This is deliberately not a port of zeroagent: it measures the process cost of
// the framebuffer + text path, not the whole client.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use std::env;
use std::fs::OpenOptions;
use std::os::unix::fs::FileExt;
use std::time::Instant;

const W: usize = 320;
const H: usize = 170;
const STRIDE: usize = W * 2; // 640 bytes, as the Zero reports
const FRAME: usize = STRIDE * H; // 108_800 bytes

// Embedded so the static musl binary has no runtime font dependency.
const FONT: &[u8] = include_bytes!("DejaVuSans.ttf");

/// Advance width in pixels for `s` at `px`, using the real font metrics (the
/// same quantity PIL's `getlength()` gives the Python client).
fn text_width(font: &FontRef<'_>, px: f32, s: &str) -> f32 {
    let scaled = font.as_scaled(PxScale::from(px));
    let mut width = 0.0f32;
    let mut prev = None;
    for c in s.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            width += scaled.kern(p, id);
        }
        width += scaled.h_advance(id);
        prev = Some(id);
    }
    width
}

fn main() {
    let started = Instant::now();

    let path = env::var("FB_PATH").unwrap_or_else(|_| "/dev/fb0".to_string());
    let font = FontRef::try_from_slice(FONT).expect("embedded font parses");
    let px = 12.0f32;
    let text = "hermes \u{00b7} ready";
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);

    // One frame, black background (RGB565 0x0000).
    let mut frame = vec![0u8; FRAME];

    // One text line: white glyphs at 12 px, baseline y = 20, x = 4.
    let mut caret = 4.0f32;
    let baseline = 20.0f32;
    let mut prev = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            caret += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(scale, point(caret, baseline));
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|x, y, coverage| {
                let gx = bounds.min.x as i32 + x as i32;
                let gy = bounds.min.y as i32 + y as i32;
                if gx >= 0 && gx < W as i32 && gy >= 0 && gy < H as i32 {
                    // RGB565 white scaled by coverage.
                    let v = (coverage * 31.0).round() as u16;
                    let color = (v << 11) | (v << 5) | v;
                    let idx = (gy as usize * W + gx as usize) * 2;
                    frame[idx..idx + 2].copy_from_slice(&color.to_le_bytes());
                }
            });
        }
        caret += scaled.h_advance(id);
        prev = Some(id);
    }

    let width_px = text_width(&font, px, text);

    let file = OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap_or_else(|e| panic!("open {path}: {e}"));
    file.write_all_at(&frame, 0)
        .unwrap_or_else(|e| panic!("write {path}: {e}"));

    // "Cold start to first renderable frame": main() entry -> frame written.
    let cold_us = started.elapsed().as_micros();

    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak_rss_kb = status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);

    println!("cold_us={cold_us} peak_rss_kb={peak_rss_kb} text_px={width_px:.1}");
}
