# P1 layout-parity testdata

The parity evidence for phase P1 (issue #10): the Rust port's text layout
must produce the same line breaks and truncation as the Python client's.

- `corpus.txt` — the strings, one per line, escaped (`\n`, `\t`, `\\`,
  `\r`, `\x1f`). Kerning pairs, CJK, unbreakable tokens, blank and
  whitespace-only lines, embedded newlines: everything a transcript throws
  at `wrap`.
- `results.tsv` — the goldens: one row per (op, font, arg) pair, generated
  by `tools/p1-dump-metrics.py` running **zeroagent's own functions** with
  PIL's real metrics. Format: `op \t font \t arg \t expected`, expected
  escaped like the corpus, wrap lines joined with `\x1f`.

## Measurement model

`zeroagent` measures with `font.getlength()` — PIL's raqm/harfbuzz path.
The Rust side (`crates/tinyhermes-panel/src/metrics.rs` + `gsub.rs`)
rebuilds that measurement from the face's tables: `hmtx` advances, the
legacy-`kern` pair values, and DejaVu's GSUB `liga` ligatures
(fi/fl/ff/ffi/ffl — raqm substitutes them, and `getlength("fi")` is the
ligature's advance, not the kerned pair), each scaled by
`px / units_per_em` and quantised onto the 1/64-px grid
(`floor(x·64 + 0.5)/64`), the way harfbuzz's FT backend hands positions to
PIL. Summing the quantised quantities reproduces PIL's widths exactly on
the corpus — 2896 golden rows across all five faces, including the CJK
`.notdef` advance DejaVu gives the Python client. Default-ignorable
characters (ZWSP and friends) drop out of the stream, as they do in raqm
(`a\u{200b}V` measures as `aV`).

Two scaling notes, for whoever touches this next:

- ab_glyph's own `ScaleFont` divides by `ascender − descender` (2384 for
  DejaVu), **not** `units_per_em` (2048) — using it directly lands ~13 px
  short per 90 px line. That is what the P0 spike's `text_px=77.8` against
  PIL's 90.66 was. `Px` compensates.
- DejaVu's legacy `kern` table carries the same pair values as its GPOS
  kerning (harfbuzz applies GPOS), which is why the legacy table is
  faithful here. If a face is added whose `kern` and GPOS disagree, the
  golden rows will say so.

## Regenerating the goldens

From a checkout, on a host with PIL and the DejaVu faces:

    python3 tools/p1-dump-metrics.py --out crates/tinyhermes-panel/testdata/results.tsv

The replay expects the system faces the build host carries (op4's
`/usr/share/fonts/truetype/dejavu`); on a host without them `FontStore`
silently degrades every face to the embedded DejaVuSans.ttf and the
mono/bold rows fail against the goldens.

PIL's raqm path raises on strings containing a raw newline
(`raqm_layout() failed`), so multi-line corpus strings only go through
`wrap` — which is also all zeroagent ever measures them with (it splits
paragraphs before measuring).

## The live comparison

    tools/build-on-op4.sh //crates/tinyhermes:panel_parity
    python3 tools/test-p1-parity.py panel_parity

runs both halves and diffs them; the Bazel target `//crates/tinyhermes:tinyhermes_test`
replays the checked-in goldens without Python. Both must stay green.
