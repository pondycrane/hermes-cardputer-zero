//! Hand-rolled GSUB reader for the one substitution the layout needs.
//!
//! DejaVu's faces (Sans, Sans Bold — Mono's is a no-op at these metrics)
//! carry standard ligatures (`liga`: fi, fl, ff, ffi, ffl), and PIL's
//! raqm/harfbuzz path substitutes them before measuring: `getlength("fi")`
//! is the ligature's advance, not the kerned f+i pair. Parity with the
//! Python client's line breaks therefore needs the same substitution, and
//! ab_glyph does not do shaping — so this parses the GSUB table directly:
//! the `liga` feature's lookups, LigatureSubst (lookup type 4, plus type 9
//! extensions), coverage formats 1 and 2, ligature sets in font order
//! (harfbuzz commits the first ligature whose components all match).
//!
//! Everything else shaping could do (marks, cursive, contextuals) either
//! does not change these faces' advance widths or is not in them; the
//! golden corpus is the referee.

use std::collections::HashMap;

/// Ligature substitutions by first glyph: first glyph id → the ligatures
/// whose first component it is, in the font's own order, each as
/// (the component glyph ids *after* the first, the ligature glyph id).
pub struct LigSubst {
    ligs: HashMap<u16, Vec<(Vec<u16>, u16)>>,
}

impl LigSubst {
    /// Parse the `liga` ligature substitutions out of a font file. A face
    /// without GSUB, without `liga`, or with a table this does not
    /// understand substitutes nothing — measured widths then match the
    /// unshaped glyph stream, and the parity goldens would say so.
    pub fn parse(data: &[u8]) -> LigSubst {
        let mut ligs = LigSubst { ligs: HashMap::new() };
        let Some(goff) = table_offset(data, b"GSUB") else {
            return ligs;
        };
        // Every read is bounds-checked and reads 0 past the end: a
        // truncated or corrupt file degrades to "no ligatures" here and
        // `Face::from_bytes`'s caller falls back to the embedded face —
        // this runs before ab_glyph validates anything, so the data can
        // be arbitrary bytes.
        let u16_at = |o: usize| -> usize {
            u16::from_be_bytes([*data.get(o).unwrap_or(&0), *data.get(o + 1).unwrap_or(&0)])
                as usize
        };
        let u32_at = |o: usize| -> usize {
            u32::from_be_bytes([
                *data.get(o).unwrap_or(&0),
                *data.get(o + 1).unwrap_or(&0),
                *data.get(o + 2).unwrap_or(&0),
                *data.get(o + 3).unwrap_or(&0),
            ]) as usize
        };
        if u16_at(goff) != 1 {
            return ligs; // only version 1.0 is in the wild for these faces
        }
        // GSUB 1.0 header: major, minor, scriptList, featureList,
        // lookupList — offsets from the GSUB start.
        let lookup_off = goff + u16_at(goff + 8);
        let feature_off = goff + u16_at(goff + 6);

        // The `liga` feature's lookup indices (single feature record here;
        // the default LangSys of every script DejaVu ships includes it).
        let mut liga_lookups: Vec<usize> = Vec::new();
        let n_feat = u16_at(feature_off);
        for fi in 0..n_feat {
            let fo = feature_off + 2 + 6 * fi;
            match data.get(fo..fo + 4) {
                Some(tag) if tag == b"liga" => {}
                _ => continue, // past the end of the file, or not `liga`
            }
            let f = feature_off + u16_at(fo + 4);
            let n = u16_at(f + 2);
            for j in 0..n {
                let idx = u16_at(f + 4 + 2 * j);
                if !liga_lookups.contains(&idx) {
                    liga_lookups.push(idx);
                }
            }
        }
        liga_lookups.sort_unstable();

        for li in liga_lookups {
            let lo = lookup_off + u16_at(lookup_off + 2 + 2 * li);
            let mut ltype = u16_at(lo);
            // Lookup table: type(2), flag(2), subTableCount(2), offsets[].
            let n_sub = u16_at(lo + 4);
            for si in 0..n_sub {
                let mut so = lo + u16_at(lo + 6 + 2 * si);
                if ltype == 9 {
                    // Extension substitution: (format, lookup type, offset)
                    // — the offset is measured from the start of this
                    // ExtensionSubstFormat1 subtable itself (OpenType spec,
                    // Lookup Type 9), not from the Lookup header.
                    let ext_type = u16_at(so + 2);
                    let ext_off = u32_at(so + 4);
                    if ext_type != 4 {
                        continue;
                    }
                    ltype = 4;
                    so += ext_off;
                }
                if ltype != 4 {
                    continue;
                }
                let cov_off = so + u16_at(so + 2);
                let cov = coverage(data, cov_off);
                let n_sets = u16_at(so + 4);
                for (gi, &g1) in cov.iter().take(n_sets).enumerate() {
                    let lso = so + u16_at(so + 6 + 2 * gi);
                    let n_lig = u16_at(lso);
                    for k in 0..n_lig {
                        let ligo = lso + u16_at(lso + 2 + 2 * k);
                        let lig_g = u16_at(ligo) as u16;
                        let n_comp = u16_at(ligo + 2);
                        // Text faces carry 2-3 components; anything outside
                        // that is a misparse, not a ligature to allocate.
                        if n_comp < 2 || n_comp > 64 {
                            continue;
                        }
                        let comps: Vec<u16> = (0..n_comp - 1)
                            .map(|j| u16_at(ligo + 4 + 2 * j) as u16)
                            .collect();
                        ligs.ligs.entry(g1 as u16).or_default().push((comps, lig_g));
                    }
                }
            }
        }
        ligs
    }

