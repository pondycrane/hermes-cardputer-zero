//! The evdev read loop, keymap and sym-layer parse, shift/fn, chord state.
//! Never grabs the keypad: gh0st's rule is that an app must not, or Fn+K,
//! ESC held, the volume keys and the screen timeout stop working.
//!
//! P0 is the workspace skeleton; input is P2 (issue #10).
