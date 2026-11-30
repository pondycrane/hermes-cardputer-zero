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
//! live PIL output; [`crate::layout`] never compares a raw float, only these
//! grid-aligned widths.
//!
//! Shaping limits, pinned by the golden rows and documented in
//! `testdata/README.md`:
//!
//! - **GSUB, `liga` only** ([`crate::gsub`]): the five standard ligature
//!   sets are what DejaVu ships and what changes these faces' widths.
//! - **No GPOS.** The legacy `kern` table carries the same pair values as
//!   DejaVu's GPOS kerning for these faces.
//! - **No script shaping.** harfbuzz gives the same plain LTR positions
//!   for everything DejaVu covers; CJK measures as the .notdef advance,
//!   exactly as the Python client measures it.

use crate::gsub::LigSubst;
use ab_glyph::{point, Font, GlyphId, PxScale};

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
    /// The face's GSUB ligature substitutions, when the face was loaded
    /// with them ([`crate::gsub`]).
    ligs: Option<&'a LigSubst>,
    /// The owning face, for the glyph-coverage cache ([`crate::canvas`]).
    /// `None` for a bare `Px::new` (tests); drawing then rasterises
    /// uncached.
    face: Option<&'a crate::font::Face>,
}

/// Characters harfbuzz lays out at zero width wherever the face maps them:
/// the common default-ignorables. PIL measures these as 0.0 in every face
/// we ship (verified for DejaVu Sans/Bold/Mono at our sizes); the faces
/// themselves give them a real advance (DejaVu Mono: a full 6.625 px), so
/// they have to be zeroed here. Exotics like U+2028/U+2029 are deliberately
/// left out — PIL zeroes those in Sans but not in Mono, so there is no
/// face-independent rule to copy; the corpus does not exercise them.
pub fn is_zero_width(c: char) -> bool {
    let u = c as u32;
    matches!(u,
        0x00AD                     // soft hyphen
        | 0x180E                   // Mongolian vowel separator
        | 0x200B..=0x200F          // ZWSP, ZWNJ, ZWJ, LRM, RLM
        | 0x2060..=0x2064          // word joiner, invisible ops
        | 0xFEFF                   // zero-width no-break space
    )
}

/// Quantise onto the 1/64-px grid, the way harfbuzz's FT backend does.
#[inline]
pub fn quant64(x: f32) -> f32 {
    ((x * 64.0 + 0.5).floor()) / 64.0
}

