//! The packed-RGB565 canvas the client draws into.
//!
//! Pixels are the panel's own format (RGB565, red in the top five bits), so
//! a flush is a row copy with no conversion pass over 54 400 pixels — the
//! same choice gh0st-ui's `Canvas` makes. Text goes through the ab_glyph
//! rasteriser with FreeType's em scaling (`px / units_per_em`, not ab_glyph's
//! default — see [`crate::metrics`]), coverage-blended like PIL's
//! anti-aliased `ImageDraw.text`.

use crate::metrics::Px;
use ab_glyph::GlyphId;
use std::collections::HashMap;

/// One packed RGB565 canvas.
pub struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u16>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![0; w * h] }
    }

    /// A canvas pre-filled with `c`.
    pub fn filled(w: usize, h: usize, c: u16) -> Canvas {
        Canvas { w, h, px: vec![c; w * h] }
    }

    pub fn width(&self) -> usize {
        self.w
    }

    pub fn height(&self) -> usize {
        self.h
    }

    /// One row, for per-row diffing and packing.
    pub fn row(&self, y: usize) -> &[u16] {
        &self.px[y * self.w..(y + 1) * self.w]
    }

    pub fn row_mut(&mut self, y: usize) -> &mut [u16] {
        let w = self.w;
        &mut self.px[y * w..(y + 1) * w]
    }

    /// All pixels, row-major.
    pub fn pixels(&self) -> &[u16] {
        &self.px
    }

    pub fn get(&self, x: i32, y: i32) -> u16 {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return 0;
        }
        self.px[y as usize * self.w + x as usize]
    }

    pub fn set(&mut self, x: i32, y: i32, c: u16) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        self.px[y as usize * self.w + x as usize] = c;
    }

    /// Inclusive-corner solid rectangle, PIL's `d.rectangle([x0, y0, x1, y1])`.
    pub fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u16) {
        let (x0, x1) = (x0.max(0), (x1 + 1).min(self.w as i32));
        let (y0, y1) = (y0.max(0), (y1 + 1).min(self.h as i32));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for y in y0..y1 {
            let row = y as usize * self.w;
            self.px[row + x0 as usize..row + x1 as usize].fill(c);
        }
    }

    /// Inclusive horizontal line, PIL's `d.line([x0, y, x1, y])`.
    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, c: u16) {
        self.fill_rect(x0, y, x1, y, c);
    }

    /// Filled ellipse, PIL's `d.ellipse([x0, y0, x1, y1], fill=c)` —
    /// inclusive corners and the same integer rasterisation Pillow's
    /// `Draw.c` does (the `quarter_*`/`ellipse_*` midpoint walk), so a
    /// filled dot comes out pixel-for-pixel what the Python client draws.
    pub fn fill_ellipse(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u16) {
        let (a, b) = (x1 - x0, y1 - y0);
        if a < 0 || b < 0 {
            return;
        }
        // `Draw.c`'s ellipseNew: fill width = a + b, which empties the
        // inner walk (a quarter of negative semi-axes is finished), so
        // every span runs from `leftmost` to the outer curve.
        let width = a + b;
        if width < 1 {
            return;
        }
        let mut outer = Quarter::new(a as i64, b as i64);
        let mut inner = Quarter::new((a - 2 * (width - 1)) as i64, (b - 2 * (width - 1)) as i64);
        let leftmost = (a % 2) as i64;
        let Some((mut pr, mut py)) = outer.next() else {
            return;
        };
        let mut pl = leftmost;
        let mut spans: Vec<(i64, i64, i64)> = Vec::new();
        loop {
            let (y, mut l, r) = (py, leftmost, pr);
            // Advance the outer walk past `y`; the first point beyond it
            // becomes the next span's right edge.
            let mut finished = false;
            let mut next = outer.next();
            while let Some((cx, cy)) = next {
                if cy > y {
                    break;
                }
                next = outer.next();
            }
            match next {
                Some((cx, cy)) => {
                    pr = cx;
                    py = cy;
                }
                None => finished = true,
            }
            // The inner walk is finished on the fill path; `l` stays
            // `leftmost`. Written for the general case anyway.
            let mut next_i = inner.next();
            while let Some((cx, cy)) = next_i {
                if cy > y {
                    break;
                }
                l = cx;
                next_i = inner.next();
            }
            pl = match next_i {
                Some((cx, _)) => cx,
                None => leftmost,
            };
            // Buffer this step's spans, then emit them in reverse —
            // `Draw.c` returns the last buffered span first. Span
            // coordinates live on the 2×-scaled integer grid and are
            // mapped back with `(X + a) / 2`, C's truncating division.
            let edge = if l == 0 { 2 } else { l };
            let wide = l > 0 || l < r;
            if wide && y > 0 {
                spans.push((edge, y, r));
            }
            if y > 0 {
                spans.push((-r, y, -l));
            }
            if wide {
                spans.push((edge, -y, r));
            }
            spans.push((-r, -y, -l));
            while let Some((sx0, sy, sx1)) = spans.pop() {
                let xa = x0 + ((sx0 + a as i64) / 2) as i32;
                let ya = y0 + ((sy + b as i64) / 2) as i32;
                let xb = x0 + ((sx1 + a as i64) / 2) as i32;
                for x in xa..=xb {
                    self.set(x, ya, c);
                }
            }
            if finished {
                break;
            }
        }
    }

    /// `src` over `self` with 0-255 alpha, per channel in 5-bit precision.
    pub fn blend_px(&mut self, x: i32, y: i32, src: u16, alpha: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = y as usize * self.w + x as usize;
        self.px[i] = blend(self.px[i], src, alpha);
    }

    /// Draw `s` with PIL's default text anchor (`la`): `x` is the left edge,
    /// `y` the top of the ascender, glyphs coverage-blended in `color`.
    ///
    /// Glyph coverages come from the face's cache (rasterised once, reused
    /// every frame — the raster is the expensive half of a frame).
    pub fn draw_text(&mut self, x: i32, y: i32, s: &str, face: &Px<'_>, color: u16) {
        let baseline = y as f32 + face.ascent().ceil();
        // The glyph stream, shaped like the measurement: ignorables
        // dropped, `liga` substitutions fired (so what goes on the panel is
        // what PIL drew).
        let ids: Vec<u16> = s
            .chars()
            .filter(|c| !crate::metrics::is_zero_width(*c))
            .map(|c| face.glyph_id(c).0)
            .collect();
        let mut pen = x as f32;
        let mut prev: Option<GlyphId> = None;
        let mut i = 0;
        while i < ids.len() {
            let mut used = 1;
            let mut id = GlyphId(ids[i]);
            if let Some(ligs) = face.ligs() {
                if let Some((n, lig)) = ligs.at(&ids, i) {
                    used = n;
                    id = GlyphId(lig);
                }
            }
            if let Some(p) = prev {
                pen += face.kern(p, id);
            }
            if let Some(bits) = face.glyph_bits(id) {
                let px_x0 = pen as i32 + bits.left;
                let px_y0 = baseline as i32 + bits.top;
                for gy in 0..bits.h {
                    let py = px_y0 + gy as i32;
                    let row = gy * bits.w;
                    for gx in 0..bits.w {
                        let a = bits.cov[row + gx];
                        if a == 0 {
                            continue;
                        }
                        self.blend_px(px_x0 + gx as i32, py, color, a);
                    }
                }
            }
            pen += face.advance(id);
            prev = Some(id);
            i += used;
        }
    }
}

