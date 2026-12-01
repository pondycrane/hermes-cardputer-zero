# First-run setup (issue #19)

A fresh install has **neutral gateway defaults**: no hosts, an empty SSH user,
and `hermes` as the remote command. In that state `tinyhermes` opens the setup
wizard instead of the chat and does **not** start the SSH tunnel. The wizard
writes `~/.config/tinyhermes/config.toml` (or `$ZERO_CONFIG`) and then enters
the chat; from then on the file marks the install as configured.

## What you need (issue #19 §3.6)

Before starting, have:

- a computer (the **gateway**) with Hermes installed and running;
- `hermes gateway attach` working there for the account you will use;
- the gateway and the Cardputer Zero on the same LAN, or both on one tailnet;
- the gateway's SSH user name and one way to authorize SSH: Tailscale SSH, or
  the device's public key appended to the gateway's `authorized_keys`.

The wizard never joins a tailnet and never edits the gateway. If you have only
a LAN, continue past Network: the wizard says `same network only` and still
writes a usable config.

The wizard is also available later:

- `/setup` in the chat while idle. While a turn is streaming it is refused with
  `streaming — /setup refused`, so setup cannot tear the panel out from under a
  live turn.
- `s` on the dead/error screen, when the prompt is empty. That is the screen
  whose status bar says `starting` or `gateway closed` and whose log line is
  the only other clue; the key is documented on that screen as `s: setup`.

## Screens

The step name is in the status bar. Ten 14 px body rows fit 320×170; fields
scroll horizontally with a caret.

| Screen | Asks for | Enter |
|---|---|---|
| **Welcome** | what is required (a computer running Hermes, reachable over the network) | next |
| **Network** | reads `tailscale status --json`; Running → `tailnet: <CurrentTailnet.Name> · N peers`; NeedsLogin → the `AuthURL`, `sudo tailscale up` and **Re-check** (`r`); no tailscale / Stopped → `same network only` | next |
| **Gateway** | a tailnet peer picker (online first, `HostName · OS`) plus `type an address…`; picking stores the peer's MagicDNS name. A typed host is validated (non-empty, no `://`, no `/`) | pick / add, then next on an empty field |
| **SSH user** | the account on the gateway; defaults to `$USER`, editable | next |
| **Credential** | the credential ladder (below), with the exact `authorized_keys` command in a scrollable view and the check result | re-check / continue |
| **Hermes** | the remote `hermes` command; neutral default `hermes`, falls back to `~/.local/bin/hermes` when found | run the test |
| **Test** | ssh, hermes, attach, ws — one row each, with a likely fix on the first failure | done, or back to the failing field |
| **Done** | config path, mode (`0600`, or `0664 → 0600 on save`), hosts, user, hermes, key | **save and enter the chat** |

`Esc` goes back one screen. On the gateway screen it first clears the typed
host, then deselects a peer, then removes the selected host, then goes back. On
**Welcome** from `/setup` it returns to the chat without saving. On a first run
there is no chat to return to, so the note says `save or quit (Ctrl+C)`; the
only exits are save or quit. `Ctrl+C` quits from any screen. On **Network**, `r`
re-runs the probe without leaving the screen.

## What it writes

```toml
[gateway]
hosts       = ["gateway.example.ts.net"]
user        = "alice"
ssh_key     = "~/.ssh/id_ed25519"
hermes      = "hermes"
local_port  = 48630
remote_port = 48629
ssh_ctl     = "/tmp/tinyhermes-ssh.sock"
```

- Path: `$ZERO_CONFIG` when set, else `~/.config/tinyhermes/config.toml`. Done
  shows it before saving.
- Mode **0600**, directory 0700. Written to a temp file, `fsync`ed, renamed,
  `chmod 0600`, and the directory is `fsync`ed. A partial write never replaces
  a working config. If the existing file was looser (say `0664`), Done says
  `0664 → 0600 on save` and the writer reports the tightening.
