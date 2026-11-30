//! The smallest gh0st-app page, as the SDK's own `hello` example: a title
//! and one line of text, then the app leaves. This is `//tinyhermes:hello`,
//! the P0 spike target (issue #10).
use tinyhermes::spike;

fn main() {
    spike::run("Hello", "TinyHermes P0: one line through gh0st-app, then exit.");
}
