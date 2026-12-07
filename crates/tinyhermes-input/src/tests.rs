//! The host-side tests: the keymap parser against the real device file and
//! its fallbacks, the chord state machine over press/release/autorepeat
//! sequences, and the evdev record parser. No device needed — the golden
//! event files and the committed keymap carry everything.

use crate::chords::{Action, Modifiers, Tracker, ESC_HOLD_MS};
use crate::keymap::{keymap_path_from, keysym_char, parse_sym_map, SymMap, STOCK_KEYMAP};
use crate::keys::{char_for, key_name};
use crate::reader::{parse_events, Event};

/// The real keymap, verbatim from the Zero (see testdata/README.md).
const KEYMAP: &str = include_str!("../testdata/keymap.map");

// ── keymap parse ────────────────────────────────────────────────────────────

#[test]
fn real_device_keymap_yields_the_sym_layer() {
    let sym = parse_sym_map(KEYMAP);
    assert_eq!(sym.len(), 32);
    // The #8 derivation, reused: keycode 92 (KEY_HENKAN) is '/' — and with
    // it, the rest of the sym row the device defines.
    assert_eq!(sym.get(92), Some('/'));
    assert_eq!(sym.get(71), Some('-')); // KEY_KP7
    assert_eq!(sym.get(73), Some('=')); // KEY_KP9
    assert_eq!(sym.get(79), Some(';')); // KEY_KP1
    assert_eq!(sym.get(89), Some('|')); // KEY_RO
    assert_eq!(sym.get(86), Some('\\')); // KEY_102ND
    assert_eq!(sym.get(93), Some('?'));
    assert_eq!(sym.get(90), Some(','));
    assert_eq!(sym.get(91), Some('.'));
    // Plain-layer keycodes never carry a sym char on this device.
    assert_eq!(sym.get(30), None); // KEY_A
    assert_eq!(sym.get(57), None); // KEY_SPACE
}

#[test]
fn truncated_and_malformed_lines_are_skipped() {
    // Every truncation the device file could suffer, one line each; the
    // parser keeps what it can read, exactly as zeroagent's does.
    let sym = parse_sym_map(
        "# a comment-only file header
keycode 92 = slash
keycode 91 =
keycode 90
keycode
keycode abc = slash
keycode 89 = bar trailing-words-are-ignored
nonsense line
keycode 99999 = slash
keycode +88 = plus",
    );
    assert_eq!(sym.get(92), Some('/'));
    assert_eq!(sym.get(89), Some('|')); // rhs beyond the first token ignored
    assert_eq!(sym.get(88), Some('+')); // Python's int() allows a leading '+'
    assert_eq!(sym.get(91), None); // no rhs
    assert_eq!(sym.get(90), None); // no '=' at all
    assert_eq!(sym.len(), 3);
}

#[test]
fn empty_and_comment_only_files_are_empty() {
    assert_eq!(parse_sym_map(""), SymMap::empty());
    assert_eq!(parse_sym_map("# nothing but comments\n\n"), SymMap::empty());
    assert!(parse_sym_map("# comment\nkeycode 1 = esc\n").is_empty()); // unknown keysym
}

// ── path precedence ─────────────────────────────────────────────────────────

#[test]
fn keymap_path_precedence() {
    // --map > APPLAUNCH_LINUX_KEYBOARD_MAP > the stock path.
    assert_eq!(
        keymap_path_from(Some("/a"), Some("/b")),
        "/a"
    );
    assert_eq!(keymap_path_from(None, Some("/b")), "/b");
    assert_eq!(keymap_path_from(None, None), STOCK_KEYMAP);
}

// ── keysym + char layers ────────────────────────────────────────────────────

#[test]
fn keysym_table_covers_the_device_names() {
    for name in ["slash", "bar", "backslash", "semicolon", "question"] {
        assert!(keysym_char(name).is_some(), "{name}");
    }
    assert_eq!(keysym_char("nonsense"), None);
    assert_eq!(keysym_char(""), None);
}

#[test]
fn char_layers_match_zeroagent() {
    // letters: lower unshifted, upper shifted
    assert_eq!(char_for("KEY_A", false), Some('a'));
    assert_eq!(char_for("KEY_A", true), Some('A'));
    assert_eq!(char_for("KEY_Z", true), Some('Z'));
    // digits: shift gives the symbol, not the digit
    assert_eq!(char_for("KEY_7", false), Some('7'));
    assert_eq!(char_for("KEY_7", true), Some('&'));
    // plain punctuation
    assert_eq!(char_for("KEY_SPACE", false), Some(' '));
    assert_eq!(char_for("KEY_MINUS", false), Some('-'));
    assert_eq!(char_for("KEY_LEFTBRACE", false), Some('['));
    // shifted punctuation
    assert_eq!(char_for("KEY_MINUS", true), Some('_'));
    assert_eq!(char_for("KEY_SLASH", true), Some('?'));
    // control keys type nothing
    assert_eq!(char_for("KEY_ENTER", false), None);
    assert_eq!(char_for("KEY_TAB", false), None);
    assert_eq!(char_for("KEY_BACKSPACE", false), None);
    assert_eq!(char_for("", false), None);
}