- The other tables (`[device]`, `[remote]`) are preserved verbatim; the writer
  replaces only `[gateway]`, including a `[gateway]` header with a trailing
  comment or an array-of-tables header.
- Ports and the control socket keep the loaded config's values; the wizard does
  not edit them.
- The private key never leaves `~/.ssh`; only its path is written.

## Credential ladder

1. **Tailscale SSH, keyless.** `ssh -o BatchMode=yes user@host true` with no
   key. If it passes, the wizard records `ssh_key = "/dev/null"` and the chat
   uses keyless SSH. This is the first rung and is tried before any key.
2. **Public key.** If keyless fails, the wizard probes
   `~/.ssh/id_ed25519` when the device already has one. That is the device's
   existing key, so an already-authorized install keeps working. When there is
   no key, `ssh-keygen -t ed25519` creates `~/.ssh/tinyhermes_ed25519` (0600)
   and the Credential screen shows the exact line to run on the gateway:

   ```sh
   mkdir -p ~/.ssh && echo '<pubkey>' >> ~/.ssh/authorized_keys
   ```

   The line is display-wrapped into 52-character rows; the whole key is
   reachable with Up/Down (the row shows `n/m · Up/Down scroll`). Press Enter to
   re-check. The public half is also at `~/.ssh/tinyhermes_ed25519.pub` for
   copying over the network.
3. **Password once.** Not implemented. The device would have to hold a password
   for one command; the issue allows dropping it if the public-key view is good
   enough, and this wizard drops it. The pubkey view is the fallback. **NOT
   VERIFIED** as a path.

The check is `ssh ... true`; a failure shows the remote's own reason
(`Permission denied (publickey,password)`, a timeout, or an unknown host).

## The test screen

Four steps run in order and each reports its own reason:

| Step | What it proves |
|---|---|
| **ssh** | `ssh user@host true` over the chosen credential |
| **hermes** | `command -v <hermes>` on the gateway (the device does not need `hermes` locally) |
| **attach** | the SSH tunnel comes up and `hermes gateway attach` mints a ticket |
| **ws** | a WebSocket/JSON-RPC connection with that ticket, then it closes cleanly |

A failure routes back to the field that owns it: ssh → Credential, the other
three → Hermes. The rows keep the failure detail, and the first failure adds one
`fix <step>:` row with the likely remedy (check the SSH user/key or Tailscale
SSH tag; set the hermes path; check `hermes gateway attach`; check the gateway
port and that attach is serving). On success, Enter goes to Done; Done's Enter
saves and enters the chat, which reconnects through the saved gateway. The test
opens its own tunnel (`.setup` control path and an ephemeral local port), so it
never downs the chat's tunnel.

## Recovering from a failure

- **`tailnet: login needed`** — the tailnet is logged out. The Network screen
  shows the `AuthURL` and `run: sudo tailscale up`; run it on the gateway (or
  the device, with root) and press `r` to re-check. The wizard never runs it.
- **`tailnet down` / `no tailnet`** — Tailscale is stopped or absent. The wizard
  says `same network only` and still continues; a LAN address works.
- **`no tailnet` detail** — `tailscale status --json` did not parse or
  `tailscaled` is not answering. The status is informational.
- **ssh fails** — check the user and host, then the credential. Keyless needs
  Tailscale SSH enabled on the gateway; the key path needs the public half in
  `authorized_keys`. A host key prompt is answered with
  `StrictHostKeyChecking=accept-new` for the first connection.
- **hermes not found** — the remote command is not on the gateway's `PATH` for
  a non-interactive shell. Use an absolute path such as
  `/home/alice/.local/bin/hermes`.
- **attach fails** — the tunnel could not come up or `hermes gateway attach`
  refused; the row keeps the ssh/tunnel error.
- **ws fails** — the ticket was minted but the WebSocket handshake failed; the
  row keeps the transport reason and the ticket is scrubbed from it.