/// One rasterised glyph: coverage 0-255 at `w × h`, anchored at
/// (`left`, `top`) relative to the pen position on the baseline.
pub struct GlyphBits {
    pub left: i32,
    pub top: i32,
    pub w: usize,
    pub h: usize,
    pub cov: std::rc::Rc<[u8]>,
}

/// Per-face raster cache: (px size bits, glyph id) → coverage. Capped —
/// a transcript touches a few hundred glyphs, so the cap only fires on
/// adversarial input, and clearing it costs one raster pass.
pub type GlyphCache = HashMap<(u32, u16), std::rc::Rc<GlyphBits>>;
pub const CACHE_CAP: usize = 4096;

/// `src` over `dst` with 0-255 alpha, blended per channel in the 5/6/5-bit
/// domains (no rounding drift from unpacking to 8 bits first).
pub fn blend(dst: u16, src: u16, alpha: u8) -> u16 {
    match alpha {
        0 => return dst,
        255 => return src,
        _ => {}
    }
    let a = alpha as u32;
    let dr = (dst >> 11) as u32 & 0x1f;
    let dg = (dst >> 5) as u32 & 0x3f;
    let db = dst as u32 & 0x1f;
    let sr = (src >> 11) as u32 & 0x1f;
    let sg = (src >> 5) as u32 & 0x3f;
    let sb = src as u32 & 0x1f;
    let mix = |d: u32, s: u32, bits: u32, max: u32| -> u32 {
        ((d * (255 - a) + s * a + 127) / 255).min(max) << bits
    };
    (mix(dr, sr, 11, 31) | mix(dg, sg, 5, 63) | mix(db, sb, 0, 31)) as u16
}

/// Pillow `Draw.c`'s `quarter_state`: a Bresenham walk over one quarter of
/// an ellipse, on the 2×-scaled integer grid, emitting the curve points the
/// span joiner turns into horizontal runs. Ported so [`Canvas::fill_ellipse`]
/// rasterises exactly as PIL does.
struct Quarter {
    a: i64,
    b: i64,
    cx: i64,
    cy: i64,
    ex: i64,
    ey: i64,
    a2: i64,
    b2: i64,
    a2b2: i64,
    finished: bool,
}

