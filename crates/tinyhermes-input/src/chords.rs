//! The chord state machine: press/release tracking over EV_KEY events, and
//! the resolved action one press asks the app for — the port of
//! zeroagent's `on_keys` + `key()`.
//!
//! Shift, ctrl and fn are held-state (updated on press *and* release), the
//! rest resolve on press only, autorepeat ignored — except Esc, where
//! press/release span is the whole point: a tap clears the input, a hold of
//! [`ESC_HOLD_MS`] is the exit.

use crate::keymap::SymMap;
use crate::keys::{char_for, key_name};

/// What one resolved key press asks the app to do — zeroagent's `key()`
/// branches, named. `Esc` is a tap (clear the input); the held exit is the
/// loop's decision, not an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Char(char),
    Enter,
    Backspace,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Left,
    Right,
    Tab,
    Esc,
    Quit,
}

/// ESC held this long exits (issue #10 §4: "ESC held 0.7 s to exit").
pub const ESC_HOLD_MS: u64 = 700;

/// The modifiers tracked as held state, for the app and the demo HUD.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub fn_key: bool,
}

/// The state one keypad (or one replay) feeds.
pub struct Tracker {
    sym: SymMap,
    mods: Modifiers,
    /// When ESC went down, in the caller's monotonic ms — `None` when up.
    esc_since: Option<u64>,
}

impl Tracker {
    /// Track with the device's sym map; empty when the keymap is missing
    /// and the builtin char layers remain the fallback.
    pub fn new(sym: SymMap) -> Tracker {
        Tracker { sym, mods: Modifiers::default(), esc_since: None }
    }

    pub fn modifiers(&self) -> &Modifiers {
        &self.mods
    }

    /// How long ESC has been down, in ms, when it is down at `now_ms`.
    pub fn esc_held_ms(&self, now_ms: u64) -> Option<u64> {
        self.esc_since.map(|t| now_ms.saturating_sub(t))
    }

    /// Whether ESC is currently down (the loop polls [`Self::esc_held_ms`]).
    pub fn esc_down(&self) -> bool {
        self.esc_since.is_some()
    }

    /// Feed one EV_KEY event: `value` 0 = release, 1 = press, 2 =
    /// autorepeat; `now_ms` the caller's monotonic clock. Returns the
    /// resolved action, or `None` for anything the app should ignore.
    pub fn on_event(&mut self, code: u16, value: i32, now_ms: u64) -> Option<Action> {
        let name = key_name(code)?;

        // Held state first, press and release alike — and autorepeat of a
        // modifier only re-asserts it, exactly as zeroagent's
        // `self.shift = ev.value != 0` does.
        match name {
            "KEY_LEFTSHIFT" | "KEY_RIGHTSHIFT" => {
                self.mods.shift = value != 0;
                return None;
            }
            "KEY_LEFTCTRL" | "KEY_RIGHTCTRL" => {
                self.mods.ctrl = value != 0;
                return None;
            }
            "KEY_FN" => {
                self.mods.fn_key = value != 0;
                return None;
            }
            "KEY_ESC" => {
                return match value {
                    1 => {
                        self.esc_since = Some(now_ms);
                        None
                    }
                    0 => {
                        let held = self.esc_since.take().map_or(0, |t| now_ms.saturating_sub(t));
                        if held < ESC_HOLD_MS {
                            Some(Action::Esc) // a tap: clear the input
                        } else {
                            None // the hold already exited; the release is spent
                        }
                    }
                    _ => None, // autorepeat says still held; nothing to resolve
                };
            }
            _ => {}
        }

        // Press only (2 = autorepeat), as zeroagent's `ev.value != 1`.
        if value != 1 {
            return None;
        }
        // Ctrl+C quits before any char resolution, as zeroagent's
        // `self.ctrl and name == "KEY_C"`.
        if self.mods.ctrl && name == "KEY_C" {
            return Some(Action::Quit);
        }
        // A numpad Enter is Enter; Delete deletes like Backspace.
        let name = match name {
            "KEY_KPENTER" => "KEY_ENTER",
            "KEY_DELETE" => "KEY_BACKSPACE",
            n => n,
        };
        // The Cardputer keypad has no dedicated page/home keys: fn+arrow is
        // the reachable chord (issue #21 §4.4). Dedicated codes still
        // resolve below, for a keymap that does advertise them.
        if self.mods.fn_key {
            match name {
                "KEY_UP" => return Some(Action::PageUp),
                "KEY_DOWN" => return Some(Action::PageDown),
                "KEY_LEFT" => return Some(Action::Home),
                "KEY_RIGHT" => return Some(Action::End),
                _ => {}
            }
        }
        let action = match name {
            "KEY_ENTER" => Action::Enter,
            "KEY_BACKSPACE" => Action::Backspace,
            "KEY_UP" => Action::Up,
            "KEY_DOWN" => Action::Down,
            "KEY_PAGEUP" => Action::PageUp,
            "KEY_PAGEDOWN" => Action::PageDown,
            "KEY_HOME" => Action::Home,
            "KEY_END" => Action::End,
            "KEY_LEFT" => Action::Left,
            "KEY_RIGHT" => Action::Right,
            "KEY_TAB" => Action::Tab,
            _ => {
                // SYM-first precedence is deliberate: the device keymap gives
                // exactly one char per keycode (keycode 92 = '/'), so the sym
                // keys are single-purpose and shift is ignored for them. The
                // SHIFTED entries whose keycodes are also in SYM
                // (KEY_LEFTBRACE "{", KEY_BACKSLASH "|"…) are dead on this
                // device — every one of those chars also has a dedicated sym
                // key. Do not "restore" shift behaviour here.
                if let Some(c) = self.sym.get(code) {
                    Action::Char(c)
                } else if let Some(c) = char_for(name, self.mods.shift) {
                    Action::Char(c)
                } else {
                    return None;
                }
            }
        };
        Some(action)
    }
}
