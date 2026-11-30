//! Advance-width measurement that reproduces PIL's `getlength()`.
//!
//! `zeroagent` lays text out with PIL's real metrics
//! (`F_PROSE.getlength()`); the Rust port has to produce the same line
//! breaks for the same input, so this is not an average-char-width estimate
//! but the same measurement PIL's raqm/harfbuzz path makes, rebuilt from the
//! face's own tables:
//!
//! ```text
//! width(s) = Σᵢ  q(kern(gᵢ₋₁, gᵢ)) + q(advance(gᵢ))
//! ```
//!
//! where `advance` is FreeType's `hmtx` advance, `kern` the legacy `kern`
//! table's pair value (the values agree with DejaVu's GPOS kerning, which is
//! what harfbuzz applies), both scaled by `px / units_per_em`, and `q` is
//! harfbuzz's FT-backend quantisation of each per-glyph quantity onto the
//! 1/64-px grid: `floor(x·64 + 0.5) / 64`. FreeType hands harfbuzz each
//! advance in 16.16 fixed point and harfbuzz shifts it onto the 1/64 grid
//! per glyph; summing the quantised quantities is what makes the total land
//! on the same 1/64 multiple PIL reports. `testdata/` pins this against
//! live PIL output; [`layout`] never compares a raw float, only these
//! grid-aligned widths.
//!
//! Known limits, all shared with the corpus and documented in
//! `testdata/README.md`: no GSUB (DejaVu Sans has no standard ligatures, so
//! nothing is skipped), no GPOS (the legacy `kern` table carries the same
//! pair values for these faces), and no script shaping (harfbuzz gives the
//! same plain LTR positions for everything DejaVu covers).

use ab_glyph::{Font, GlyphId};

/// Scales one face's unscaled metrics to a pixel size.
///
/// The scale factor is `px / units_per_em` — FreeType's, not ab_glyph's
/// `ScaleFont` (which divides by `ascender − descender`, 2384 for DejaVu, and
/// lands ~13 px short per 90 px line; that is what the P0 spike's
/// `text_px=77.8` against PIL's 90.66 was).
pub struct Px<'a> {
    font: &'a ab_glyph::FontVec,
    /// `px / units_per_em`.
    k: f32,
    px: f32,
}

/// Quantise onto the 1/64-px grid, the way harfbuzz's FT backend does.
#[inline]
pub fn quant64(x: f32) -> f32 {
    ((x * 64.0 + 0.5).floor()) / 64.0
}

impl<'a> Px<'a> {
    pub fn new(font: &'a ab_glyph::FontVec, px: f32) -> Px<'a> {
        let upem = font.units_per_em().unwrap_or(2048.0);
        Px { font, k: px / upem, px }
    }

    /// The requested pixel size.
    pub fn px(&self) -> f32 {
        self.px
    }

    /// The underlying face, for the rasteriser.
    pub fn font(&self) -> &ab_glyph::FontVec {
        self.font
    }

    /// Glyph id for `c`; the .notdef glyph (0) when the face lacks it —
    /// FreeType does the same, and it is what makes a CJK character measure
    /// like it does in the Python client (DejaVu has no CJK).
    pub fn glyph_id(&self, c: char) -> GlyphId {
        self.font.glyph_id(c).unwrap_or(GlyphId(0))
    }

    /// Advance of `g` in pixels, quantised to the 1/64 grid.
    pub fn advance(&self, g: GlyphId) -> f32 {
        quant64(self.font.h_advance_unscaled(g) * self.k)
    }

    /// Pair kern of (`left`, `right`) in pixels, quantised to the 1/64 grid.
    pub fn kern(&self, left: GlyphId, right: GlyphId) -> f32 {
        quant64(self.font.kern_unscaled(left, right) * self.k)
    }

    /// Ascender in pixels (for baseline placement).
    pub fn ascent(&self) -> f32 {
        self.font.ascent_unscaled() * self.k
    }

    /// Descender in pixels (negative).
    pub fn descent(&self) -> f32 {
        self.font.descent_unscaled() * self.k
    }
}

/// Anything [`crate::layout`] can measure.
pub trait Metrics {
    /// Width of `s` in pixels, on the 1/64-px grid.
    fn width(&self, s: &str) -> f64;
}

impl Metrics for Px<'_> {
    fn width(&self, s: &str) -> f64 {
        let mut total = 0.0f32;
        let mut prev: Option<GlyphId> = None;
        for c in s.chars() {
            let g = self.glyph_id(c);
            if let Some(p) = prev {
                total += self.kern(p, g);
            }
            total += self.advance(g);
            prev = Some(g);
        }
        total as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The empty string: zeroagent's wrap relies on getlength("") == 0.
    #[test]
    fn empty_is_zero() {
        let f = test_face();
        assert_eq!(Px::new(&f, 12.0).width(""), 0.0);
    }

    fn test_face() -> ab_glyph::FontVec {
        ab_glyph::FontVec::try_from_vec(TEST_FONT.to_vec()).unwrap()
    }

    // Checked in so the crate tests build everywhere; the PIL-parity corpus
    // lives in testdata/. This is the spike's embedded face, identical to the
    // system DejaVuSans.ttf.
    static TEST_FONT: &[u8] = include_bytes!("../../assets/DejaVuSans.ttf");
}
