# P4 — app parity

Phase P4 of issue #10: the binary becomes the client. The app model lands
in `crates/tinyhermes-core` (blocks, the event reducer, session flows,
slash commands, the picker, `last_session`, the control socket), the
`tinyhermes` binary renders it on the panel and drives it from the keypad
and the control socket, and `tools/test-session-flow.py` was ported with
the same scenario names (the Python original was retired in P6).

## What exists

- **`core::blocks`** — the block store (`new_block`/`add_chunk`/`set_text`
  with the 4096-char per-block and 240-block transcript caps) and the two
  payload reducers that keep a tool call to one row: `tool_failed`
  (a failed terminal command is encoded inside `result` as a JSON string
  with `exit_code`/`error`) and `tool_result_text` (`summary` →
  `result_text` → the parsed `result`'s `error`/`output`/`exit_code` →
  the flattened dump). `as_text` routes through the P1-era
  Python-shaped coercion, so a list-typed `content` prints like
  `json.dumps`, never a crash.
- **`core::app`** — `zeroagent`'s `App`, behind a `Link` trait for its
  outbound calls. The reducer covers `message.start/delta/interim/
  complete`, `thinking.delta`/`reasoning.delta`/`reasoning.available`
  (buffered even when Tab hides reasoning), `tool.generating/start/
  complete` (the generating placeholder becomes the real row; a re-sent
  start updates instead of duplicating; a result with no matching start
  still gets a row), `session.usage`, `error`, `session.reclaimed`,
  `agent.step`, `approval.request`/`clarify.request` **and** the inline
  server-request form of the same prompts (answered with
  `approval.respond`/`clarify.respond` or the JSON-RPC id; anything else
  answered `-32601`, never `{}`). Tool rows render with the status mark
  and failed tools in RED. The prompt bar: digits pick, Enter confirms;
  typed text answers a clarify, and free text offered to an approval is
  coerced to `deny` (never an answer the server did not offer).
- **Session identity** — the rules the issue calls out: a `local-…` id is
  a store key, not a bug. `session_id` (runtime) is what `prompt.submit`
  wants; `stored_session_id`/`session_key`/`resumed` (store keys) are
  what `session.list` rows carry, what the picker filters on and what
  `remember_session` persists — a reply with no store key keeps the one
  `session.list` already validated. The startup resume-check resumes
  only a row that still carries the stored id; an unknown id clears the
  file and creates; a list at its 100-row cap makes absence inconclusive
  and the resume's own `not_found` path clears the file. Resuming a live
  session's stored key answers `runtime_coordination_required` → the
  `session busy · new session` note plus the `session.create` fallback.
  One handler covers all five watchdog kinds (`create`/`resume`/`check`/
  `list`/`history`), each with its way out.
- **`core::session`** — `last_session` (one id, 0600, atomic replace, the
  whitespace-laden file refused) with zeroagent's rules, plus the Python
  client's file adopted on first run (`~/.config/zeroagent/last_session`
  → `~/.config/tinyhermes/last_session`) so resume-on-launch continues
  the real session on a device that ran `zeroagent`.
- **`core::config` / `core::control`** — the `[device]` paths with
  zeroconf precedence (`ZERO_CONFIG` > the deployment files > defaults,
  then `ZERO_FB`/`ZERO_KEYPAD`/`ZERO_CTL_SOCK`), defaults pointing at
  TinyHermes' own paths. The Python deployment's config file may
  contribute the panel and keypad paths, never the control socket — the
  two clients are distinct apps that must never hold each other's
  sockets; the control socket at `/tmp/tinyhermes.sock`
  bound 0600 under a 0177 umask (no bind→chmod window), one JSON object
  per line (`text` `key` `submit` `answer` `scroll` `thought` `quit`),
  the single-instance `flock` at `tinyhermes.sock.lock`, the pidfile at
  `tinyhermes.pid` and the log alongside — all derived from the socket
  path. The `key` command resolves its char through the device sym map
  first, exactly like the physical keys.
- **`tinyhermes::render`** — `block_lines`/`picker_lines`/`render` over
  the P1 layout primitives: the status bar (state dot, `hermes`, the
  session marker, model, `short(ctx) · state`), the transcript projection
  (each kind with its mark, colour and face), the picker over the body
  with the page hint, the scroll indicator, and the input strip with the
  caret and the `pick 1-9, Enter` / `ask hermes…` hint. Frames flush
  dirty rows only (`Screen::show`), the first frame full-width.
