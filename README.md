# hermes-cardputer-zero

A native Rust agent UI for the M5Stack Cardputer Zero's 320×170 framebuffer.
It is not a terminal emulator — it renders Hermes Agent's structured event
stream directly onto `/dev/fb0`, so reasoning, tool calls and the reply each
get their own treatment instead of being interleaved into one scrolling text
column. The client is `tinyhermes`; the Python `zeroagent` client was retired
in P6. The parity evidence and measurements are in `docs/p6/`.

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
port-forward to the host running Hermes. A `ControlMaster` connection carries
both the tunnel and every ticket mint:

```
Zero  ssh -N -L <local>:127.0.0.1:<served>  ──▶  Pi (Hermes gateway)
```

`hermes gateway attach` returns `{url, ticket, protocols}` and a dynamic
`endpoint.api_origin` port. The Rust client reads the served port and forwards
to it; the retired Python client used a fixed `remote_port`, which is why it
needed a deployment edit when the gateway moved. Tickets are passed as a
**WebSocket subprotocol**; a ticket is single-use, held in memory and never
written to disk, and it is scrubbed from any error text that reaches the screen
or the log.

A dropped WebSocket does not end the session: the client re-establishes the
tunnel, mints a fresh ticket (single-use means the old one is spent), and
reconnects with exponential backoff. A 10 s watchdog fails a turn that stops
making progress. The status bar goes `starting` while it retries and back to
`ready` when the turn can be sent again.

## Install

Build on op4, never on the Zero. The tree is rsynced to
`pondycrane@192.168.50.202`, Bazel runs there against the remote cache, and the
artifact comes back:

```sh
./tools/build-on-op4.sh
# bazelisk build //packaging:tinyhermes_deb \
#   --config=remote --config=zero --config=release
# -> dist/tinyhermes_0.1.0-1_arm64.deb
```

The `.deb` is a static musl aarch64 binary with no `Depends:` on Python. It
ships:

- `/usr/bin/tinyhermes` — 1 664 584 B, 0755.
- `/usr/share/APPLaunch/applications/tinyhermes.desktop` — the only desktop
  entry, in the plain store form (`Type`, `Name`, `Exec`, `Icon`,
  `Terminal=false`); no `X-Gh0st-*` keys.
- `/usr/share/APPLaunch/share/images/tinyhermes.png` — the 256×256 icon.
- `/usr/share/doc/tinyhermes/copyright` — the repository's MIT `LICENSE`.

`tools/deploy.sh` copies the `.deb` to the Zero's home and checks it with
`dpkg-deb`; it does not install. There is no root on the Zero in this
deployment, so the owner runs `dpkg -i` or installs from the CardputerZero
store. For a bench run without root, `dpkg-deb -x` the artifact into a home
directory and run its `usr/bin/tinyhermes`; that is the method P5 used.

