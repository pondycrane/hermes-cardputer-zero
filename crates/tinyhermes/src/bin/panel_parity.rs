//! Prints the Rust half of the P1 layout parity as the TSV
//! `tools/p1-dump-metrics.py` produces; `tools/test-p1-parity.py` diffs the
//! two. Build it on op4 (see the BUILD target `panel_parity`); the faces
//! come from the system paths the device and the build host share.

fn main() {
    let fonts = tinyhermes_panel::font::FontStore::load();
    eprint!("fonts: {:?}\n", fonts.notes);
    print!("{}", tinyhermes::parity::results(&fonts));
}
