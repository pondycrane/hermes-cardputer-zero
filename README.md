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
never written to disk, and it is scrubbed from any error text that reaches the
screen or the log.

A dropped WebSocket does not end the session: the app re-establishes the
tunnel, mints a fresh ticket (single-use means the old one is spent), and
reconnects with exponential backoff. The status bar goes `starting` while it
retries and back to `ready` when the turn can be sent again.

## Install

On the host running Hermes:

```sh
hermes gateway attach     # sanity check: prints JSON with a url
```

On the Zero (needs `python3`, `python3-pil`, `python3-evdev`, `python3-numpy`,
`python3-websockets`, and DejaVu fonts):

```sh
install -m 755 zeroagent  ~/bin/zeroagent
install -m 755 zremote    ~/bin/zremote
install -m 644 zeroconf.py ~/bin/zeroconf.py   # both scripts import it
```

Nothing is edited in the source to deploy: hosts, ports, paths and the SSH key
come from configuration (see **Configuration** below). The defaults in
`zeroconf.py` already match the usual LAN layout, so a fresh device runs with
no config file at all.

Launch it from a shell on the device:

```sh
systemctl --user stop APPLaunch.service   # frees /dev/fb0
~/bin/zeroagent
```

## Configuration

Deployment values live outside the repo. Precedence is environment > config
file > defaults:

| where | |
|---|---|
| `$ZERO_CONFIG` | explicit path, if set |
| `~/bin/zeroagent.toml` | next to the script |
| `~/.config/zeroagent/config.toml` | per-user, the usual choice |
| `/etc/zeroagent/config.toml` | system-wide |

`config.example.toml` documents every key; copy it and edit. Environment
overrides exist for one-off runs: `ZERO_HOST`, `ZERO_USER`, `ZERO_KEY`,
`ZERO_FB`, `ZERO_KEYPAD`, `ZERO_CTL_SOCK`, `ZERO_GATEWAY_HOSTS` (comma
separated), `ZERO_GATEWAY_USER`, `ZERO_GATEWAY_KEY`, `ZERO_HERMES`,
`ZERO_LOCAL_PORT`, `ZERO_REMOTE_PORT`.

```sh
python3 zeroconf.py     # print the effective configuration
```

The app shows `config: <path>` (or `config: defaults`) as its first line, so
which file is in force is visible on the device itself.

**Secrets are never source values.** A config that holds one (any key ending in
`token`, `password` or `secret`) must be mode 0600 and owned by the running
user, or loading refuses to start — the same rule the commit hook enforces from
the other side. Prefer indirection so the secret is not in the config text at
all:

```toml
[gateway]
token_file = "~/.config/zeroagent/gateway.token"   # must be 0600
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
| Up / Down | scroll the transcript |
| Tab | show/hide reasoning |
| Esc | clear the input |
| Ctrl+C | quit |

While an approval or clarify request is pending, digits pick a choice and Enter
confirms. A prompt arrives two ways and both are handled: the canonical owner
publishes it as an `approval.request` / `clarify.request` **event**, answered
with `approval.respond` / `clarify.respond` (`prompt_id` +
`execution_generation`); an older owner sends it as a server→client **request**,
answered inline with the JSON-RPC id. A client that only speaks one of the two
never sees the prompt and the turn stalls until the approval times out.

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
zremote answer once     # answer a pending approval/clarify (or free text)
zremote scroll -1
zremote thought 0       # hide reasoning
zremote wait 5
zremote shell "cmd"     # run a shell command on the device
```

It talks to `/tmp/zeroagent.sock` (0600, one JSON object per line). Prompts are
sent as JSON on **stdin**, never on the command line, so they do not appear in
`ps` on either host. Process identity is tracked by pidfile rather than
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

`main` is protected by an active ruleset: no deletion, no force-push, and no
direct pushes — **changes must arrive through a pull request**. A direct
`git push origin main` is rejected by the server regardless of local hooks:

```
remote: - Changes must be made through a pull request.
 ! [remote rejected] main -> main (push declined due to repository rule violations)
```

So the working loop is:

```sh
git switch -c fix/some-thing      # or feat/, chore/
git commit -am "..."
git push -u origin fix/some-thing
gh pr create --fill               # then merge once CI is green
gh pr merge --squash --delete-branch
git switch main && git pull --ff-only
```

Zero required approvals, so a solo maintainer can self-merge; the review
requirement exists to force the PR (and its CI run) rather than to gate on a
second person.

Two consequences worth knowing:

- **Every push is a new branch**, so `.githooks/pre-push` runs constantly. It
  resolves the base from the fork point or `origin/main` rather than falling
  back to scanning all history.
- **A squash merge rewrites the commits**, so the local `main` must be reset to
  the remote after merging. Use `git pull --ff-only` as above; never force-push
  `main` — the ruleset refuses it, which is the point.

