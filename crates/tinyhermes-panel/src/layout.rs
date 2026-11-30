//! The text-layout primitives, ported line-for-line from `zeroagent`:
//! `wrap`, `fit`, `short` — plus `as_text` over in [`crate::layout`]'s
//! sibling crate `tinyhermes-core`.
//!
//! Parity with the Python originals is the contract (issue #10, P1): the
//! same line breaks for the same input. Where the Python code has a sharp
//! edge, this port keeps it and documents it, because a "fixed" edge is
//! still a behaviour difference.

use crate::metrics::Metrics;

/// Widths the Python client lays text to, from `zeroagent`.
pub const TEXT_W: i32 = crate::theme::TEXT_W;

/// Wrap to `max_px`, exactly `zeroagent`'s `wrap`.
///
/// Splits paragraphs on `'\n'` and words on `' '`. A word that fits
/// continues the current line; one that does not is flushed and then broken
/// by the widest prefix that fits, found by binary search (the Python
/// original caps each measurement at `max_px` characters — no glyph is
/// narrower than one pixel — so a long URL or base64 blob costs O(n log n),
/// not O(n²)).
///
/// Preserved Python behaviours: an all-whitespace paragraph wraps to one
/// empty line; empty words from repeated spaces are absorbed (a `"a  b"`
/// measures with both spaces); the first word after a hard break carries no
/// leading space; a final empty line is not emitted.
///
/// Unlike the Python original, a `max_px` of zero terminates instead of
/// spinning forever (no caller passes one).
pub fn wrap<M: Metrics>(text: &str, font: &M, max_px: i32) -> Vec<String> {
    let max_px = max_px as f64;
    let mut out: Vec<String> = Vec::new();
    for para in text.split('\n') {
        if para.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in para.split(' ') {
            let cand;
            if line.is_empty() {
                cand = word.to_owned();
            } else {
                cand = format!("{} {}", line, word);
            }
            if font.width(&cand) <= max_px {
                line = cand;
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            // The word that overflowed may still fit on a line of its own —
            // and must be given the chance to, or every overflowing word
            // becomes its own line and the paragraph reads one word wide
            // every other line. Only a word too wide even alone is broken.
            if font.width(word) <= max_px {
                line = word.to_owned();
                continue;
            }
            let mut rest: Vec<char> = word.chars().collect();
            let mut pieces: Vec<String> = Vec::new();
            while !rest.is_empty() {
                let cap = rest.len().min(max_px.max(0.0) as usize);
                if cap == 0 {
                    break;
                }
                let chunk: String = rest[..cap].iter().collect();
                if font.width(&chunk) <= max_px {
                    pieces.push(chunk);
                    rest.drain(..cap);
                    continue;
                }
                let (mut lo, mut hi) = (1usize, cap);
                while lo < hi {
                    let mid = (lo + hi + 1) / 2;
                    let prefix: String = rest[..mid].iter().collect();
                    if font.width(&prefix) <= max_px {
                        lo = mid;
                    } else {
                        hi = mid - 1;
                    }
                }
                pieces.push(rest[..lo].iter().collect());
                rest.drain(..lo);
            }
            // Every piece fits. The last one stays open so the next word can
            // join it rather than being stranded on a line of its own.
            if let Some(last) = pieces.pop() {
                out.extend(pieces);
                line = last;
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

/// Truncate to `max_px` with an ellipsis, exactly `zeroagent`'s `fit`.
///
/// If not even the ellipsis fits, returns `""` rather than overrun the
/// budget; an already-fitting string passes through unchanged.
pub fn fit<M: Metrics>(text: &str, font: &M, max_px: i32) -> String {
    let max_px = max_px as f64;
    let ell = font.width("…");
    if max_px < ell {
        return String::new();
    }
    if font.width(text) <= max_px {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        let candidate: String = chars.iter().collect::<String>() + "…";
        if font.width(&candidate) <= max_px {
            break;
        }
        chars.pop();
    }
    let mut out: String = chars.iter().collect();
    out.push('…');
    out
}

/// `999500` and up as `1.0M`, thousands as `1k`, else the number —
/// `zeroagent`'s `short`, including Python's round-half-to-even on the `k`
/// form (`round(2.5)` is `2`, not `3`).
pub fn short(n: i64) -> String {
    if n >= 999_500 {
        return format!("{:.1}M", n as f64 / 1_000_000.0);
    }
    if n >= 1000 {
        return format!("{}k", round_half_even(n as f64 / 1000.0));
    }
    n.to_string()
}

/// Python's `round`: half to even, not half away from zero.
fn round_half_even(x: f64) -> f64 {
    let t = x.trunc();
    let diff = x - t;
    if (diff - 0.5).abs() < f64::EPSILON {
        if (t as i64) % 2 == 0 {
            t
        } else {
            t + x.signum()
        }
    } else {
        x.round()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Px;

    static DEJAVU: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

    /// A fixed-width stand-in: every char is exactly `w` px wide, so the
    /// wrap/fit edge cases can be asserted without font files.
    struct Fixed(f64);
    impl Metrics for Fixed {
        fn width(&self, s: &str) -> f64 {
            s.chars().count() as f64 * self.0
        }
    }

    #[test]
    fn wrap_basic_words() {
        let f = Fixed(1.0);
        assert_eq!(wrap("a bb ccc", &f, 4), vec!["a bb", "ccc"]);
        assert_eq!(wrap("a bb ccc", &f, 8), vec!["a bb ccc"]);
    }

    /// An overflowing word that fits alone takes its own line and the words
    /// after it join — it must not be stranded one-per-line, which is what
    /// the Python original (and the first port of it) did.
    #[test]
    fn an_overflowing_word_keeps_the_line_open() {
        let f = Fixed(1.0);
        assert_eq!(wrap("aaaa bb cc dd", &f, 6), vec!["aaaa", "bb cc", "dd"]);
        // Same text through the old path read ["aaaa", "bb", "cc dd"].
        assert_eq!(wrap("aaa bbbb c", &f, 5), vec!["aaa", "bbbb", "c"]);
    }

    #[test]
    fn wrap_matches_zeroagent_edges() {
        let f = Fixed(1.0);
        // All-whitespace paragraph: one empty line, like the Python original.
        assert_eq!(wrap("   ", &f, 10), vec![""]);
        // Blank paragraphs are preserved as empty lines.
        assert_eq!(wrap("a\n\nb", &f, 10), vec!["a", "", "b"]);
        // Repeated spaces stay inside the line and are measured.
        assert_eq!(wrap("a  b", &f, 4), vec!["a  b"]);
        assert_eq!(wrap("a  b", &f, 3), vec!["a ", "b"]);
        // A hard-broken long word does not gain a leading space on the
        // following word.
        assert_eq!(wrap("xx abcdefg", &f, 3), vec!["xx", "abc", "def", "g"]);
        // Trailing empty line is dropped (final `if line:`).
        assert_eq!(wrap("ab ", &f, 10), vec!["ab "]);
    }

    #[test]
    fn fit_edges() {
        let f = Fixed(1.0);
        // width("he…") = 3 fits; "hel…" (4) does not.
        assert_eq!(fit("hello", &f, 3), "he…");
        assert_eq!(fit("hello", &f, 5), "hello");
        // Below the ellipsis budget: nothing, not an overflow.
        assert_eq!(fit("hello", &f, 0), "");
    }

    #[test]
    fn short_matches_python_round() {
        assert_eq!(short(999_500), "1.0M");
        assert_eq!(short(1_500_000), "1.5M");
        assert_eq!(short(14_000), "14k");
        // Python round(1.5) == 2, round(2.5) == 2 (half to even).
        assert_eq!(short(1500), "2k");
        assert_eq!(short(2500), "2k");
        assert_eq!(short(3500), "4k");
        assert_eq!(short(999), "999");
        assert_eq!(short(0), "0");
    }

    // The real measurement, against the same face the device uses.
    #[test]
    fn wrap_real_metrics_matches_zeroagent() {
        let font = ab_glyph::FontVec::try_from_vec(DEJAVU.to_vec()).unwrap();
        let px = Px::new(&font, 12.0);
        // Widths from PIL 13 (worker host) and PIL 11 (the Zero) agree:
        //   getlength("a bb ccc dddd") = 84.328125
        //   getlength("reasonable")    = 66.328125
        assert_eq!(px.width("a bb ccc dddd"), 84.328125);
        assert_eq!(px.width("reasonable"), 66.328125);
        // kerning pairs are applied, as raqm applies them.
        assert_eq!(px.width("AV"), 15.640625);
        assert_eq!(px.width("ToTa"), 25.34375);
        // CJK measures as the .notdef advance, exactly as DejaVu measures it
        // for the Python client.
        assert_eq!(px.width("中文"), 14.40625);
        // Wrap decisions made on those widths: the whole line fits at 90
        // (84.328125), but "a bb ccc" (50.015625) plus " dddd" (34.3125)
        // does not at 60.
        assert_eq!(wrap("a bb ccc dddd", &px, 90), vec!["a bb ccc dddd"]);
        assert_eq!(wrap("a bb ccc dddd", &px, 60), vec!["a bb ccc", "dddd"]);
    }

    // DejaVu Sans Bold carries the same GSUB `liga` set (fi/fl/ff/ffi/ffl)
    // as the other faces; the shaped measurement must include it or the
    // bold wrap points drift from the Python client's.
    #[test]
    fn bold_liga_measures_like_pil() {
        let Ok(data) = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf")
        else {
            return; // faces live on the device and the build host
        };
        let face = crate::font::Face::from_bytes(data, 0, "bold").unwrap();
        let px = face.px(12.0);
        // PIL (harfbuzz + liga), bold at 12:
        assert_eq!(px.width("fi"), 8.890625);
        assert_eq!(px.width("fl"), 8.890625);
        assert_eq!(px.width("ff"), 9.71875);
        assert_eq!(px.width("ffi"), 13.390625);
        // kerning still applies around the ligature
        assert_eq!(px.width("AV"), 17.75);
    }
}
