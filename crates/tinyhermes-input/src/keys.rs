//! The Linux keycodes the keypad emits, spelled the way `evdev.ecodes`
//! spells them, and the two builtin char layers ([`PLAIN`]/[`SHIFTED`]) —
//! the port of zeroagent's `char_for()`.
//!
//! Hand-rolled, not a crate: the codes are frozen kernel ABI and the port
//! convention is hand-rolled tables over new dependencies. Unknown codes
//! resolve to [`key_name`] `None` and are ignored, exactly as zeroagent's
//! `on_keys` skips names it cannot resolve.

/// The evdev name for a keycode, or `None` when we do not know it —
/// `evdev.ecodes.bytype[EV_KEY]` in zeroagent. Aliased codes
/// (`KEY_HANGEUL`/`KEY_HANGUEL`, …) resolve to their first spelling.
pub fn key_name(code: u16) -> Option<&'static str> {
    Some(match code {
        1 => "KEY_ESC",
        2 => "KEY_1",
        3 => "KEY_2",
        4 => "KEY_3",
        5 => "KEY_4",
        6 => "KEY_5",
        7 => "KEY_6",
        8 => "KEY_7",
        9 => "KEY_8",
        10 => "KEY_9",
        11 => "KEY_0",
        12 => "KEY_MINUS",
        13 => "KEY_EQUAL",
        14 => "KEY_BACKSPACE",
        15 => "KEY_TAB",
        16 => "KEY_Q",
        17 => "KEY_W",
        18 => "KEY_E",
        19 => "KEY_R",
        20 => "KEY_T",
        21 => "KEY_Y",
        22 => "KEY_U",
        23 => "KEY_I",
        24 => "KEY_O",
        25 => "KEY_P",
        26 => "KEY_LEFTBRACE",
        27 => "KEY_RIGHTBRACE",
        28 => "KEY_ENTER",
        29 => "KEY_LEFTCTRL",
        30 => "KEY_A",
        31 => "KEY_S",
        32 => "KEY_D",
        33 => "KEY_F",
        34 => "KEY_G",
        35 => "KEY_H",
        36 => "KEY_J",
        37 => "KEY_K",
        38 => "KEY_L",
        39 => "KEY_SEMICOLON",
        40 => "KEY_APOSTROPHE",
        41 => "KEY_GRAVE",
        42 => "KEY_LEFTSHIFT",
        43 => "KEY_BACKSLASH",
        44 => "KEY_Z",
        45 => "KEY_X",
        46 => "KEY_C",
        47 => "KEY_V",
        48 => "KEY_B",
        49 => "KEY_N",
        50 => "KEY_M",
        51 => "KEY_COMMA",
        52 => "KEY_DOT",
        53 => "KEY_SLASH",
        54 => "KEY_RIGHTSHIFT",
        55 => "KEY_KPASTERISK",
        56 => "KEY_LEFTALT",
        57 => "KEY_SPACE",
        58 => "KEY_CAPSLOCK",
        59 => "KEY_F1",
        60 => "KEY_F2",
        61 => "KEY_F3",
        62 => "KEY_F4",
        63 => "KEY_F5",
        64 => "KEY_F6",
        65 => "KEY_F7",
        66 => "KEY_F8",
        67 => "KEY_F9",
        68 => "KEY_F10",
        69 => "KEY_NUMLOCK",
        70 => "KEY_SCROLLLOCK",
        71 => "KEY_KP7",
        72 => "KEY_KP8",
        73 => "KEY_KP9",
        74 => "KEY_KPMINUS",
        75 => "KEY_KP4",
        76 => "KEY_KP5",
        77 => "KEY_KP6",
        78 => "KEY_KPPLUS",
        79 => "KEY_KP1",
        80 => "KEY_KP2",
        81 => "KEY_KP3",
        82 => "KEY_KP0",
        83 => "KEY_KPDOT",
        85 => "KEY_ZENKAKUHANKAKU",
        86 => "KEY_102ND",
        87 => "KEY_F11",
        88 => "KEY_F12",
        89 => "KEY_RO",
        90 => "KEY_KATAKANA",
        91 => "KEY_HIRAGANA",
        92 => "KEY_HENKAN",
        93 => "KEY_KATAKANAHIRAGANA",
        94 => "KEY_MUHENKAN",
        95 => "KEY_KPJPCOMMA",
        96 => "KEY_KPENTER",
        97 => "KEY_RIGHTCTRL",
        98 => "KEY_KPSLASH",
        99 => "KEY_SYSRQ",
        100 => "KEY_RIGHTALT",
        102 => "KEY_HOME",
        103 => "KEY_UP",
        104 => "KEY_PAGEUP",
        105 => "KEY_LEFT",
        106 => "KEY_RIGHT",
        107 => "KEY_END",
        108 => "KEY_DOWN",
        109 => "KEY_PAGEDOWN",
        110 => "KEY_INSERT",
        111 => "KEY_DELETE",
        122 => "KEY_HANGEUL",
        123 => "KEY_HANJA",
        125 => "KEY_LEFTMETA",
        126 => "KEY_RIGHTMETA",
        // Real Linux code, kept for parity — this keypad's driver resolves fn
        // in its own keymap and never emits it (it is absent from
        // `/sys/class/input/event3/device/capabilities/key`).
        464 => "KEY_FN",
        _ => return None,
    })
}

