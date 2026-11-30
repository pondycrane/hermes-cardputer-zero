//! Prints the Rust half of the P1 layout parity as the TSV the retired
//! `tools/p1-dump-metrics.py` produced. The two-sided diff
//! (`tools/test-p1-parity.py`) was retired with the Python client in P6; the
//! checked-in goldens are the reference. Build it on op4 (see the BUILD
//! target `panel_parity`); the faces come from the system paths the device
//! and the build host share.

fn main() {
    let fonts = tinyhermes_panel::font::FontStore::load();
    eprint!("fonts: {:?}\n", fonts.notes);
    print!("{}", tinyhermes::parity::results(&fonts));
}