#[test]
fn keycode_names_resolve() {
    assert_eq!(key_name(92), Some("KEY_HENKAN"));
    assert_eq!(key_name(30), Some("KEY_A"));
    assert_eq!(key_name(464), Some("KEY_FN"));
    assert_eq!(key_name(12345), None);
}

// ── chord state machine ─────────────────────────────────────────────────────

fn press(t: &mut Tracker, code: u16, now_ms: u64) -> Option<Action> {
    t.on_event(code, 1, now_ms)
}

fn release(t: &mut Tracker, code: u16, now_ms: u64) -> Option<Action> {
    t.on_event(code, 0, now_ms)
}

#[test]
fn typing_letters_and_shift() {
    let mut t = Tracker::new(SymMap::empty());
    assert_eq!(press(&mut t, 30, 0), Some(Action::Char('a')));
    press(&mut t, 42, 1);
    assert_eq!(press(&mut t, 30, 2), Some(Action::Char('A')));
    release(&mut t, 42, 3);
    assert_eq!(press(&mut t, 30, 4), Some(Action::Char('a')));
    // The held-state getters agree with what happened.
    assert_eq!(t.modifiers(), &Modifiers { shift: false, ctrl: false });
}

#[test]
fn autorepeat_is_ignored_for_keys_but_not_for_modifiers() {
    let mut t = Tracker::new(SymMap::empty());
    press(&mut t, 30, 0);
    assert_eq!(t.on_event(30, 2, 10), None); // KEY_A repeats: nothing
    // A repeating shift re-asserts the held state either way.
    press(&mut t, 42, 20);
    t.on_event(42, 2, 30);
    assert!(t.modifiers().shift);
    t.on_event(42, 0, 40);
    assert!(!t.modifiers().shift);
    // Esc autorepeat never resolves an action and never clears the hold.
    press(&mut t, 1, 50); // Esc down
    assert_eq!(t.on_event(1, 2, 760), None); // repeats past the threshold
    assert!(t.esc_down());
}

#[test]
fn sym_layer_wins_over_shift() {
    let sym = parse_sym_map(KEYMAP);
    let mut t = Tracker::new(sym);
    // 92 unshifted types '/', shift held or not — sym keys are
    // single-purpose on this device (zeroagent's deliberate precedence).
    assert_eq!(press(&mut t, 92, 0), Some(Action::Char('/')));
    press(&mut t, 42, 1);
    assert_eq!(press(&mut t, 92, 2), Some(Action::Char('/')));
    // KEY_LEFTBRACE is in the sym map too ('!'), so its SHIFTED '{' is dead:
    assert_eq!(press(&mut t, 26, 3), Some(Action::Char('!')));
    // …while a keycode outside the map takes the char layers.
    assert_eq!(press(&mut t, 30, 4), Some(Action::Char('A')));
}

#[test]
fn ctrl_c_quits_and_only_c() {
    let mut t = Tracker::new(SymMap::empty());
    press(&mut t, 29, 0); // KEY_LEFTCTRL down
    assert_eq!(press(&mut t, 46, 10), Some(Action::Quit)); // KEY_C
    assert_eq!(t.on_event(46, 2, 20), None); // autorepeat of C: no double quit
    release(&mut t, 29, 30); // ctrl up
    assert_eq!(press(&mut t, 46, 40), Some(Action::Char('c')));
}

#[test]
fn numpad_and_delete_aliases() {
    let mut t = Tracker::new(SymMap::empty());
    assert_eq!(press(&mut t, 96, 0), Some(Action::Enter)); // KEY_KPENTER
    assert_eq!(press(&mut t, 111, 1), Some(Action::Backspace)); // KEY_DELETE
    release(&mut t, 111, 2);
    assert_eq!(t.on_event(111, 0, 3), None); // release: nothing
}

#[test]
fn nav_and_tab_resolve() {
    let mut t = Tracker::new(SymMap::empty());
    assert_eq!(press(&mut t, 103, 0), Some(Action::Up));
    assert_eq!(press(&mut t, 108, 1), Some(Action::Down));
    assert_eq!(press(&mut t, 105, 2), Some(Action::Left));
    assert_eq!(press(&mut t, 106, 3), Some(Action::Right));
    assert_eq!(press(&mut t, 15, 4), Some(Action::Tab));
    // Shift held turns Tab into the reverse chord (issue #27's menu).
    press(&mut t, 42, 5); // KEY_LEFTSHIFT
    assert_eq!(press(&mut t, 15, 6), Some(Action::ShiftTab));
    release(&mut t, 42, 7);
    assert_eq!(press(&mut t, 15, 8), Some(Action::Tab));
}

