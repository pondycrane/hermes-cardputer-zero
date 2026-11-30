//! The checked-in golden comparison: the Rust [`crate::parity`] results
//! against the TSV the retired `tools/p1-dump-metrics.py` generated from
//! zeroagent + PIL. One row a line; a mismatch prints the first few and
//! fails. The goldens are frozen evidence now that the Python client is
//! retired (P6).

#[cfg(test)]
mod golden {
    use crate::parity;
    use tinyhermes_panel::font::FontStore;

    const GOLDEN: &str = include_str!("../../tinyhermes-panel/testdata/results.tsv");

    #[test]
    fn rust_matches_python_goldens() {
        let fonts = FontStore::load();
        let got = parity::results(&fonts);
        let want: Vec<&str> = GOLDEN.lines().collect();
        let got: Vec<&str> = got.lines().collect();
        assert_eq!(
            want.len(),
            got.len(),
            "row count differs (faces on this machine: {:?})",
            fonts.notes
        );
        let mut shown = 0;
        for (i, (w, g)) in want.iter().zip(got.iter()).enumerate() {
            if w != g {
                assert!(shown < 10, "more than 10 mismatches; first was row {}", i);
                eprintln!("row {i}:\n  python {w:?}\n  rust   {g:?}");
                shown += 1;
            }
        }
        assert_eq!(shown, 0, "{} golden rows differ", shown);
    }
}