    /// The ligature at `pos` in the glyph stream, if any: the number of
    /// glyph ids it consumes (including the first) and its glyph id. Font
    /// order, first full match wins — harfbuzz's rule for these lookups.
    pub fn at(&self, stream: &[u16], pos: usize) -> Option<(usize, u16)> {
        let first = stream[pos];
        for (comps, lig) in self.ligs.get(&first)?.iter() {
            if stream.len() >= pos + 1 + comps.len()
                && stream[pos + 1..pos + 1 + comps.len()] == comps[..]
            {
                return Some((1 + comps.len(), *lig));
            }
        }
        None
    }

    pub fn is_empty(&self) -> bool {
        self.ligs.is_empty()
    }
}

/// Offset of a table in a (single-font) sfnt file. `None` when the tag is
/// absent; all reads are bounds-checked — a truncated file yields 0s and
/// no match, never a panic.
fn table_offset(data: &[u8], tag: &[u8; 4]) -> Option<usize> {
    let u16_at = |o: usize| -> usize {
        u16::from_be_bytes([*data.get(o).unwrap_or(&0), *data.get(o + 1).unwrap_or(&0)]) as usize
    };
    let u32_at = |o: usize| -> usize {
        u32::from_be_bytes([
            *data.get(o).unwrap_or(&0),
            *data.get(o + 1).unwrap_or(&0),
            *data.get(o + 2).unwrap_or(&0),
            *data.get(o + 3).unwrap_or(&0),
        ]) as usize
    };
    let n = u16_at(4);
    for i in 0..n {
        let off = 12 + 16 * i;
        match data.get(off..off + 4) {
            Some(t) if t == tag => return Some(u32_at(off + 8)),
            _ => continue,
        }
    }
    None
}

/// Coverage, formats 1 and 2 (lists and ranges).
fn coverage(data: &[u8], off: usize) -> Vec<usize> {
    let u16_at = |o: usize| -> usize {
        if o + 1 < data.len() {
            (data[o] as usize) << 8 | data[o + 1] as usize
        } else {
            0
        }
    };
    let fmt = u16_at(off);
    let n = u16_at(off + 2);
    let mut out = Vec::new();
    match fmt {
        1 => {
            for i in 0..n {
                out.push(u16_at(off + 4 + 2 * i));
            }
        }
        2 => {
            for i in 0..n {
                let r = off + 4 + 6 * i;
                let (start, end, _) = (u16_at(r), u16_at(r + 2), u16_at(r + 4));
                out.extend(start..=end);
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // glyph id of a char, via ab_glyph, for test expectations.
    fn gid(data: &[u8], c: char) -> u16 {
        let font = ab_glyph::FontVec::try_from_vec(data.to_vec()).unwrap();
        ab_glyph::Font::glyph_id(&font, c).0
    }

    #[test]
    fn sans_has_the_five_standard_ligatures() {
        let data = include_bytes!("../assets/DejaVuSans.ttf");
        let ligs = LigSubst::parse(data);
        assert!(!ligs.is_empty());
        // The 'f' set: five ligatures in DejaVu's own order — ffl, ffi,
        // fl, fi, ff (the 3-glyph ones first, so "ffi" prefers ffi).
        let f = gid(data, 'f');
        let entries = &ligs.ligs[&f];
        assert_eq!(entries.len(), 5);
        assert_eq!(entries[0].0, vec![f, gid(data, 'l')]);
        assert_eq!(entries[1].0, vec![f, gid(data, 'i')]);
        assert_eq!(entries[2].0, vec![gid(data, 'l')]);
        assert_eq!(entries[3].0, vec![gid(data, 'i')]);
        assert_eq!(entries[4].0, vec![f]);
    }

    #[test]
    fn ligature_match_consumes_components() {
        let data = include_bytes!("../assets/DejaVuSans.ttf");
        let ligs = LigSubst::parse(data);
        let (f, i, l, x) = (gid(data, 'f'), gid(data, 'i'), gid(data, 'l'), gid(data, 'x'));
        // "ffi": the 3-glyph ffi wins over ff (font order).
        let (used, lig) = ligs.at(&[f, f, i], 0).unwrap();
        assert_eq!(used, 3);
        assert_ne!(lig, f);
        // "ff" alone: the 2-glyph ff.
        assert_eq!(ligs.at(&[f, f], 0).unwrap().0, 2);
        // "fl": fl, not ff (the second component decides).
        assert_eq!(ligs.at(&[f, l], 0).unwrap().0, 2);
        // No match: f + x, and i + f (wrong first glyph).
        assert!(ligs.at(&[f, x], 0).is_none());
        assert!(ligs.at(&[i, f], 0).is_none());
    }

    #[test]
    fn truncated_and_corrupt_files_degrade_without_panicking() {
        // LigSubst::parse runs before ab_glyph validates the file, so it
        // must tolerate arbitrary bytes: short, huge bogus table counts,
        // random data — empty substitutions, never a panic.
        let full = include_bytes!("../assets/DejaVuSans.ttf").to_vec();
        assert!(LigSubst::parse(&[]).is_empty());
        assert!(LigSubst::parse(&full[..4]).is_empty());
        assert!(LigSubst::parse(&full[..200]).is_empty());
        let mut corrupt = full.clone();
        corrupt[4] = 0xff; // bogus table count in the sfnt header
        corrupt[5] = 0xff;
        // A bogus table count does not hide the genuine GSUB record: the
        // directory scan still reaches it before running off the end, so
        // the parser must not panic and must agree with the uncorrupted
        // parse instead of silently dropping ligatures.
        assert_eq!(LigSubst::parse(&corrupt).ligs.len(), LigSubst::parse(&full).ligs.len());
        let mut noise = full.clone();
        for b in noise.iter_mut() {
            *b = 0x5a;
        }
        assert!(LigSubst::parse(&noise).is_empty());
    }
}
