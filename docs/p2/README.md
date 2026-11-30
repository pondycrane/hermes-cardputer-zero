# P2 — input

Phase P2 of issue #10: the port of the input layer into
`crates/tinyhermes-input` — the evdev read loop, the keymap sym-layer
parse, shift/fn/ctrl chord state, the Esc-held exit and `SIGTERM` cleanup —
with the host-side tests and the on-device evidence.

## What exists

- **`reader`** — the keypad devices opened `O_RDONLY|O_NONBLOCK|O_CLOEXEC`
  and `poll`ed with a timeout (50 ms in the demo, which is also the caret
  tick). `EV_KEY` events are parsed out of the raw `input_event` records
  (record size derived from `sizeof(timeval)`, not hardcoded); a hung-up or
  vanished device is dropped and the loop carries on. **No `EVIOCGRAB`
  anywhere** — the grep over `crates/` and `spike/` shows it only in
  comments and one log string naming the rule. The Python client grabs the
  keypad when no gh0st shell runs; that is the deliberate behaviour change
  (issue #10 §4): grabbing kills Fn+K, ESC-held, the volume keys and the
  screen timeout.
- **`keymap`** — the sym layer parsed from the stock
  `/usr/share/keymaps/tca8418_keypad_m5stack_keymap.map` (1593 B), reusing
  the #8 derivation (`keycode 92` → keysym `slash` → `'/'`) instead of
  baking a table in. Missing, unreadable, undecodable or truncated file:
  the parser keeps what it can read; a wholly missing file yields an empty
  map and the client still starts, exactly as zeroagent's `load_sym_map`
  does. Path precedence: `--map` > `APPLAUNCH_LINUX_KEYBOARD_MAP` > the
  stock path. The real device file is committed as
  `crates/tinyhermes-input/testdata/keymap.map` (provenance in
  `testdata/README.md`), so the tests assert the real table — 32 entries,
  `SYM[92] == '/'` — not a paraphrase.
- **`keys`** — the frozen kernel keycode ABI and zeroagent's builtin
  `PLAIN`/`SHIFTED` char layers, hand-rolled (no `evdev` crate).
- **`chords`** — the press/release state machine: shift/ctrl/fn are held
  state updated on press *and* release (autorepeat re-asserts), keys
  resolve on press only, autorepeat ignored — zeroagent's rules, plus Esc
  handling the Python client delegated to the shell: a tap (< 0.7 s)
  clears the input, a hold of `ESC_HOLD_MS = 700` is the exit. Sym-first
  precedence is kept deliberately (the sym keys are single-purpose on this
  device; the shifted `{`/`|`/… are dead here, as zeroagent's comment
  says). Ctrl+C resolves to quit before char resolution.
- **`signals`** — `SIGTERM`/`SIGINT` into an atomic flag; the handler does
  nothing else, and `poll` (never restarted across a signal) wakes the
  loop to clean up and exit 0.
- Targets: `//crates/tinyhermes:input_demo` (the device demo),
  `//crates/tinyhermes-input:tinyhermes_input_test` (host tests). The app
  loop that consumes `Action` for real is P4.

## Host-side tests (no device)

`bazel test //crates/tinyhermes-input:tinyhermes_input_test
--config=remote --config=zero` — 18 tests, all passing:

- the keymap parser against the **real device keymap** (32 entries,
  `SYM[92] == '/'`, `SYM[71] == '-'`, `SYM[89] == '|'`, `SYM[86] == '\\'`,
  …), and the fallbacks: truncated lines (`keycode 91 =` with no rhs, a
  bare `keycode`, a non-numeric code), comment-only and empty files,
  out-of-range codes, a leading-`+` code (Python `int()` leniency).
- the chord state machine: letters/digits/shift/autorepeat, sym-first
  precedence (shift ignored on sym keys), ctrl+C quit (autorepeat does not
  double-quit, release restores `c`), `KEY_KPENTER`→Enter and
  `KEY_DELETE`→Backspace aliases, nav keys, Tab, the Esc tap vs the
  0.7 s hold across an injected monotonic clock, fn as a modifier, unknown
  codes, the empty-map fallback.
- the evdev record parser: synthesized buffers with a foreign `EV_SYN`
  record and a short trailing read, and the path precedence for `--map`.

## On the device (192.168.50.132)

`//crates/tinyhermes:input_demo` (static musl, 1 265 336 B, built on op4
with `--config=remote --config=zero --config=release`), run with
`APPLaunch.service` stopped and restarted after — the home screen after
the run: ![home restored](input-home-restored.png).

- **Live read loop** (no replay): opened **5 evdev devices**
  (`/dev/input/event0..4`, including the tca8418c keypad on `event3`),
  read-only, non-blocking, poll 50 ms, no grab, loop running; then
  `SIGTERM` → **exit 0**, pidfile and socket unlinked.
- **Typing, injected**: the device's `/dev/uinput` is root-owned `0600`
  and there is no sudo on the Zero, so no uinput device can be created;
  the events are driven into the input layer directly
  (`input-demo --replay`, scripts committed under `replay/`) through the
  same tracker, renderer and exits. **This is injected evidence, not
  physical typing.** The capture: ![typing](input-typing-device.png) —
  `ESC tap` (cleared, did not exit), typed `rust `, `inputt` → backspace
  → `input`, shift layer `&`/`@`, sym layer `/ - = ; | \`, arrows
  (scroll 1), Tab toggling the hints row — and the HUD showing
  `shift:on` held at capture time.
- **`SIGTERM` cleanup**: the same run, finished with SIGTERM —
  ![sigterm](input-sigterm-device.png) — `last: SIGTERM — cleaned up`,
  exit 0, `ls` confirms no `/tmp/tinyhermes-input-demo.pid` and no
  `/tmp/tinyhermes-input-demo.sock` afterwards. The demo binds a datagram
  socket at the path the real control socket will use, so the
  "no leftover socket" half of the phase's exit criterion is exercised
  now; the protocol itself is P4.
- **ESC-held exit**: `--replay p2-esc-exit.txt` (ESC pressed, never
  released) — the demo exits **0** on its own at the 0.7 s hold, leaving
  ![esc exit](input-esc-exit-device.png) on the panel, no process, no
  pidfile, no socket.

## NOT VERIFIED

- **Physical keypad typing is unverified.** Every event above was injected
  (`--replay`); the worker cannot press the keys. The physical path is the
  same tracker — only the reader differs — and the live read loop was
  shown open and polling on the real devices, but the human's hands are
  the only source of a physical keypress: physical typing, physical
  ESC-held and Fn behaviour are the requester's to confirm.
- gh0st-shell coexistence (the shell reading `event3` while we also do)
  was not exercised with the shell running: the demo needs the panel, the
  shell owns it. Nothing is grabbed, so both readers are expected to
  coexist; confirming is a human hands-on run.
