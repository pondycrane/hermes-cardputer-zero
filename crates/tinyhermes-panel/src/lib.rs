//! RGB565 canvas, glyph raster, wrap/fit/short, theme, layout and the
//! dirty-row flush. The panel side of the port; the frame layer itself goes
//! through the gh0st-app SDK (see the P0 spike in the `tinyhermes` crate).
//!
//! P0 is the workspace skeleton; the real panel work is P1 (issue #10).

/// Panel width in pixels, as `/dev/fb0` reports.
pub const PANEL_W: i32 = 320;
/// Panel height in pixels.
pub const PANEL_H: i32 = 170;
/// Bytes per row, as the Zero reports (320 px * 2 bytes).
pub const PANEL_STRIDE: usize = PANEL_W as usize * 2;
/// One full frame in bytes.
pub const PANEL_FRAME: usize = PANEL_STRIDE * PANEL_H as usize;

/// Packs 8-bit red, green and blue into a little-endian RGB565 pixel.
pub fn pack_rgb565(r: u8, g: u8, b: u8) -> u16 {
    let r = (r >> 3) as u16;
    let g = (g >> 2) as u16;
    let b = (b >> 3) as u16;
    (r << 11) | (g << 5) | b
}
