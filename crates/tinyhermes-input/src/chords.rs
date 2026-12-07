//! The chord state machine: press/release tracking over EV_KEY events, and
//! the resolved action one press asks the app for — the port of
//! zeroagent's `on_keys` + `key()`.
//!
//! Shift and ctrl are held-state (updated on press *and* release), the rest
//! resolve on press only, autorepeat ignored — except Esc, where press/release
//! span is the whole point: a tap clears the input, a hold of [`ESC_HOLD_MS`]
//! is the exit. Fn is **not** tracked: the keypad driver resolves it in its own
//! keymap, so the app only ever sees the code fn produced.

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
    /// Shift-Tab: the reverse direction for the slash menu (issue #27); the
    /// app maps it to Tab's details toggle when no menu is open.
    ShiftTab,
    Esc,
    Quit,
}

/// ESC held this long exits (issue #10 §4: "ESC held 0.7 s to exit").
pub const ESC_HOLD_MS: u64 = 700;

/// The modifiers tracked as held state, for the app and the demo HUD.
///
/// There is no `fn` here: this keypad's driver swaps in its own keymap while
/// fn is held (`linux,keymap2` in the device tree), so fn never reaches the
/// input layer as a modifier — it arrives already resolved as `KEY_PAGEUP`,
/// `KEY_HOME`, `KEY_UP`… (see `README.md`, *Keys*).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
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
        // No fn chord lives here. On this device fn is resolved by the keypad
        // driver's second keymap, so `KEY_UP`/`KEY_PAGEUP`/`KEY_HOME` arrive as
        // themselves; the page/home actions below are what the glass sees.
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
            "KEY_TAB" => {
                if self.mods.shift {
                    Action::ShiftTab
                } else {
                    Action::Tab
                }
            }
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