impl Quarter {
    fn new(a: i64, b: i64) -> Quarter {
        if a < 0 || b < 0 {
            return Quarter {
                a: 0,
                b: 0,
                cx: 0,
                cy: 0,
                ex: 0,
                ey: 0,
                a2: 0,
                b2: 0,
                a2b2: 0,
                finished: true,
            };
        }
        Quarter {
            a,
            b,
            cx: a,
            cy: b % 2,
            ex: a % 2,
            ey: b,
            a2: a * a,
            b2: b * b,
            a2b2: a * a * b * b,
            finished: false,
        }
    }

    /// Deviation of `(x, y)` from the ellipse curve, the substitution into
    /// the ellipse equation `Draw.c`'s `quarter_delta` makes.
    fn delta(&self, x: i64, y: i64) -> i64 {
        (self.a2 * y * y + self.b2 * x * x - self.a2b2).abs()
    }

    /// The current point, then the next one on the curve (Bresenham, as
    /// `quarter_next` picks among the three candidates). `None` once the
    /// walk reaches its end point.
    fn next(&mut self) -> Option<(i64, i64)> {
        if self.finished {
            return None;
        }
        let point = (self.cx, self.cy);
        if self.cx == self.ex && self.cy == self.ey {
            self.finished = true;
        } else {
            let mut nx = self.cx;
            let mut ny = self.cy + 2;
            let mut nd = self.delta(nx, ny);
            if nx > 1 {
                let mut cand = self.delta(self.cx - 2, self.cy + 2);
                if nd > cand {
                    nx = self.cx - 2;
                    ny = self.cy + 2;
                    nd = cand;
                }
                cand = self.delta(self.cx - 2, self.cy);
                if nd > cand {
                    nx = self.cx - 2;
                    ny = self.cy;
                }
            }
            self.cx = nx;
            self.cy = ny;
        }
        Some(point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_and_blend_stay_in_bounds() {
        let mut c = Canvas::filled(10, 10, crate::theme::BG);
        c.fill_rect(-3, -3, 3, 3, crate::theme::FG); // clipped
        assert_eq!(c.get(0, 0), crate::theme::FG);
        assert_eq!(c.get(4, 0), crate::theme::BG);
        c.blend_px(9, 9, crate::theme::FG, 255);
        assert_eq!(c.get(9, 9), crate::theme::FG);
        c.blend_px(0, 9, crate::theme::RED, 128); // a mid blend, no panic
        c.blend_px(10, 9, crate::theme::RED, 128); // off-canvas, no panic
    }

    #[test]
    fn blend_endpoints() {
        assert_eq!(blend(0x1234, 0xabcd, 0), 0x1234);
        assert_eq!(blend(0x1234, 0xabcd, 255), 0xabcd);
    }

    #[test]
    fn fill_ellipse_matches_pils_raster() {
        // zeroagent's working dot, `d.ellipse([3, 5, 8, 10], fill=...)`,
        // as PIL 13 rasterises it (checked against Pillow's Draw.c output
        // on this host): rows 5-10, widest row the full 6 px.
        let mut c = Canvas::new(12, 16);
        c.fill_ellipse(3, 5, 8, 10, 0xffff);
        let rows: Vec<(i32, Vec<i32>)> = (0..16)
            .map(|y| {
                (
                    y,
                    (0..12).filter(|&x| c.get(x, y) == 0xffff).collect::<Vec<_>>(),
                )
            })
            .filter(|(_, xs)| !xs.is_empty())
            .collect();
        assert_eq!(
            rows,
            vec![
                (5, vec![5, 6]),
                (6, vec![4, 5, 6, 7]),
                (7, vec![3, 4, 5, 6, 7, 8]),
                (8, vec![3, 4, 5, 6, 7, 8]),
                (9, vec![4, 5, 6, 7]),
                (10, vec![5, 6]),
            ]
        );
        // Degenerate: a zero-area box draws nothing, out-of-canvas clips.
        let mut d = Canvas::filled(6, 6, 0);
        d.fill_ellipse(2, 2, 2, 2, 0xffff);
        assert!(d.pixels().iter().all(|&p| p == 0));
        d.fill_ellipse(-2, -2, 8, 8, 0xffff);
        assert_eq!(d.get(0, 0), 0xffff);
    }

    #[test]
    fn draw_text_matches_pil_ink_extent() {
        // PIL, same face, same anchor, leaves "ab" ink in x 2..=15 (14
        // columns including antialiasing). The raster engines differ in
        // antialiasing by a pixel; the ink extent should not.
        let font = ab_glyph::FontVec::try_from_vec(
            include_bytes!("../assets/DejaVuSans.ttf").to_vec(),
        )
        .unwrap();
        let face = Px::new(&font, 12.0);
        let mut c = Canvas::new(60, 20);
        c.draw_text(2, 2, "ab", &face, 0xffff);
        let ink: Vec<i32> = (0..60)
            .filter(|&x| (0..20).any(|y| c.get(x, y) != 0))
            .collect();
        let (lo, hi) = (ink[0], *ink.last().unwrap());
        assert!(
            lo >= 2 && lo <= 3 && hi >= 13 && hi <= 16,
            "ink columns {lo}..{hi}, PIL draws 2..=15"
        );
    }
}