- **save fails** — the Done screen keeps the error (for example a directory
  that is not writable). Nothing is replaced.

## Captures

Taken from `lmao-dark` at 320×170. The baseline is the previous client on a
first run with no config: it used the compiled-in deployment defaults, dialed
the gateway and resumed the owner's session (`before-first-run-device.png`,
status `ready`). The failure was silent, not a visible `starting` screen: there
was no screen that asked what to connect to. The wizard frames are the new
binary on the same device with `~/.config/tinyhermes/config.toml` and the legacy
`~/.config/zeroagent/config.toml` moved aside. The loader deliberately falls
back to the legacy file for P6 compatibility, so a device that has it is already
configured; a fresh store install has neither file and opens the wizard.

| | |
|---|---|
| ![before: the old client silently resumed](before-first-run-device.png) | ![welcome](welcome-device.png) |
| ![network](network-device.png) | ![gateway](gateway-device.png) |
| ![ssh user](user-device.png) | ![credential: keyless fails](credential-keyless-device.png) |
| ![credential: the existing key passes](credential-device.png) | ![hermes](hermes-device.png) |
| ![test: all four pass](test-device.png) | ![test: broken hermes](test-broken-device.png) |
| ![done](done-device.png) | ![live turn after saving](reply-device.png) |

The keyless capture shows the expected `Permission denied` (Tailscale SSH is
not enabled on the gateway); the next capture shows the existing
`~/.ssh/id_ed25519` passing. The broken-step capture is a wrong `hermes`
command (`…/hermesbroken`): `hermes not found`, `attach rc=127`, `ws skipped`.
A wrong SSH user stops earlier, at Credential, which is the screen that owns
that field. The last capture is the live turn after Done saved the config and
entered the chat. The captures used temporary config paths, so the owner's
config was not modified.

### Fix round for PR #20

`052916b` is the PR head the review read; the fix-round commit is its child.
Both sides are the same device, 320×170, first run with a temporary config
path (`/tmp/th-fix.toml`), so the comparison is the screen change only.

| Before (`052916b`) | After (fix round) |
|---|---|
| ![network: tailnet up, no peer list](network-device.png) | ![network: current tailnet name and peer count](fix-network-device.png) |
| ![gateway: typed host only](gateway-device.png) | ![gateway: online-first peer picker](fix-gateway-device.png) |
| ![credential: wrapped pubkey, no command](credential-device.png) | ![credential: exact authorized_keys line](fix-credential-device.png) |
| ![done: hosts/user/hermes/key only](done-device.png) | ![done: config path and mode](fix-done-device.png) |
| ![dead: ask hermes…, no setup key](fix-dead-before-device.png) | ![dead: s: setup](fix-dead-device.png) |

`fix-notail-network-device.png` is the same Network screen with `tailscale`
absent from `PATH`: `no tailnet · same network only`, `tailscale is not
installed`, and the wizard still completes over a LAN address. The
`fix-welcome-device.png` capture shows the corrected Welcome wording and the
tailnet summary without a doubled `tailnet:` prefix.
`fix-baduser-credential-device.png` is a wrong SSH user (`wronguser`): the
Credential step reports `wronguser@…: Permission denied` instead of hanging.

### Raw evidence

The DoD claims are command outputs from the fix-round commit on the two hosts,
not paraphrases. The device run moved both owner configs aside for the first
launch and restored them afterwards; these hashes match the values recorded
before the run, so the owner's config was not modified:

```
$ sha256sum ~/.config/tinyhermes/config.toml ~/.config/zeroagent/config.toml
f9f991de6860f95943be88f024ea60138d7dd911b3433b1ead01dc5d4bfe88ae  /home/pondycrane/.config/tinyhermes/config.toml
fdda55dc838fbb079cf76de10922b54fa08c8c404f040e96dd3224d587b049f4  /home/pondycrane/.config/zeroagent/config.toml
```

