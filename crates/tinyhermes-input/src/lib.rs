//! The evdev read loop, keymap and sym-layer parse, shift/fn and chord
//! state — phase P2 of issue #10.
//!
//! The pieces:
//!
//! - [`reader`] opens the keypad devices non-blocking and `poll`s them;
//!   **never grabs**: there is no `EVIOCGRAB` in this crate, because the
//!   gh0st rule is that an app must not, or Fn+K, ESC held, the volume keys
//!   and the screen timeout stop working (issue #10 §4).
//! - [`keymap`] parses the stock device keymap into the sym layer, reusing
//!   the #8 derivation (`keycode 92` → keysym `slash` → `'/'`) rather than
//!   baking a table in.
//! - [`keys`] names keycodes and ports zeroagent's builtin `PLAIN`/
//!   `SHIFTED` char layers.
//! - [`chords`] is the press/release state machine: shift/ctrl/fn held
//!   state, sym-first char resolution, Esc tap vs the 700 ms held exit.
//! - [`signals`] turns `SIGTERM`/`SIGINT` into a flag the loop checks.
//!
//! The app loop that consumes [`chords::Action`] is the binary's job
//! (`//crates/tinyhermes:input_demo`); the real screens land with P4.

pub mod chords;
pub mod keymap;
pub mod keys;
pub mod reader;
pub mod signals;

/// The crate's version, for the demo's HUD and logs.
pub const VERSION: &str = "0.1.0";

/// Test data: the device keymap (committed so the parser's tests run
/// against the real thing, not a paraphrase) and the golden event files.
#[cfg(test)]
mod tests;