- **`tinyhermes::client`** — the loop: one thread owns the model; a
  keypad thread reads evdev (**never grabbed**) and resolves
  `Action`s (standalone mode owns the held-Esc exit; in grid mode the
  shell owns the gesture and SIGTERMs us); a control thread serves the
  socket; the reconnect thread mints and dials with the 2→30 s backoff;
  renders coalesce at 10 Hz and blink at 2 Hz. Guards before anything
  else: a gh0st shell without `GH0ST_SHELL_FD` refuses (never a second
  panel writer), the flock refuses a second instance, SIGTERM unwinds
  and leaves no socket, pidfile or ssh master behind.
- **`tinyhermes-transport`** — one addition: a correlated reply now
  carries the watchdog `kind` it was armed with, so a `session.list`
  reply routes to the startup resume-check or to the picker (the job
  zeroagent's `list_purpose` did).
- `//crates/tinyhermes-core:session_flow` — the ported suite, runnable;
  `//crates/tinyhermes-core:session_flow_test` runs the same function in
  CI.

## The wrap fix

`wrap()` had a defect inherited from `zeroagent`: when a word overflowed it
flushed the line and then hard-broke the word **straight away**, without
first asking whether the word fitted on a line of its own. Every
overflowing word therefore became its own line, and a paragraph read one
word wide every other line ("...Disk at 70% is the" / "only" / "thing
trending up..."). Both sides now try the word alone first and leave the
last piece of a genuine hard break open so the next word can join it; the
Python original is fixed in the same commit so the parity goldens
(`crates/tinyhermes-panel/testdata/results.tsv`, regenerated with
`tools/p1-dump-metrics.py`) encode the corrected behaviour rather than the
bug.

## The shell link

`GH0ST_SHELL_FD` is not only a "did the grid start me" flag. It is one end
of a `socketpair(AF_UNIX, SOCK_SEQPACKET)` and the **only** channel that
makes the shell hand the panel over: the shell treats an app that never
says `hello 2` on it as a *stock* app and keeps painting the launcher grid
behind it, so the panel flickers between the grid and the client's frames.
`crate::shell` claims the fd, checks it really is a message socket (fd 3
is the framebuffer in a hand start — writing `hello` there would paint the
panel), says `hello 2`, and forwards `pause`/`resume`/`redraw`; `pause` is
answered `paused` and the loop stops drawing until `resume`, which forces a
whole-panel repaint because the shell owned the screen while we were
behind. `tools/test-shell-link.py` plays the shell against the real binary
and asserts each of those steps.

## The ported suite (same scenario names)

`bazel run //crates/tinyhermes-core:session_flow --config=remote
--config=zero` on op4 — the full output is committed as
`session-flow-output.txt`; its tail (the reconnect-after-`/new`
scenarios came out of review round 1):

```
ok  reconnect after /new: the new store key is persisted
ok  reconnect after /new: check resumes the file's current key
ok  reconnect after /new: the store key followed the new session
ok  last_session: written 0600, one line, reads back
ok  last_session: whitespace-laden file refused
ok  last_session: clear removes the file
harness: 52 checks, 0 failed
```

`bazel test --config=remote --config=zero` (all six targets, uncached):
core 36, session-flow 1 (the 52-check suite, now run by a real `#[test]`),
transport 25 (24 host-side + the ignored `real_ssh` one, device-verified in P3), input 18, panel 24, tinyhermes 11 — **all passing**, twice
in a row uncached (the suite was flaky under the
test sandbox until the control socket's bind stopped touching the
process-global umask; see the commit history). The suite drives the real `App` with a fake `Link`
(the transport's send half; the real transport is covered by its own
stand-in tests and by the device run), replaying delivery the way the
reader behaves: a reply pops the request it answers, a watchdog fire pops
the request itself, and a reply for a popped request reaches nothing.

## On the device (192.168.50.132, built on op4)

`//crates/tinyhermes:tinyhermes_bin` at this head, built with
`--config=remote --config=zero --config=release` (the shipped profile:
`-Cpanic=abort` only lives there), static musl, stripped — **1 654 656 B**.
`APPLaunch.service` was stopped for the panel; the binary ran standalone
with `ZERO_CTL_SOCK=/tmp/tinyhermes.sock`, driven through the control
socket, and `APPLaunch.service` was restarted after.

| | |
|---|---|
| ![boot: resume-on-launch](boot-resume-device.png) | ![a real turn with tool rows](turn-tool-rows-device.png) |
| ![failed tool in RED](failed-tool-red-device.png) | ![the clarify prompt bar](clarify-prompt-bar-device.png) |

![the answered card and the agent's reply](clarify-answered-device.png)

![the /resume picker with paging](resume-picker-device.png)

- **Resume-on-launch** (`boot-resume-device.png`): first start after the
  deploy — the Python client's `last_session` was adopted, the
  resume-check validated the stored key, `session.resume` reattached and
  the panel came up `ready` with the note `resumed · gateway` and the
  session marker in the top bar.
- **A real turn with tool rows** (`turn-tool-rows-device.png`): the
  prompt asked for `uname -m` and `hostname` through the agent's
  terminal tool; the panel shows the user line in teal, the dim
  reasoning row, the mono tool row with its status mark, the dim result
  line and the bright reply prose; the context counter and `ready` in
  the status bar.
- **Failed tools in RED** (`failed-tool-red-device.png`): a tool that
  exits non-zero (`ls /nonexistent-path-xyz`) renders the `✗` mark and
  the row in RED, with the tool's own error line beneath.
- **The prompt bar** (`clarify-prompt-bar-device.png`): the agent asked a
  clarify with two choices; the card shows `⚑ clarify`, the question,
  `[1]red (Recommended) [2]blue` with the selected pick starred in teal,
  `answer?` in the status bar and `pick 1-9, Enter` in the input hint.
  Answered through the control socket (`{"cmd":"answer"}`), the card
  records `→ blue`, the `clarify.settled` note lands and the turn
  continues to `You picked blue.` (`clarify-answered-device.png`).
- **The picker** (`resume-picker-device.png`): `/resume` listed the
  stored sessions numbered with message counts, the current session
  filtered out, `↑/↓ page 1/12 · 100 sessions` on the hint line,
  `resume?` in the status bar; Esc cancelled it.
- **Guards and exits**: a second instance refuses on the flock
  (`tinyhermes already running (lock /tmp/tinyhermes.sock.lock held)`);
  `SIGTERM` exits cleanly — no socket, no pidfile, no ssh master left
  (the forward port 48630 closes); with `APPLaunch.service` active the
  binary refuses rather than become a second panel writer
  (`gh0st is running; launch TinyHermes from the grid, or stop
  APPLaunch.service first`).

Two device-found fixes are in this head, both parity bugs against
`zeroagent`:

1. the gateway publishes turn events as
   `{"method":"event","params":{"type":…,"payload":…}}` — the envelope is
   unwrapped in the reducer's entry (`App::on_gateway_event`), exactly
   where `App._on_rpc` did it; before this a submitted turn sat
   `working` with no deltas;
2. `approval.respond`/`clarify.respond` carry `session_id` (zeroagent's
   `gw_call` injects it); without it the gateway answers
   `invalid_params` and the prompt never settles.

## NOT VERIFIED

- **Physical keypad input** — every device interaction here went through
  the control socket (the injected path, labelled as such). Physical
  typing, the sym layer under real keys, Ctrl+C and the held-Esc exit
  need hands on the device; the input layer itself is P2's device
  evidence.
- **Grid launch** — the client was run standalone with `APPLaunch` stopped.
  The gh0st-refusal was verified (it refuses when the shell runs without
  `GH0ST_SHELL_FD`), and the **shell link** is now implemented and driven
  by `tools/test-shell-link.py` (the handshake, `pause`/`paused`, no frame
  while paused, `resume` repainting — see "The shell link" above). What is
  still unexercised is a real **tile tap**: the launcher is not scriptable
  from SSH, so the shell's own `GH0ST_SHELL_FD`, its hold-Esc at its own
  3000 ms threshold and its SIGTERM are the owner's step.
- **`runtime_coordination_required` on-device** — resuming a session a
  live agent holds is covered by the ported suite's `session busy · new
  session` fallback, not reproduced against a busy live session.
- **The run log file** — this device carries a root-owned
  `/tmp/tinyhermes.log` (not removable without root), so the app's
  best-effort log lines are dropped there; the run's stderr went to a
  separate redirect. The log is evidence, not a dependency.
