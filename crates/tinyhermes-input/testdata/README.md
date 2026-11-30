# Device keymap fixture

`keymap.map` is `/usr/share/keymaps/tca8418_keypad_m5stack_keymap.map`
copied verbatim from the Zero (`192.168.50.132`, 1593 B), sha256
`ac70eb97e9324a17c60d238f76ff90a3efb154f6bb026650ba78ced0c5b9896c`.

It is the sym layer's source: the sym keys arrive as Japanese-input evdev
codes (`KEY_HENKAN` 92 for `/`, `KEY_KP7` 71 for `-`, `KEY_KP9` 73 for `=`,
`KEY_KP1` 79 for `;`, `KEY_RO` 89 for `|`, `KEY_102ND` 86 for `\`, …) and
this file maps them to keysym names. The parser tests assert the real
file's shape — 32 keycode entries, `SYM[92] == '/'` — not a paraphrase, so
a device-side change of the table is caught here first.

Fetched by the worker on 2026-11-30; no secrets in the file (it is a stock
system keymap).