impl<'a> Px<'a> {
    /// A `Px` without shaping or cache — tests and callers that measure
    /// glyph runs directly. [`crate::font::Face::px`] wires the face's
    /// ligature substitutions and glyph cache in.
    pub fn new(font: &ab_glyph::FontVec, px: f32) -> Px<'_> {
        Px { font, k: px / font.units_per_em().unwrap_or(2048.0), px, ligs: None, face: None }
    }

    /// A `Px` with the face's ligature substitutions and glyph cache.
    pub fn with_ligs(
        font: &'a ab_glyph::FontVec,
        px: f32,
        ligs: &'a LigSubst,
        face: &'a crate::font::Face,
    ) -> Px<'a> {
        Px {
            font,
            k: px / font.units_per_em().unwrap_or(2048.0),
            px,
            ligs: Some(ligs),
            face: Some(face),
        }
    }

    /// The requested pixel size.
    pub fn px(&self) -> f32 {
        self.px
    }

    /// The underlying face, for the rasteriser.
    pub fn font(&self) -> &ab_glyph::FontVec {
        self.font
    }

    /// The face's ligature substitutions, when this `Px` was built with
    /// them ([`crate::gsub`]).
    pub fn ligs(&self) -> Option<&LigSubst> {
        self.ligs
    }

    /// Glyph id for `c`; the .notdef glyph (0) when the face lacks it —
    /// FreeType does the same, and it is what makes a CJK character measure
    /// like it does in the Python client (DejaVu has no CJK).
    pub fn glyph_id(&self, c: char) -> GlyphId {
        // ab_glyph's own glyph_id already falls back to 0.
        self.font.glyph_id(c)
    }

    /// Rasterised coverage of `g` at this size — through the face's cache
    /// when there is one, rasterised directly otherwise.
    pub fn glyph_bits(&self, id: GlyphId) -> Option<std::rc::Rc<crate::canvas::GlyphBits>> {
        if let Some(face) = self.face {
            let key = (self.px.to_bits(), id.0);
            if let Some(bits) = face.cache().borrow().get(&key) {
                return Some(bits.clone());
            }
            let bits = std::rc::Rc::new(self.rasterize(id)?);
            let mut cache = face.cache().borrow_mut();
            if cache.len() >= crate::canvas::CACHE_CAP {
                cache.clear();
            }
            cache.insert(key, bits.clone());
            Some(bits)
        } else {
            self.rasterize(id).map(std::rc::Rc::new)
        }
    }

    /// Rasterise `g` at this `Px`'s size, coverage 0-255, anchored relative
    /// to the pen on the baseline.
    fn rasterize(&self, id: GlyphId) -> Option<crate::canvas::GlyphBits> {
        let font = self.font;
        // ab_glyph divides its PxScale by ascender - descender; the em size
        // PIL puts on the panel is px / units_per_em. Compensate so the
        // outlines land at the same size the Python client draws.
        let upem = font.units_per_em().unwrap_or(2048.0);
        let height = font.height_unscaled();
        let scale = PxScale::from(self.px * height / upem);
        let glyph = id.with_scale_and_position(scale, point(0.0, 0.0));
        let outline = font.outline_glyph(glyph)?;
        let bounds = outline.px_bounds();
        let (left, top) = (bounds.min.x as i32, bounds.min.y as i32);
        let w = (bounds.width()).ceil() as usize;
        let h = (bounds.height()).ceil() as usize;
        let mut cov = vec![0u8; w * h];
        outline.draw(|gx, gy, coverage| {
            let a = (coverage * 255.0).round() as u8;
            let i = gy as usize * w + gx as usize;
            if a > cov[i] {
                cov[i] = a;
            }
        });
        Some(crate::canvas::GlyphBits { left, top, w, h, cov: cov.into() })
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
        // The glyph stream PIL measures: default-ignorables are dropped
        // (kerning runs across them — "a\u{200b}V" measures as "aV"), then
        // the `liga` substitutions fire exactly as raqm's shaping does.
        let ids: Vec<u16> = s
            .chars()
            .filter(|c| !is_zero_width(*c))
            .map(|c| self.glyph_id(c).0)
            .collect();
        let mut total = 0.0f32;
        let mut prev: Option<GlyphId> = None;
        let mut i = 0;
        while i < ids.len() {
            let mut used = 1;
            let mut g = GlyphId(ids[i]);
            if let Some(ligs) = self.ligs {
                if let Some((n, lig)) = ligs.at(&ids, i) {
                    used = n;
                    g = GlyphId(lig);
                }
            }
            if let Some(p) = prev {
                total += self.kern(p, g);
            }
            total += self.advance(g);
            prev = Some(g);
            i += used;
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

    // PIL measures the default-ignorables at 0.0 in this face too.
    #[test]
    fn zero_width_ignorables() {
        let f = test_face();
        let px = Px::new(&f, 12.0);
        for c in ['\u{200b}', '\u{ad}', '\u{feff}', '\u{200e}', '\u{2060}'] {
            assert_eq!(px.width(&c.to_string()), 0.0, "U+{:04X}", c as u32);
        }
        // And kerning across one still works: "a\u{200b}V" == "aV" width.
        assert_eq!(px.width("a\u{200b}V"), px.width("aV"));
    }

    fn test_face() -> ab_glyph::FontVec {
        ab_glyph::FontVec::try_from_vec(TEST_FONT.to_vec()).unwrap()
    }

    // Checked in so the crate tests build everywhere; the PIL-parity corpus
    // lives in testdata/. This is the spike's embedded face, identical to the
    // system DejaVuSans.ttf.
    static TEST_FONT: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");
}
