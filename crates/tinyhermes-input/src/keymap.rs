//! The sym layer, parsed from the device keymap — zeroagent's
//! `load_sym_map()` and the #8 derivation reused, not re-derived.
//!
//! The DT keymap has no punctuation; the sym layer comes from the stock
//! `/usr/share/keymaps/tca8418_keypad_m5stack_keymap.map` (1593 B on this
//! device), which maps the sym keys' evdev codes (Japanese-input codes —
//! `KEY_HENKAN` 92 for `/`, `KEY_KP7` 71 for `-`, `KEY_RO` 89 for `|`, …)
//! to keysym names. Parsing it keeps the mapping on the device instead of
//! baked in: a missing, truncated or undecodable file yields an empty map
//! and the char layers remain the fallback, exactly as zeroagent's does.

use std::collections::BTreeMap;
use std::io;

/// The stock keymap path, last in the `--map` precedence chain.
pub const STOCK_KEYMAP: &str = "/usr/share/keymaps/tca8418_keypad_m5stack_keymap.map";

/// The keysym-name → char table from zeroagent's `KEYSYM`. The device file
/// only ever uses these names.
pub fn keysym_char(name: &str) -> Option<char> {
    Some(match name {
        "exclam" => '!',
        "at" => '@',
        "numbersign" => '#',
        "dollar" => '$',
        "percent" => '%',
        "asciicircum" => '^',
        "ampersand" => '&',
        "asterisk" => '*',
        "parenleft" => '(',
        "parenright" => ')',
        "asciitilde" => '~',
        "grave" => '`',
        "underscore" => '_',
        "minus" => '-',
        "plus" => '+',
        "equal" => '=',
        "bracketleft" => '[',
        "bracketright" => ']',
        "braceleft" => '{',
        "braceright" => '}',
        "semicolon" => ';',
        "colon" => ':',
        "apostrophe" => '\'',
        "quotedbl" => '"',
        "less" => '<',
        "greater" => '>',
        "backslash" => '\\',
        "bar" => '|',
        "comma" => ',',
        "period" => '.',
        "slash" => '/',
        "question" => '?',
        _ => return None,
    })
}

/// keycode → char for the sym layer, parsed from the device keymap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymMap {
    map: BTreeMap<u16, char>,
}

impl SymMap {
    /// Empty: the sym layer is gone, `char_for` remains the fallback.
    pub fn empty() -> SymMap {
        SymMap { map: BTreeMap::new() }
    }

    pub fn get(&self, code: u16) -> Option<char> {
        self.map.get(&code).copied()
    }

    /// Entries parsed (32 on the stock device file).
    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Iterate `(keycode, char)` in keycode order — the control socket's
    /// `{"cmd":"key"}` resolves a key NAME through the device map the same
    /// way the physical path does.
    pub fn iter(&self) -> impl Iterator<Item = (u16, char)> + '_ {
        self.map.iter().map(|(k, v)| (*k, *v))
    }

    /// The char the sym layer gives a key NAME, or `None` when the name is
    /// not a sym key (the builtin layers remain the fallback).
    pub fn char_for_name(&self, name: &str) -> Option<char> {
        self.map
            .iter()
            .find(|(code, _)| crate::keys::key_name(**code) == Some(name))
            .map(|(_, c)| *c)
    }
}

/// Parse the keymap text: `keycode <n> = <keysym> …`, `#` comments. A line
/// that is truncated, malformed or names an unknown keysym is skipped — the
/// rest still loads, and a truncated file degrades instead of failing.
pub fn parse_sym_map(text: &str) -> SymMap {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let line = line.splitn(2, '#').next().unwrap_or("").trim();
        if !line.starts_with("keycode ") {
            continue;
        }
        let (lhs, rhs) = match line.split_once('=') {
            Some(parts) => parts,
            None => continue,
        };
        // `keycode <n>`, with Python's `int()` leniency for a leading '+'.
        let code = match lhs
            .split_whitespace()
            .nth(1)
            .map(|s| s.trim_start_matches('+').parse::<u32>())
        {
            Some(Ok(code @ 0..=65535)) => code as u16,
            _ => continue,
        };
        let name = match rhs.split_whitespace().next() {
            Some(name) => name,
            None => continue,
        };
        if let Some(c) = keysym_char(name) {
            map.insert(code, c);
        }
    }
    SymMap { map }
}

/// [`parse_sym_map`] over the file at `path`. Missing, unreadable or
/// undecodable: an empty map and the client still starts, exactly as
/// zeroagent's `load_sym_map` does.
pub fn load_sym_map(path: &str) -> SymMap {
    match std::fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => parse_sym_map(&text),
            Err(_) => SymMap::empty(),
        },
        Err(_) => SymMap::empty(),
    }
}

/// `load_sym_map`, for logging why the layer is (not) there.
pub fn load_sym_map_or_err(path: &str) -> Result<SymMap, io::Error> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "keymap is not valid UTF-8")
            })?;
            Ok(parse_sym_map(&text))
        }
        Err(e) => Err(e),
    }
}

/// The keymap path for this run: `--map` > `APPLAUNCH_LINUX_KEYBOARD_MAP` >
/// the stock path (issue #10 §4's device-path decision).
pub fn keymap_path_from(explicit: Option<&str>, env: Option<&str>) -> String {
    explicit
        .map(str::to_owned)
        .or_else(|| env.map(str::to_owned))
        .unwrap_or_else(|| STOCK_KEYMAP.to_owned())
}

/// [`keymap_path_from`] against the real environment.
pub fn keymap_path(explicit: Option<&str>) -> String {
    keymap_path_from(
        explicit,
        std::env::var("APPLAUNCH_LINUX_KEYBOARD_MAP").ok().as_deref(),
    )
}