/// The unshifted char layer: `PLAIN` in zeroagent.
const PLAIN: &[(&str, char)] = &[
    ("KEY_SPACE", ' '),
    ("KEY_DOT", '.'),
    ("KEY_COMMA", ','),
    ("KEY_SLASH", '/'),
    ("KEY_MINUS", '-'),
    ("KEY_EQUAL", '='),
    ("KEY_APOSTROPHE", '\''),
    ("KEY_SEMICOLON", ';'),
    ("KEY_LEFTBRACE", '['),
    ("KEY_RIGHTBRACE", ']'),
    ("KEY_BACKSLASH", '\\'),
    ("KEY_GRAVE", '`'),
];

/// The shifted char layer: `SHIFTED` in zeroagent. Without it only lowercase
/// letters and unshifted punctuation are typeable. Entries whose keycodes are
/// also in the device sym map (`{` on KEY_LEFTBRACE, `|` on KEY_BACKSLASH…)
/// are dead here — the sym layer wins first, deliberately (see
/// `chords::Tracker`); the table stays for parity.
const SHIFTED: &[(&str, char)] = &[
    ("KEY_1", '!'),
    ("KEY_2", '@'),
    ("KEY_3", '#'),
    ("KEY_4", '$'),
    ("KEY_5", '%'),
    ("KEY_6", '^'),
    ("KEY_7", '&'),
    ("KEY_8", '*'),
    ("KEY_9", '('),
    ("KEY_0", ')'),
    ("KEY_MINUS", '_'),
    ("KEY_EQUAL", '+'),
    ("KEY_LEFTBRACE", '{'),
    ("KEY_RIGHTBRACE", '}'),
    ("KEY_BACKSLASH", '|'),
    ("KEY_SEMICOLON", ':'),
    ("KEY_APOSTROPHE", '"'),
    ("KEY_GRAVE", '~'),
    ("KEY_COMMA", '<'),
    ("KEY_DOT", '>'),
    ("KEY_SLASH", '?'),
];

fn table_char(table: &[(&str, char)], name: &str) -> Option<char> {
    table
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| *c)
}

/// The char a key name types, ported from zeroagent's `char_for()`:
/// shift layer first, then the plain layer, then `KEY_<c>` names whose last
/// character is a digit or letter (letters shift to upper case).
pub fn char_for(name: &str, shift: bool) -> Option<char> {
    if name.is_empty() {
        return None;
    }
    if shift {
        if let Some(c) = table_char(SHIFTED, name) {
            return Some(c);
        }
    }
    if let Some(c) = table_char(PLAIN, name) {
        return Some(c);
    }
    if name.len() == 5 && name.starts_with("KEY_") {
        let c = name.as_bytes()[4];
        if c.is_ascii_digit() {
            return Some(c as char);
        }
        if c.is_ascii_alphabetic() {
            return Some(if shift {
                c.to_ascii_uppercase() as char
            } else {
                c.to_ascii_lowercase() as char
            });
        }
    }
    None
}
