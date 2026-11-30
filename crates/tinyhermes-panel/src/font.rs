//! Loading the faces `zeroagent` draws with: system DejaVu, Noto CJK from
//! its `.ttc` collection, and an embedded fallback so a missing font file
//! degrades to a slightly wrong face instead of killing the client (the
//! Python original falls back to PIL's built-in bitmap `load_default()`).
//!
//! Faces and sizes mirror `zeroagent` exactly:
//!
//! | face    | file                | px |
//! |---------|---------------------|----|
//! | prose   | DejaVuSans.ttf      | 12 |
//! | mono    | DejaVuSansMono.ttf  | 11 |
//! | bold    | DejaVuSans-Bold.ttf | 12 |
//! | small   | DejaVuSans.ttf      | 10 |
//! | tiny    | DejaVuSans.ttf      | 9  |
//!
//! JetBrains Mono — the store doc's preferred code face — is **not** on this
//! device (`fc-match` returns DejaVu Sans), and `zeroagent` never looks for
//! it, so neither does the layout path: `mono` is DejaVu Sans Mono for
//! parity. [`probe_code_font`] shows the tolerant probe pattern for when a
//! face the store prefers is wanted; it returns `None` when the file is
//! absent, never an error.

use crate::gsub::LigSubst;
use crate::metrics::Px;
use ab_glyph::FontVec;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where the device keeps DejaVu (`F_DIR` in `zeroagent`).
pub const DEJAVU_DIR: &str = "/usr/share/fonts/truetype/dejavu/";
/// Where Noto CJK ships: under `opentype/`, **not** `truetype/`, as `.ttc`
/// collections.
pub const NOTO_CJK_DIR: &str = "/usr/share/fonts/opentype/noto/";

/// Prose face size (`F_PROSE`).
pub const PROSE_PX: f32 = 12.0;
/// Mono face size (`F_MONO`).
pub const MONO_PX: f32 = 11.0;
/// Bold face size (`F_BOLD`).
pub const BOLD_PX: f32 = 12.0;
/// Small face size (`F_SMALL`).
pub const SMALL_PX: f32 = 10.0;
/// Tiny face size (`F_TINY`).
pub const TINY_PX: f32 = 9.0;

/// The embedded fallback face: the same DejaVu Sans the system carries
/// (licence beside the file). Bigger than a bitmap default, but the client
/// keeps real metrics and real wrapping even on a stripped image.
static FALLBACK: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

/// One loaded face plus where it came from.
pub struct Face {
    font: FontVec,
    /// The face's GSUB `liga` substitutions (see [`crate::gsub`]); empty
    /// when the face has none.
    ligs: LigSubst,
    /// Rasterised glyph coverages, keyed by (px, glyph id) — the raster is
    /// the expensive half of a frame, and a transcript redraws the same
    /// glyphs every frame.
    cache: std::cell::RefCell<crate::canvas::GlyphCache>,
    /// Which file (or `"embedded"`) it came from, for logs.
    pub source: String,
}

impl Face {
    /// Parse a face from bytes; `index` selects one face out of a `.ttc`
    /// collection (0 for ordinary `.ttf` files).
    pub fn from_bytes(data: Vec<u8>, index: u32, source: &str) -> Result<Face, String> {
        let ligs = LigSubst::parse(&data);
        let font = FontVec::try_from_vec_and_index(data, index)
            .map_err(|e| format!("{source}: {e}"))?;
        Ok(Face {
            font,
            ligs,
            cache: std::cell::RefCell::new(HashMap::new()),
            source: source.to_owned(),
        })
    }

    /// The parsed face.
    pub fn font(&self) -> &FontVec {
        &self.font
    }

    /// The face's ligature substitutions (for [`crate::canvas`]'s draw).
    pub fn ligs(&self) -> Option<&LigSubst> {
        if self.ligs.is_empty() { None } else { Some(&self.ligs) }
    }

    /// The face's glyph-coverage cache.
    pub fn cache(&self) -> &std::cell::RefCell<crate::canvas::GlyphCache> {
        &self.cache
    }

    /// The face at `px` pixels — the measurement unit
    /// [`crate::layout`] and [`crate::canvas`] work in, ligature
    /// substitutions wired in.
    pub fn px(&self, px: f32) -> Px<'_> {
        Px::with_ligs(&self.font, px, &self.ligs, self)
    }
}

/// Load the first candidate that parses. Missing files and unparseable ones
/// are reported through the returned note, never a panic.
fn load_first(candidates: &[&str], index: u32) -> Result<Face, String> {
    let mut last: Option<String> = None;
    for path in candidates {
        match std::fs::read(path) {
            Ok(data) => match Face::from_bytes(data, index, path) {
                Ok(face) => return Ok(face),
                Err(e) => last = Some(e),
            },
            Err(e) => last = Some(format!("{path}: {e}")),
        }
    }
    Err(last.unwrap_or_else(|| "no candidates".to_owned()))
}

/// The client's faces: the five `zeroagent` draws with, plus a probe of the
/// CJK collection.
pub struct FontStore {
    pub prose: Face,
    pub mono: Face,
    pub bold: Face,
    pub small: Face,
    pub tiny: Face,
    /// Noto Sans CJK probe result: the path found (face 0), or `None` when
    /// the collection is absent. The face is deliberately **not parsed**:
    /// the 19.5 MB TTC would dominate the client's RSS, and `zeroagent`
    /// measures and renders CJK with DejaVu's `.notdef` box, so parity never
    /// draws with it. The probe keeps the diagnostic note without the
    /// resident cost.
    pub cjk: Option<String>,
    /// What the loader did, in order: which file each face came from, which
    /// fell back to the embedded one and which CJK candidate failed.
    pub notes: Vec<String>,
}