#[test]
fn page_home_end_and_arrows_resolve() {
    let mut t = Tracker::new(SymMap::empty());
    assert_eq!(press(&mut t, 104, 0), Some(Action::PageUp)); // KEY_PAGEUP, fn+L
    assert_eq!(press(&mut t, 109, 1), Some(Action::PageDown)); // KEY_PAGEDOWN, fn+M
    assert_eq!(press(&mut t, 102, 2), Some(Action::Home)); // KEY_HOME, fn+K
    assert_eq!(press(&mut t, 107, 3), Some(Action::End)); // KEY_END, fn+N
    // The keypad has no arrows either: fn+F/fn+X reach these as themselves.
    assert_eq!(press(&mut t, 103, 4), Some(Action::Up)); // KEY_UP, fn+F
    assert_eq!(press(&mut t, 108, 5), Some(Action::Down)); // KEY_DOWN, fn+X
    assert_eq!(press(&mut t, 105, 6), Some(Action::Left)); // KEY_LEFT, fn+Z
    assert_eq!(press(&mut t, 106, 7), Some(Action::Right)); // KEY_RIGHT, fn+C
    // A bare KEY_FN never arrives on this device, and if one did it must not
    // turn an arrow into a page jump — fn is the driver's, not ours.
    press(&mut t, 464, 8);
    assert_eq!(press(&mut t, 103, 9), Some(Action::Up));
    release(&mut t, 464, 10);
}

#[test]
fn esc_tap_clears_and_hold_exits() {
    let mut t = Tracker::new(SymMap::empty());
    // A tap (release before the threshold) is an Esc action.
    press(&mut t, 1, 0);
    assert_eq!(t.esc_held_ms(300), Some(300));
    assert_eq!(release(&mut t, 1, 300), Some(Action::Esc));
    assert!(!t.esc_down());
    // Held past 700 ms: the tracker reports the hold honestly (the exit
    // decision is the loop's); the eventual release resolves nothing.
    press(&mut t, 1, 1000);
    assert_eq!(t.esc_held_ms(1000 + ESC_HOLD_MS - 1), Some(ESC_HOLD_MS - 1));
    assert_eq!(t.esc_held_ms(1000 + ESC_HOLD_MS), Some(ESC_HOLD_MS));
    assert_eq!(release(&mut t, 1, 2000), None);
    // And the tracker is ready for another tap.
    assert_eq!(t.esc_held_ms(3000), None);
}

#[test]
fn only_shift_and_ctrl_track_as_modifiers() {
    let mut t = Tracker::new(SymMap::empty());
    assert_eq!(t.modifiers(), &Modifiers { shift: false, ctrl: false });
    press(&mut t, 464, 0); // KEY_FN — the driver owns this; nothing to track
    assert_eq!(t.modifiers(), &Modifiers { shift: false, ctrl: false });
    release(&mut t, 464, 1);
    // An unknown code resolves to nothing, as zeroagent's unresolvable names.
    assert_eq!(press(&mut t, 9999, 2), None);
}

#[test]
fn empty_sym_map_still_types_the_char_layers() {
    // Missing keymap: the client still starts and the plain layer works.
    let mut t = Tracker::new(SymMap::empty());
    assert_eq!(press(&mut t, 92, 0), None); // no '/' without the map
    assert_eq!(press(&mut t, 30, 1), Some(Action::Char('a')));
}

// ── evdev record parser ─────────────────────────────────────────────────────

fn synth_record(type_: u16, code: u16, value: i32) -> Vec<u8> {
    let tv = std::mem::size_of::<libc::timeval>();
    let mut rec = vec![0u8; tv + 8];
    rec[tv..tv + 2].copy_from_slice(&type_.to_le_bytes());
    rec[tv + 2..tv + 4].copy_from_slice(&code.to_le_bytes());
    rec[tv + 4..tv + 8].copy_from_slice(&value.to_le_bytes());
    rec
}

#[test]
fn event_records_parse_and_filter() {
    let key_a = synth_record(1, 30, 1); // EV_KEY press
    let rel = synth_record(1, 30, 0);
    let syn = synth_record(0, 0, 0); // EV_SYN: filtered
    let mut buf = key_a.clone();
    buf.extend_from_slice(&syn);
    buf.extend_from_slice(&rel);
    buf.extend_from_slice(&[0xEE; 5]); // a short trailing read: ignored
    assert_eq!(
        parse_events(&buf),
        vec![Event { code: 30, value: 1 }, Event { code: 30, value: 0 }]
    );
    assert_eq!(parse_events(&[]), vec![]);
    assert_eq!(parse_events(&[0xEE; 3]), vec![]); // shorter than one record
}

#[test]
fn version_is_set() {
    assert!(!crate::VERSION.is_empty());
}
