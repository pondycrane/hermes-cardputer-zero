# hermes-cardputer-zero

A native agent UI for the M5Stack Cardputer Zero's 320×170 framebuffer. It is
not a terminal emulator — it renders Hermes Agent's structured event stream
directly onto `/dev/fb0`, so reasoning, tool calls and the reply each get their
own treatment instead of being interleaved into one scrolling text column.

```
+--------------------------------------------------+
| ● hermes  DeepSeek-V4.1-Flash       14k · ready   |  14px status bar
+--------------------------------------------------+
| › Run uname -m with your terminal tool, then…     |  10 lines @ 14px
| ~ formulating…                                    |  dim: reasoning
| ● uname -m                                        |  tool, status mark
|   aarch64                                         |  dim: its output
| `uname -m` returns `aarch64`, meaning this…       |  bright: the answer
+--------------------------------------------------+
| › ask hermes…_                                    |  15px input row
+--------------------------------------------------+
```

## Why the Remote Gateway and not ACP

Both Hermes (`hermes acp`) and omp (`omp --mode acp`) speak ACP, and an ACP
client was the first implementation here. The problem is that ACP's
`agent_message_chunk` and `agent_thought_chunk` arrive on one bidirectional
stdio pipe with no framing beyond JSON-RPC, and the permission flow is a
request/response inside the same stream — so the client has to reconstruct turn
boundaries itself.

Hermes' **Remote Gateway** (`tui_gateway/`, `hermes-gateway-v1`) publishes the
turn as an ordered event log instead. A verified live turn:

```
message.start → agent.step → thinking.delta → tool.generating
→ message.delta → tool.start → tool.complete → session.usage → message.complete
```

`thinking.delta` and `reasoning.delta` are distinct event types from
`message.delta`, and `tool.start`/`tool.complete` carry `context` and `result`.
That is exactly the separation this UI needs, and it is the same backend the
Ares Android client uses.

## Transport

The gateway binds loopback only, so the Zero reaches it through an SSH
port-forward to the host running Hermes:

```
Zero  ssh -N -L 48630:127.0.0.1:48629  ──▶  Pi (Hermes gateway :48629)
```

A `ControlMaster` connection carries both the tunnel and every ticket mint.
Tickets come from `hermes gateway attach`, which returns
`{url, ticket, protocols}` where the ticket is passed as a **WebSocket
subprotocol**. A ticket is a single-use credential — it is held in memory and
never written to disk.

## Install

On the host running Hermes:

```sh
hermes gateway attach     # sanity check: prints JSON with a url
```

On the Zero (needs `python3`, `python3-pil`, `python3-evdev`, `python3-numpy`,
`python3-websockets`, and DejaVu fonts):

```sh
install -m 755 zeroagent ~/bin/zeroagent
install -m 755 zremote   ~/bin/zremote
```

Adjust `PI_HOSTS`, `PI_USER` and `HERMES` at the top of `zeroagent` for your
own layout. The gateway's port is `REMOTE_PORT`; if `hermes gateway attach`
reports a different one, change it there and the `-L` forward.

Launch it from a shell on the device:

```sh
systemctl --user stop APPLaunch.service   # frees /dev/fb0
~/bin/zeroagent
```

## Keys

| Key | Action |
|---|---|
| printable | edit the prompt |
| Enter | send |
| Backspace | delete |
| Up / Down | scroll the transcript |
| Tab | show/hide reasoning |
| Esc | clear the input |
| Ctrl+C | quit |

## Remote driving

`zremote` drives the app over SSH from another machine — useful for capturing
the screen and iterating on layout without touching the device.

```sh
zremote status | start | stop | restart
zremote cap NAME        # NAME-3x.png, nearest-neighbour 3× upscale
zremote say "prompt"    # type + submit
zremote text "..."      # type only
zremote key KEY_UP
zremote submit
zremote scroll -1
zremote thought 0       # hide reasoning
zremote wait 5
zremote shell "cmd"     # run a shell command on the device
```

It talks to `/tmp/zeroagent.sock` (0600, one JSON object per line) through a
`base64`-encoded payload, because quoting JSON through `ssh → bash → python`
mangles apostrophes. Process identity is tracked by pidfile rather than
`pkill -f`, which would match its own SSH shell.

## Notes on the display

`/dev/fb0` is 320×170, 16 bpp RGB565, stride 640 bytes. Frames are written
whole with `os.pwrite` at offset 0. Prose uses DejaVu Sans 12 px (proportional,
~60 chars/line); tool commands use DejaVu Sans Mono 11 px so they stay
column-aligned. A 10 px mono terminal would give only 53 columns — that is the
legibility problem this app exists to solve.

Tool results are reduced to one line: Hermes' terminal tool returns
`{"output": ..., "exit_code": ..., "error": ...}` as a JSON *string*, and
dumping that verbatim consumes the entire body. Reasoning is capped at two
lines for the same reason — it is context, not content.

## Credentials

This repo is gated. `.githooks/pre-commit` runs `gitleaks --staged` plus a
filename gate and **fails closed** if gitleaks is missing or too old. Install
the hook with `tools/install-hooks.sh`. Device passwords, build tokens and SSH
keys are expected in `~/.hermes/cache/scratch/` (0600) or an SSH agent, never
here.
