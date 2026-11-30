//! RGB565 canvas, glyph raster, wrap/fit/short, theme, layout and the
//! dirty-row flush — the port of `zeroagent`'s rendering layer (issue #10,
//! phase P1).
//!
//! The port's bar is behaviour parity with the Python client, so the pieces
//! that decide what appears where mirror `zeroagent` exactly:
//!
//! - [`layout::wrap`], [`layout::fit`], [`layout::short`] reproduce the
//!   Python originals line for line, down to their edge cases. Measuring is
//!   the real shaped pipeline — FreeType's `hmtx` advances, the `kern`
//!   table's pair values and DejaVu's GSUB `liga` ligatures, each quantised
//!   to 1/64 px the way harfbuzz's FT backend does — which the testdata
//!   proves identical to PIL's `getlength()` on the corpus, glyph for
//!   glyph. See `testdata/README.md` and [`metrics`].
//! - [`theme`] carries the Python client's palette and geometry constants.
//! - [`screen::Screen`] mirrors `zeroagent`'s `Screen`: 320×170 RGB565,
//!   stride 640, 108 800 bytes, one `pwrite` for a full frame — except it
//!   flushes only the rows that changed (the gh0st rule; the Python client
//!   always writes the whole frame). The first frame after
//!   [`screen::Screen::open`] is one full-frame `pwrite`, like zeroagent's.
//! - [`font`] loads the system faces `zeroagent` draws with, keeps an
//!   embedded fallback so a face that is missing never kills the app, and
//!   handles the Noto CJK `.ttc` collection explicitly.
//!
//! The frame layer (gh0st shell integration, top bar, soft keys) is
//! `tinyhermes-frame`'s job, per issue §4; this crate is the panel underneath
//! it and the fallback frame when no shell is present.

pub mod canvas;
pub mod font;
pub mod gsub;
pub mod layout;
pub mod metrics;
pub mod screen;
pub mod theme;

/// Panel width in pixels, as `/dev/fb0` reports.
pub const PANEL_W: i32 = 320;
/// Panel height in pixels.
pub const PANEL_H: i32 = 170;
/// Bytes per row, as the Zero reports (320 px * 2 bytes).
pub const PANEL_STRIDE: usize = PANEL_W as usize * 2;
/// One full frame in bytes.
pub const PANEL_FRAME: usize = PANEL_STRIDE * PANEL_H as usize;

/// Packs 8-bit red, green and blue into a little-endian RGB565 pixel.
///
/// Truncating, like `zeroagent`'s translation tables (`T_R/T_GH/T_GL/T_B`)
/// and gh0st-ui's `rgb()` — no bit replication, so the pack is a pure
/// bit-slice and a palette colour round-trips to the same RGB565 value the
/// Python client writes.
pub fn pack_rgb565(r: u8, g: u8, b: u8) -> u16 {
    let r = (r >> 3) as u16;
    let g = (g >> 2) as u16;
    let b = (b >> 3) as u16;
    (r << 11) | (g << 5) | b
}
