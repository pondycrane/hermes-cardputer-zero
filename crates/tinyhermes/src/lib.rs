//! The `tinyhermes` binary: app loop, screens, prompts and exit/pause
//! handling. At P0 it is the gh0st-app spike: the frame layer goes through
//! the SDK, draws one line and exits (issue #10, §4 "SDK question").
//!
//! P1 brings the panel layer in ([`parity`] and the `panel-demo` target);
//! P2–P4 replace `spike` with the real client.

pub mod client;
pub mod parity;
pub mod render;
pub mod setup_render;
pub mod shell;
pub mod spike;

#[cfg(test)]
mod golden;
