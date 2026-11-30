//! TinyHermes. At P0: the gh0st-app spike — one line on the panel, then
//! exit. The real app loop lands with P1–P4 (issue #10).

fn main() {
    tinyhermes::spike::run("TinyHermes", "hermes · ready");
}
