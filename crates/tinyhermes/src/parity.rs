//! The P1 layout-parity harness: the Rust half of the wrap/fit/short/
//! as_text/pack comparison against `zeroagent`.
//!
//! The (now retired) `tools/p1-dump-metrics.py` ran the same corpus through
//! the Python originals with PIL's real metrics and produced a TSV whose rows
//! are
//!
//! ```text
//! <op>\t<font|->\t<arg|->\t<expected>
//! ```
//!
//! Two consumers:
//!
//! - `bin/panel_parity.rs` prints [`results`] — the live runner. Its
//!   two-sided Python diff (`tools/test-p1-parity.py`) was retired with the
//!   client in P6; the checked-in goldens are the reference now.
//! - `crate::golden` compares the checked-in
//!   `crates/tinyhermes-panel/testdata/results.tsv` against [`results`]
//!   line by line, so the Bazel test catches drift without a device or a
//!   Python install.

use tinyhermes_core::text::{JsonValue, as_text as core_as_text};
use tinyhermes_panel::font::FontStore;
use tinyhermes_panel::layout::{fit, short, wrap};
use tinyhermes_panel::{metrics::Metrics, pack_rgb565};

/// The shared corpus, escaped (`\n`, `\t`, `\\`, `\x1f`), one string a line.
pub const CORPUS: &str = include_str!("../../tinyhermes-panel/testdata/corpus.txt");

/// The budgets the retired `p1-dump-metrics.py` wrapped and fit at. Keep in sync.
pub const WRAP_BUDGETS: [i32; 4] = [312, 298, 90, 40];
pub const FIT_BUDGETS: [i32; 6] = [312, 84, 30, 8, 6, 0];

/// The `short` cases, in the dump script's order. Keep in sync.
pub const SHORTS: [i64; 18] = [
    0, 5, 999, 1000, 1001, 1499, 1500, 1501, 2499, 2500, 9999, 12345,
    999_499, 999_500, 1_049_999, 1_050_000, 12_345_678, -5,
];

/// The `as_text` cases, in the dump script's order. Keep in sync.
pub fn as_text_cases() -> Vec<JsonValue> {
    use JsonValue::*;
    vec![
        Null,
        Str("".into()),
        Str("plain text".into()),
        Str("  padded  ".into()),
        Int(5),
        Int(-7),
        Float(2.5),
        Float(2.0),
        Float(0.00001),
        Float(1e16),
        Bool(true),
        List(vec![Int(1), Str("a".into()), Null]),
        Object(vec![
            ("k".into(), Int(1)),
            ("j".into(), List(vec![Bool(true), Float(2.0)])),
        ]),
        Object(vec![("error".into(), Str("oops".into())), ("exit_code".into(), Int(1))]),
        Object(vec![
            ("output".into(), Str("line1\nline2".into())),
            ("exit_code".into(), Int(137)),
        ]),
        Object(vec![(
            "nested".into(),
            Object(vec![("x".into(), List(vec![Float(1.5), Str("中文".into())]))]),
        )]),
    ]
}

/// The pack vectors, in the dump script's order. Keep in sync.
pub fn pack_vectors() -> Vec<(u8, u8, u8)> {
    let mut v: Vec<(u8, u8, u8)> = vec![
        (13, 17, 23), (235, 241, 247), (110, 119, 131), (99, 108, 120),
        (45, 212, 191), (251, 191, 36), (248, 113, 113), (74, 222, 128),
        (22, 27, 34), (38, 45, 55), (0, 0, 0), (255, 255, 255),
        (1, 2, 3), (128, 128, 128), (255, 0, 0), (0, 255, 0), (0, 0, 255),
    ];
    for i in 0..25u16 {
        v.push(((i * 10) as u8, (255 - i * 10) as u8, ((i * 17) % 256) as u8));
    }
    v
}

/// Escape a field for the TSV (backslash, newline, tab, CR, unit separator).
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\x1f' => out.push_str("\\x1f"),
            c => out.push(c),
        }
    }
    out
}

/// Undo [`escape`]; the Python side shares this format.
pub fn unescape(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '\\' && i + 1 < cs.len() {
            i += 1;
            match cs[i] {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                'x' if cs.get(i + 1) == Some(&'1') && cs.get(i + 2) == Some(&'f') => {
                    out.push('\x1f');
                    i += 2;
                }
                other => out.push(other),
            }
            i += 1;
        } else {
            out.push(cs[i]);
            i += 1;
        }
    }
    out
}

/// One TSV row of the Rust results, mirroring `p1-dump-metrics.py`.
fn row(out: &mut String, op: &str, font: &str, arg: &str, expected: String) {
    out.push_str(op);
    out.push('\t');
    out.push_str(font);
    out.push('\t');
    out.push_str(arg);
    out.push('\t');
    out.push_str(&escape(&expected));
    out.push('\n');
}

/// The Rust half of the results, in the dump script's row order.
pub fn results(fonts: &FontStore) -> String {
    let mut out = String::new();

    // Python's `sorted(fonts.items())` — keep this order or the golden
    // comparison misaligns.
    let faces = [
        ("bold", &fonts.bold, tinyhermes_panel::font::BOLD_PX),
        ("mono", &fonts.mono, tinyhermes_panel::font::MONO_PX),
        ("prose", &fonts.prose, tinyhermes_panel::font::PROSE_PX),
        ("small", &fonts.small, tinyhermes_panel::font::SMALL_PX),
        ("tiny", &fonts.tiny, tinyhermes_panel::font::TINY_PX),
    ];
    let corpus: Vec<String> = CORPUS.split('\n').map(unescape).collect();
    for (fkey, face, px) in faces {
        let m = face.px(px);
        for s in &corpus {
            // Python's raqm path raises on a raw newline and zeroagent never
            // measures one — wrap() splits paragraphs first. Match that
            // exposure: multi-line strings go through wrap only.
            if s.contains('\n') {
                let lines = wrap(s, &m, 312);
                row(&mut out, "wrap", fkey, "312", lines.join("\u{1f}"));
                continue;
            }
            row(&mut out, "width", fkey, "-", format!("{:.6}", m.width(s)));
            for budget in WRAP_BUDGETS {
                let lines = wrap(s, &m, budget);
                row(&mut out, "wrap", fkey, &budget.to_string(), lines.join("\u{1f}"));
            }
            for budget in FIT_BUDGETS {
                row(&mut out, "fit", fkey, &budget.to_string(), fit(s, &m, budget));
            }
        }
    }
    for n in SHORTS {
        row(&mut out, "short", "-", &n.to_string(), short(n));
    }
    for (i, case) in as_text_cases().iter().enumerate() {
        row(&mut out, "as_text", "-", &format!("c{i}"), core_as_text(case));
    }
    for (r, g, b) in pack_vectors() {
        row(&mut out, "pack", "-", &format!("{r},{g},{b}"), pack_rgb565(r, g, b).to_string());
    }
    out
}