impl FontStore {
    /// Load from the device's standard paths, falling back per face to the
    /// embedded DejaVu Sans. Never fails: a missing font file is a note, not
    /// an error.
    pub fn load() -> FontStore {
        let d = DEJAVU_DIR;
        let sans = format!("{d}DejaVuSans.ttf");
        let mono_ttf = format!("{d}DejaVuSansMono.ttf");
        let sans_bold = format!("{d}DejaVuSans-Bold.ttf");
        let mut notes: Vec<String> = Vec::new();
        let prose = load_face(&[sans.as_str()], "prose", &mut notes);
        let mono = load_face(&[mono_ttf.as_str()], "mono", &mut notes);
        let bold = load_face(&[sans_bold.as_str()], "bold", &mut notes);
        let small = load_face(&[sans.as_str()], "small", &mut notes);
        let tiny = load_face(&[sans.as_str()], "tiny", &mut notes);

        let cjk = probe_cjk(&mut notes);
        FontStore { prose, mono, bold, small, tiny, cjk, notes }
    }
}

fn load_face(candidates: &[&str], role: &str, notes: &mut Vec<String>) -> Face {
    match load_first(candidates, 0) {
        Ok(face) => {
            notes.push(format!("{role}: {}", face.source));
            face
        }
        Err(e) => {
            notes.push(format!(
                "{role}: falling back to embedded DejaVuSans.ttf ({e})"
            ));
            let face = Face::from_bytes(FALLBACK.to_vec(), 0, "embedded")
                .expect("embedded fallback parses");
            face
        }
    }
}

/// Noto CJK ships as `.ttc` collections, split per weight and per script
/// family (Sans/Serif), so the probe lists them in a deliberate order instead
/// of globbing and hoping. It only stats the file: parsing the 19.5 MB
/// collection would put the client over its RSS budget for a face the
/// drawing path never uses.
fn probe_cjk(notes: &mut Vec<String>) -> Option<String> {
    let n = NOTO_CJK_DIR;
    let candidates = [
        format!("{n}NotoSansCJK-Regular.ttc"),
        format!("{n}NotoSansCJKsc-Regular.ttc"),
        format!("{n}NotoSansCJKjp-Regular.ttc"),
    ];
    for path in candidates {
        match std::fs::metadata(&path) {
            Ok(m) => {
                notes.push(format!(
                    "cjk: {path} face 0, {} bytes (probe only; drawing uses DejaVu .notdef)",
                    m.len()
                ));
                return Some(path);
            }
            Err(e) => notes.push(format!("cjk: {path} not available ({e})")),
        }
    }
    notes.push("cjk: no collection found".to_owned());
    None
}

/// Probe for a code face the store doc prefers (JetBrains Mono); `None`
/// when it is not installed — the caller keeps whatever it had. This device
/// has none, so the probe is a pattern, not a dependency.
pub fn probe_code_font() -> Option<Face> {
    let candidates = [
        "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
        "/usr/share/fonts/truetype/jetbrains/JetBrainsMono-Regular.ttf",
        "/usr/share/fonts/truetype/jetbrains-mono.ttf",
    ];
    load_first(&candidates, 0).ok()
}

/// Candidate paths for a face under `dir`, for tests and diagnostics.
pub fn candidates(dir: &Path, file: &str) -> PathBuf {
    dir.join(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Metrics;

    #[test]
    fn embedded_fallback_parses_and_measures() {
        let face = Face::from_bytes(FALLBACK.to_vec(), 0, "embedded").unwrap();
        let px = face.px(PROSE_PX);
        assert!(px.width("Hello") > 0.0);
        assert_eq!(px.width("AV"), 15.640625); // kerned, like PIL
    }

    #[test]
    fn missing_font_degrades_to_embedded_without_panicking() {
        let mut notes = Vec::new();
        let face = load_face(&["/nonexistent/DejaVuSans.ttf"], "prose", &mut notes);
        assert_eq!(face.source, "embedded");
        assert!(notes[0].contains("falling back"));
    }

    #[test]
    fn ttc_collection_index_is_explicit() {
        // A .ttc must be opened with an index; without one ab_glyph rejects
        // it. Face 0 of Noto Sans CJK (when present) must parse and resolve
        // a CJK glyph — the loader may never silently drop CJK.
        let Ok(data) = std::fs::read(format!("{NOTO_CJK_DIR}NotoSansCJK-Regular.ttc"))
        else {
            return; // host without the collection: the device has it
        };
        let face = Face::from_bytes(data, 0, "noto").expect("ttc face 0 parses");
        let px = face.px(PROSE_PX);
        assert_ne!(px.glyph_id('中'), ab_glyph::GlyphId(0), "CJK glyph resolves");
    }

    #[test]
    fn jetbrains_probe_is_tolerant_of_absence() {
        // Nothing to assert about presence — this device has none; the
        // contract is that the probe returns cleanly rather than erroring.
        let _ = probe_code_font();
        assert!(load_first(&["/nonexistent/x.ttf"], 0).is_err());
    }

    #[test]
    fn candidates_joins_paths() {
        assert_eq!(
            candidates(Path::new("/usr/share/fonts/x/"), "a.ttf"),
            PathBuf::from("/usr/share/fonts/x/a.ttf")
        );
    }
}