The wizard's Done → Save wrote the config (`ZERO_CONFIG=/tmp/th-fix.toml`):

```
$ stat -c '%a %U:%G' /tmp/th-fix.toml
600 pondycrane:pondycrane

$ cat /tmp/th-fix.toml
[gateway]
hosts       = ["selfhost.tailab9655.ts.net"]
user        = "pondycrane"
ssh_key     = "~/.ssh/id_ed25519"
hermes      = "/home/pondycrane/.local/bin/hermes"
local_port  = 48630
remote_port = 48629
ssh_ctl     = "/tmp/tinyhermes-ssh.sock"
```

No credential material in the written file or the run log (`grep` exits 1 and
prints nothing):

```
$ grep -Ei 'ticket|secret|password|BEGIN.*PRIVATE' /tmp/th-fix.toml /tmp/th-fix.log
```

The first launch had no config, so the client opened the wizard and dialled
nothing: the log carries the font probes and `launch: standalone`, with no
gateway or `selfhost` line:

```
$ cat /tmp/th-fix-noconfig.log
font: prose: /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf
font: mono: /usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf
font: bold: /usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf
font: small: /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf
font: tiny: /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf
font: cjk: /usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc face 0, 19484784 bytes (probe only; drawing uses DejaVu .notdef)
launch: standalone
```

The suite and the package build on the aarch64 build host (`op4`):

```
$ bazelisk test //... --config=remote --config=zero --nocache_test_results
//crates/tinyhermes:tinyhermes_test                                      PASSED in 0.5s
//crates/tinyhermes-core:session_flow_test                               PASSED in 0.5s
//crates/tinyhermes-core:tinyhermes_core_test                            PASSED in 0.3s
//crates/tinyhermes-input:tinyhermes_input_test                          PASSED in 0.3s
//crates/tinyhermes-panel:tinyhermes_panel_test                          PASSED in 0.3s
//crates/tinyhermes-transport:tinyhermes_transport_test                  PASSED in 2.4s

Executed 6 out of 6 tests: 6 tests pass.

$ bazelisk build //packaging:tinyhermes_deb --config=remote --config=zero --config=release
Target //packaging:tinyhermes_deb up-to-date:
  bazel-bin/packaging/tinyhermes_0.1.0-1_arm64.deb
INFO: Build completed successfully, 35 total actions
```

## Measured on `lmao-dark`

`TINYHERMES_METRICS` was set for the runs; the file is written at exit.

| Measurement | Value |
|---|---|
| first paint (wizard / chat) | 29 ms / 26 ms |
| median frame, wizard idle | **5.9 ms** (render 1.4, flush 4.6; n=44) |
| median frame, chat idle | **7.7 ms** (render 2.4, flush 5.3; n=55) |
| `VmHWM` | 4.7 MB wizard idle; 5.2 MB after a full wizard + live turn |
| screens | 8 (Welcome … Done) |

The wizard's steady-state frames are *faster* than the chat's, so setup adds
nothing to the chat's frame time; the live-turn capture took the same path as a
normal turn.

## NOT VERIFIED

- **Password-once authorization.** Dropped, as the issue allows; the public-key
  path is the fallback.
- **Joining a tailnet from the device.** `tailscale up` is shown, never run; the
  device has no `OperatorUser`, so the app cannot join one itself.
- **A newly generated key reaching a live turn.** The generated
  `~/.ssh/tinyhermes_ed25519` was exercised on the host (0600, idempotent,
  public half readable), but the gateway only authorizes the device's existing
  `id_ed25519`; adding the new key to `authorized_keys` would modify the
  gateway, so the live-turn path with a new key was not run. The wizard prefers
  the existing key, which is the path the captures show.
- **A store install with root.** The `.deb` install and the sandbox isolation
  step are the owner's, as recorded in `docs/p5/README.md`.