The store metadata, icon, six real 320×170 screenshots (five chat states and the
wizard's welcome screen) are in `app-builder.json` and `packaging/`; the store
policy caps a listing at six images. `docs/p5/README.md` records the `czdev`
preflight replay (the command itself was not run) and the owner steps still open.

### Store installs work under the sandbox

The `.deb` entry lives under `/usr/share/APPLaunch/applications`, which the
shell treats as a stock entry (`ours: false`), so a store launch runs under the
launcher's `bwrap` sandbox. TinyHermes is built for that: every `ssh` it spawns
passes `-F /dev/null` (under `--unshare-user` the root-owned `/etc/ssh` files
read back as nobody), and its known-hosts file lives beside the config at
`~/.config/tinyhermes/known_hosts`, not in `~/.ssh`. The wizard's own key is
`~/.config/tinyhermes/id_ed25519` (0600), because `~/.ssh` is the one directory
the sandbox replaces with a tmpfs.

A device that already has `~/.ssh/id_ed25519` keeps using it when the app is
not sandboxed (the bench runs). A saved config that still names it fails under
the sandbox with `ssh key ~/.ssh/id_ed25519 missing: /setup creates one under
~/.config/tinyhermes`; open `/setup` and let the wizard create its own key,
then add the public half to the gateway's `authorized_keys`.

Because `-F /dev/null` skips `~/.ssh/config`, an alias defined there no longer
applies: enter the real host (the wizard asks for it). Tailscale SSH is keyless
and needs no stanza.

The Settings > Apps isolation switch is no longer a required first-run step;
the store build works out of the box under the sandbox.

## Launch (gh0st)

Install the `.deb` (or the store package), restart the shell
(`systemctl --user restart APPLaunch.service`) or cold-boot, and launch
**TinyHermes** from the grid. The shell link is up: the app reads the keypad
**passively**, never takes `EVIOCGRAB`, and the shell keeps the gesture. Hold
**Esc** for 3 s; the shell sends `SIGTERM`, the app closes the keypad, tunnel,
ssh master and sockets, exits 0, and the shell repaints home. `pgrep -x
tinyhermes` is the meaningful check; a grid launch and a shell launch are the
same binary.

Standalone:

```sh
systemctl --user stop APPLaunch.service   # frees /dev/fb0
/usr/bin/tinyhermes
```

Do not run the standalone app while the shell owns the panel. The client holds
an flock on `/tmp/tinyhermes.sock.lock`; a second instance refuses to start.
`zremote start` refuses while any instance is running, including a grid
launch, and `zremote stop` sends `SIGTERM` and waits (no `SIGKILL`).

## First run: the setup wizard

A fresh install has **neutral gateway defaults** (`hosts = []`, an empty
`user`, `hermes = "hermes"`), so the first launch opens the setup wizard
instead of the chat and does **not** start the tunnel. The wizard asks for the
gateway hosts, the SSH user, the credential and the remote `hermes` command,
shows the tailnet state, runs a four-step live test (ssh, hermes, attach, ws),
then writes `~/.config/tinyhermes/config.toml` (0600) and enters the chat.
`docs/setup/README.md` documents every screen, the credential ladder and how to
recover from each failure.

The wizard is also reachable later with `/setup` while idle, and with `s` on the
dead/error screen. `/setup` is refused while a turn is streaming.

## Configuration

The Rust client has its own config layer. Precedence is environment > config
file > defaults:

| where | |
|---|---|
| `$ZERO_CONFIG` | explicit path, if set |
| `~/.config/tinyhermes/config.toml` | per-user, the usual choice |
| `~/.config/zeroagent/config.toml` | legacy fallback: panel/keypad only |
| `/etc/tinyhermes/config.toml` | system-wide |
| `/etc/zeroagent/config.toml` | legacy system fallback |

`config.example.toml` documents every key; the wizard writes the usual file,
or copy the example to `~/.config/tinyhermes/config.toml` and edit. With no
config the gateway is neutral (`hosts = []`, `user = ""`, `hermes = "hermes"`,
ports `48630`/`48629` and `ssh_ctl = "/tmp/tinyhermes-ssh.sock"` unchanged).
Environment overrides exist for one-off runs: `ZERO_CONFIG`, `ZERO_FB`,
`ZERO_KEYPAD`, `ZERO_CTL_SOCK`, `ZERO_GATEWAY_HOSTS` (comma separated),
`ZERO_GATEWAY_USER`, `ZERO_GATEWAY_KEY`, `ZERO_HERMES`, `ZERO_LOCAL_PORT`,
`ZERO_REMOTE_PORT`.

`last_session` lives at `~/.config/tinyhermes/last_session`; on first run the
client migrates `~/.config/zeroagent/last_session` if the new file is absent.
`zeroconf.py` is retained for `zremote` (which still reads deployment values
over SSH), not for the client.

**Secrets are never source values.** A config that holds one (any key ending
in `token`, `password` or `secret`) must be mode 0600 and owned by the running
user, or loading refuses to start — the same rule the commit hook enforces
from the other side. Prefer indirection so the secret is not in the config text
at all:

```toml
[gateway]
token_file = "~/.config/tinyhermes/gateway.token"   # must be 0600
# or
token_env  = "ZERO_GATEWAY_TOKEN"
```

The gateway ticket is not configuration: it is minted per connection by
`hermes gateway attach`, single-use, and held in memory only.

## Keys

| Key | Action |
|---|---|
| printable | edit the prompt |
| Shift | uppercase and the shifted symbol layer (`!@#$%^&*()_+{}|:"<>?~`) |
| Enter | send |
| Backspace / Delete | delete |
| fn+F / fn+X | scroll the transcript one row up / down |
| fn+L / fn+M | scroll one screenful (`KEY_PAGEUP` / `KEY_PAGEDOWN`) |
| fn+K / fn+N | jump to the oldest / newest row (`KEY_HOME` / `KEY_END`) |
| Tab | toggle details: reasoning and tool rows (quiet by default) |
| Esc | clear the input |
| Ctrl+C | quit |

The keypad has no arrow, page or home/end keys of its own — the driver swaps in
a second keymap (`linux,keymap2` in the device tree) while **fn** is held, so
those codes arrive already resolved as `KEY_UP`/`KEY_PAGEUP`/`KEY_HOME`… and the
app never sees a `KEY_FN` event. Other fn chords are the driver's: fn+2…fn+0 and
fn+O/P are F2…F12, fn+1 is F1, fn+Backspace is Delete, fn+U/I are brightness,
fn+Q/W/E are media, fn+A/S/D are mute/volume, fn+H is Help, fn+J is SysRq.

In the dead/error state with an empty prompt, `s` opens the setup wizard. In
the chat, `/setup` does the same while idle; `/new`, `/resume`, `/setup`,
`/help` and `/quit` are the slash commands.

While an approval or clarify request is pending, digits pick a choice and Enter
confirms. A prompt arrives two ways and both are handled: the canonical owner
publishes it as an `approval.request` / `clarify.request` **event**, answered
with `approval.respond` / `clarify.respond` (`prompt_id` +
`execution_generation`); an older owner sends it as a server→client **request**,
answered inline with the JSON-RPC id. A client that only speaks one of the two
never sees the prompt and the turn stalls until the approval times out.

## Remote driving

`zremote` drives the app over SSH from another machine — useful for capturing
the screen and iterating on layout without touching the device. It was kept
and retargeted to the Rust client in P6:

```sh
zremote status | start | stop | restart
zremote cap NAME        # NAME-3x.png, nearest-neighbour 3× upscale
zremote say "prompt"    # type + submit
zremote text "..."      # type only
zremote key KEY_UP
zremote submit
zremote answer once     # answer a pending approval/clarify (or free text)
zremote scroll -1
zremote thought 0       # hide details (reasoning + tool rows)
zremote wait 5
zremote shell "cmd"     # run a shell command on the device
```

It talks to `/tmp/tinyhermes.sock` (0600, one JSON object per line). Prompts
are sent as JSON on **stdin**, never on the command line, so they do not appear
in `ps` on either host. The default `ZERO_APP` is `/usr/bin/tinyhermes`, and
the process match uses the kernel's 15-char `comm` (`ps -eo pid=,comm=`), not
the full argv, so `stop` cannot kill its own SSH shell. There is no `quit`
subcommand; send `{"cmd":"quit"}` through the control socket directly. Those
targeting changes, plus the message and path renames, are the only `zremote`
changes; `zeroconf.py` gained the TinyHermes config candidates and legacy
fallbacks for the same reason.

## Notes on the display

`/dev/fb0` is 320×170, 16 bpp RGB565, stride 640 bytes. The Rust client writes
dirty rows rather than a full frame on every event. Prose uses DejaVu Sans
12 px (proportional, ~60 chars/line); tool commands use DejaVu Sans Mono 11 px
so they stay column-aligned. A 10 px mono terminal would give only 53 columns —
that is the legibility problem this app exists to solve.

Tool results are reduced to one line: Hermes' terminal tool returns
`{"output": ..., "exit_code": ..., "error": ...}` as a JSON *string*, and
dumping that verbatim consumes the entire body. Reasoning is capped at two
lines for the same reason — it is context, not content. CJK is not drawn with a
CJK face: the client probes for the Noto collection (for the diagnostic note)
but renders CJK with DejaVu's `.notdef`, matching `zeroagent`; holding the
19.5 MB collection resident would break the RSS target.

## Parity and measurements

`docs/p6/README.md` holds the side-by-side parity table and paired captures.
Headline numbers on the device (192.168.50.132), measured with
`TINYHERMES_METRICS` and `strace`:

| | Rust | Python baseline | target |
|---|---|---|---|
| peak RSS | 4.6 MB (`VmHWM`) | 50.4 MB | < 10 MB |
| first paint | 23.7 ms in-process; 89.1 ms exec→first fb write under strace | 1.04 s | < 150 ms |
| render | p95 1.1 ms | 41.9 ms/frame | < 5 ms |
| render+flush | p50 5.5 ms; one-row toggle 3.3 ms | 41.9 ms/frame | < 5 ms |

The first two targets pass. Render-only frames pass; full render+flush frames
during a streaming turn have a 5.5 ms median and exceed the 5 ms target, while
a one-row changed frame is 3.3 ms. That distinction is stated in `docs/p6`;
the streaming figure is not claimed as a pass.

## Credentials

Three layers, because each one alone has a hole:

1. **`.githooks/pre-commit`** — refuses a commit whose staged changes carry a
   credential.
2. **`.githooks/pre-push`** — pre-commit only sees the staged tree of the
   commit being made; it cannot see history that already exists locally.
   Once pushed, the object is on GitHub permanently — deleting or
   force-pushing does not remove it, and anyone who cloned or forked keeps a
   copy. So the push itself is gated: `pre-push` scans the commits a push
   would actually transfer (`remote_sha..local_sha`), while they are still
   only local, and refuses with the offending fingerprint.
3. **`.github/workflows/secret-scan.yml`** — the server-side backstop for
   `--no-verify`, an unset `core.hooksPath`, or a clone that never ran
   `tools/install-hooks.sh`. Scans full history on every push and PR.

Inside `pre-commit`, three sub-layers cover what content scanning misses:

- **Filename gate** — `*.pem`, `*.key`, `secrets/`, `id_rsa`, `.env*`,
  `.cp-pass`, build tokens and Google credential JSON are refused by name,
  since an opaque or encrypted key is invisible to content scanning. Paths are
  read NUL-separated (`git diff -z`), so a quoted or newline-bearing filename
  cannot slip through.
- **NUL-byte gate** — a UTF-16 file interleaves NUL bytes and gitleaks' UTF-8
  regexes read nothing from it; those files are refused unless the extension is
  an allowlisted asset type.
- **gitleaks** — `gitleaks git --pre-commit --staged`, scanning the index rather
  than the working tree, with the secret value redacted in the report.

`.gitleaks.toml` also defines two rules the default set does not actually fire:
`aws-access-key-id` and `aws-secret-access-key`. gitleaks 8.30.1 ships an
`aws-access-token` rule, but a high-entropy `AKIA…` key and a matching secret
scan clean — confirmed on GitHub too, where CI caught a fake GitHub PAT
(`github-pat`) and passed a fake AWS key. Provider coverage is not uniform, so
check that a rule fires before trusting it with a provider you care about.

Both hooks **fail closed**: a missing gitleaks, a version older than 8.19, or a
binary that prints a version without actually flagging a planted fake key all
refuse the operation. `tools/install-hooks.sh` installs them
(`core.hooksPath=.githooks`), verifies a downloaded gitleaks against the
published SHA-256, and runs a liveness probe before trusting it.

Emergency bypass is `ZERO_SKIP_SECRET_SCAN=1` or `--no-verify` — this is a
local gate, not a server-side guarantee; the workflow is what runs regardless.

Device passwords, build tokens and SSH keys belong in
`~/.hermes/cache/scratch/` (0600) or an SSH agent — never here.

## Branch protection

`main` is protected: work on a branch, open a PR, and let CI and the owner
merge it. A solo maintainer can merge after CI; the review requirement exists
to force the PR (and its CI run) rather than to gate on a second person.

Two consequences worth knowing:

- **Every push is a new branch**, so `.githooks/pre-push` runs constantly. It
  resolves the base from the fork point or `origin/main` rather than falling
  back to scanning all history.
- **A squash merge rewrites the commits**, so the local `main` must be reset to
  the remote after merging. Use `git pull --ff-only`; never force-push `main` —
  the ruleset refuses it, which is the point.
