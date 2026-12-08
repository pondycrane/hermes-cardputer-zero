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
a LAN, choose `n: no tailnet — use the LAN` on Network (Enter does the same):
the wizard says `same network only` and still writes a usable config.

The wizard is also available later:

- `/setup` in the chat except while a turn is streaming. The command is refused
  only in `State::Working`, with `streaming — /setup refused`, so setup cannot
  tear the panel out from under a live turn; the other chat states accept it.
- `s` on the dead/error screen, when the prompt is empty. That is the screen
  whose status bar says `starting` or `gateway closed` and whose log line is
  the only other clue; the key is documented on that screen as `s: setup`.

## Screens

The step name is in the status bar. Ten 14 px body rows fit 320×170; fields
scroll horizontally with a caret.

| Screen | Asks for | Enter |
|---|---|---|
| **Welcome** | what is required (a computer running Hermes, reachable over your network); with no tailnet, `Works over your LAN with no Tailscale.` | next |
| **Network** | reads `tailscale status --json`; Running → `tailnet: <CurrentTailnet.Name> · N peers`; NeedsLogin → the `AuthURL`, `sudo tailscale up` and **Re-check** (`r`), plus `n: skip login — use the LAN`; no tailscale / Stopped → `same network only` and the `n: no tailnet — use the LAN` choice | next (or `n`: use the LAN) |
| **Gateway** | a tailnet peer picker (online first, `HostName · OS`, at most `PEER_ROWS` = 3 peer rows, then `+N more`) only when peers exist, plus `type an address…`; picking stores the peer's MagicDNS name. A typed host is validated (non-empty, no `://`, no `/`) | pick / add, then next on an empty field |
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
re-runs the probe without leaving the screen, and `n` takes the LAN-only path
when the tailnet is not running.

## What it writes

```toml
[gateway]
hosts       = ["gateway.example.ts.net"]
user        = "alice"
ssh_key     = "~/.config/tinyhermes/id_ed25519"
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
- The private key never leaves its own directory — `~/.config/tinyhermes/` for
  a key the wizard creates, or `~/.ssh/` for a legacy key it reuses; only its
  path is written. The known-hosts file is
  `~/.config/tinyhermes/known_hosts`, beside the config, never `~/.ssh`.

The loader matches the canonical `[gateway]` table; `[ gateway ]` (spaces) and
`[[gateway]]` (array of tables) are not matched and are ignored, so a
hand-edited variant is not round-tripped. The writer always emits `[gateway]`.

### Carried-over config (issue #29)

On first run, if `~/.config/tinyhermes/config.toml` (or `$ZERO_CONFIG`) does not
exist and the previous Python client's `~/.config/zeroagent/config.toml` carries
a usable `[gateway]`, the client writes that table into its own config at 0600
**before deciding `configured`**. A store build therefore recovers the gateway
the device has been using instead of reading as lost settings; an existing
config is never overwritten. Welcome names the carried-over host
(`kept the gateway this device was using: 192.168.50.153`) when `/setup` is
opened in the same process that adopted the gateway; a later launch does not
repeat the note, because adoption only runs when the config file is absent.

The default `ssh_key` is now `~/.config/tinyhermes/id_ed25519`; a device that
still has `~/.ssh/id_ed25519` keeps using it when the config leaves the key at
its default, so an unsandboxed deployment keeps working without a reconfigure.

The adopted `[gateway]` keeps the legacy `ssh_key` only when its expanded path
exists; otherwise it writes the sandbox-legal default, so the adopted config
and `/setup`'s advice name the same path. `/dev/null` (the keyless rung) exists
and is kept. Under a store launch `~/.ssh` is a tmpfs, so a legacy key at
`~/.ssh/id_ed25519` is absent: the adopted config names
`~/.config/tinyhermes/id_ed25519`, and the first run still shows
`hermes offline` / `ssh key ... missing` until `/setup` creates that key and
its public half is authorized on the gateway. Adoption cannot create or
authorize the key itself, so this first-run limitation stands.

## Credential ladder

1. **Tailscale SSH, keyless.** `ssh -o BatchMode=yes user@host true` with no
   key. If it passes, the wizard records `ssh_key = "/dev/null"` and the chat
   uses keyless SSH. This is the first rung and is tried before any key.
2. **Public key.** If keyless fails, the wizard probes
   `~/.ssh/id_ed25519` when the device already has one. That is the device's
   existing key, so an already-authorized install keeps working unsandboxed.
   When there is no key, `ssh-keygen -t ed25519` creates
   `~/.config/tinyhermes/id_ed25519` (0600, directory 0700) — the config
   directory, not `~/.ssh`, because a store launch replaces `~/.ssh` with a
   tmpfs — and the Credential screen shows the exact line to run on the gateway:

   ```sh
   mkdir -p ~/.ssh && echo '<pubkey>' >> ~/.ssh/authorized_keys
   ```

   The line is display-wrapped into 52-character rows; the whole key is
   reachable with Up/Down (the row shows `n/m · Up/Down scroll`). Press Enter to
   re-check. The public half is also at
   `~/.config/tinyhermes/id_ed25519.pub` for copying over the network.

   Every probe and the chat's tunnel pass `ssh -F /dev/null` and a
   `UserKnownHostsFile` in the config dir, so `/etc/ssh` and `~/.ssh/config`
   are not read. An alias from `~/.ssh/config` does not apply: enter the real
   host. A saved config that still names `~/.ssh/id_ed25519` fails under the
   sandbox with `ssh key ~/.ssh/id_ed25519 missing: /setup creates one under
   ~/.config/tinyhermes`; rerun `/setup`.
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
first run with no config. With an unreachable gateway (`192.0.2.1`) it paints
`starting` — status bar `hermes …`, no model, no session — and stays there for
the ~8 s connect timeout before `offline`; captured within 2 s
(`before-first-run-starting-device.png`), which is the §9 before image. With
the gateway reachable it silently used the compiled-in deployment defaults,
dialed it and resumed the owner's session (`before-first-run-device.png`,
status `ready`): there was no screen that asked what to connect to. The wizard
frames are the new binary on the same device with
`~/.config/tinyhermes/config.toml` and the legacy
`~/.config/zeroagent/config.toml` moved aside. The loader deliberately falls
back to the legacy file for P6 compatibility, so a device that has it is already
configured; a fresh store install has neither file and opens the wizard.

| | |
|---|---|
| ![before: the old client in starting](before-first-run-starting-device.png) | ![welcome](welcome-device.png) |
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

`052916b` is the PR head the first review read; `a26886e` is the first fix
round (the 13 change requests), and `57d5783`/`da10555` the second (the four
code findings and their tests). The screens are from the fix round; the Done
capture is re-taken on the current head's LAN-only run, because the earlier
`fix-done` capture was taken while the test was still running and showed the
Test screen, not Done. Both sides are the same device, 320×170, first run with
a temporary config path, so the comparison is the screen change only.

| Before (`052916b`) | After (fix round) |
|---|---|
| ![network: tailnet up, no peer list](network-device.png) | ![network: current tailnet name and peer count](fix-network-device.png) |
| ![gateway: typed host only](gateway-device.png) | ![gateway: online-first peer picker](fix-gateway-device.png) |
| ![credential: wrapped pubkey, no command](credential-device.png) | ![credential: exact authorized_keys line](fix-credential-device.png) |
| ![done: hosts/user/hermes/key only](done-device.png) | ![done: config path and mode](fix-done-device.png) (both sides use the LAN address `192.168.50.153`) |
| ![dead: ask hermes…, no setup key](fix-dead-before-device.png) | ![dead: s: setup](fix-dead-device.png) |

`fix-notail-network-device.png` is the same Network screen with `tailscale`
absent from `PATH`: `no tailnet · same network only`, `tailscale is not
installed`, and the wizard still completes over a LAN address. The
`fix-welcome-device.png` capture shows the §3.2.1 Welcome wording
(`TinyHermes needs a computer running Hermes, reachable over your network.`)
and the tailnet summary without a doubled `tailnet:` prefix.
`fix-baduser-credential-device.png` is a wrong SSH user (`wronguser`): the
Credential step reports `wronguser@…: Permission denied` instead of hanging.
DoD 6's wrong-user check is that Credential capture; the Test screen's broken
capture (`test-broken-device.png`) is a wrong `hermes`, not the wrong user.

### Timed first run (DoD 2)

Both owner configs were moved aside and `ZERO_CONFIG=/tmp/th-wizard.toml` was
cleared before the launch. The client started at `1796112883.024` and the
wizard wrote the config at `1796112914.163`: **31.1 s** from cleared config to
saved config, including the four-step test (~15 s). The tailnet host was
`selfhost.tailab9655.ts.net`; the Done screen shows the path and mode, and the
chat opens after Save:

| | |
|---|---|
| ![timed run: Done](timed-done-device.png) | ![timed run: chat after Save](timed-chat-device.png) |

The written file (0600, owner `pondycrane`):

> These P4-era transcripts predate issue #23: on a device without
> `~/.ssh/id_ed25519` the wizard now writes
> `ssh_key = "~/.config/tinyhermes/id_ed25519"`; a device that already has the
> SSH key keeps `~/.ssh/id_ed25519`.

```
$ stat -c '%a %U:%G' /tmp/th-wizard.toml
600 pondycrane:pondycrane

$ cat /tmp/th-wizard.toml
[gateway]
hosts       = ["selfhost.tailab9655.ts.net"]
user        = "pondycrane"
ssh_key     = "~/.ssh/id_ed25519"
hermes      = "/home/pondycrane/.local/bin/hermes"
local_port  = 48630
remote_port = 48629
ssh_ctl     = "/tmp/tinyhermes-ssh.sock"
```

### LAN-only run (DoD 3)

`tailscale` was removed from the client's `PATH` (`PATH=/tmp/nostail` with only
`ssh`): Network says `no tailnet · same network only` / `tailscale is not
installed`, the wizard continues, and the four-step test passes over
`192.168.50.153`. The same run saved `/tmp/th-lan.toml` in **30.6 s** from
cleared config to save, and the chat completed a live turn over the LAN:

| | |
|---|---|
| ![LAN-only: Done](fix-done-device.png) | ![LAN-only: live turn](fix-lan-reply-device.png) |

The written file (0600, owner `pondycrane`):

```
$ stat -c '%a %U:%G' /tmp/th-lan.toml
600 pondycrane:pondycrane

$ cat /tmp/th-lan.toml
[gateway]
hosts       = ["192.168.50.153"]
user        = "pondycrane"
ssh_key     = "~/.ssh/id_ed25519"
hermes      = "/home/pondycrane/.local/bin/hermes"
local_port  = 48630
remote_port = 48629
ssh_ctl     = "/tmp/tinyhermes-ssh.sock"
```

The `Stopped` tailnet branch is not captured on the device: stopping
`tailscaled` would take the device off the tailnet. It is unit-tested; the
absent-tailscale branch above is the real LAN-only run.

### Issue #29 evidence

`8dfe1d0` is the change; the before side is `88d9646` (the PR #28 merge on
`main`). Both sides are the same device (`lmao-dark`, `192.168.50.132`,
320×170, standalone launch), with a temporary `HOME`/`ZERO_CONFIG` and
`PATH=/tmp/nostail` holding only `ssh`, so `tailscale` is absent — the
LAN-only scenario. The named device `lmao-light` was unreachable during this
run (`No route to host`), so its hardware check is **NOT VERIFIED**; the
captures below are from `lmao-dark`, a real Zero, not the named unit.

| Before (`88d9646`) | After (`8dfe1d0`) |
|---|---|
| ![welcome: Tailnet: no tailnet · same network only, no LAN line](29-before-welcome-device.png) | ![welcome: Works over your LAN with no Tailscale.](29-after-welcome-device.png) |
| ![network: No tailnet? Continue: same network only.](29-before-network-device.png) | ![network: n: no tailnet — use the LAN](29-after-network-device.png) |
| ![gateway: Pick a tailnet peer, or type a host.](29-before-gateway-device.png) | ![gateway: Type the gateway's address.](29-after-gateway-device.png) |

The Gateway before/after pair is the same Network → Gateway step: Enter on the
before side, `n` on the after side. The after-side Welcome also shows the
carried-over note when `/setup` is opened in the same launch that adopted the
config:

![welcome: kept the gateway this device was using: 192.168.50.153](29-after-adopted-welcome-device.png)

That run had no `~/.config/tinyhermes/config.toml` and a legacy
`~/.config/zeroagent/config.toml` with the previous build's gateway; the client
wrote `~/.config/tinyhermes/config.toml` at **0600** before deciding
`configured`, opened the chat instead of the wizard, and the `/setup` wizard
then named the carried-over host. The chat itself was **`hermes offline`**: the
adopted `~/.ssh/id_ed25519` did not exist under the temporary `HOME`, so the
frame was the dead screen issue #29 §3 describes, not a working chat. The
sample below is from that pre-fix run; the fix now writes
`~/.config/tinyhermes/id_ed25519` when the legacy key is absent (see
"Carried-over config" above):

```
$ stat -c '%a %U:%G' /tmp/th-29-adopt-home/.config/tinyhermes/config.toml
600 pondycrane:pondycrane

$ cat /tmp/th-29-adopt-home/.config/tinyhermes/config.toml
[gateway]
hosts       = ["selfhost.tailab9655.ts.net", "192.168.50.153"]
user        = "pondycrane"
ssh_key     = "~/.ssh/id_ed25519"
hermes      = "/home/pondycrane/.local/bin/hermes"
local_port  = 48630
remote_port = 48629
ssh_ctl     = "/tmp/tinyhermes-ssh.sock"
```

The before side of the adoption note has no equivalent line; the note is new.
The `lmao-light` device is the unit named in the issue; the captures above are
from `lmao-dark` because `lmao-light` did not answer.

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

The `grep` is the key-path run; the password-once path was dropped (the issue
allows it), so there is no password-path log to grep.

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
//crates/tinyhermes:tinyhermes_test                                      PASSED in 0.6s
//crates/tinyhermes-core:session_flow_test                               PASSED in 0.5s
//crates/tinyhermes-core:tinyhermes_core_test                            PASSED in 0.3s
//crates/tinyhermes-input:tinyhermes_input_test                          PASSED in 0.3s
//crates/tinyhermes-panel:tinyhermes_panel_test                          PASSED in 0.3s
//crates/tinyhermes-transport:tinyhermes_transport_test                  PASSED in 2.5s

Executed 6 out of 6 tests: 6 tests pass.

$ bazelisk build //packaging:tinyhermes_deb --config=remote --config=zero --config=release
Target //packaging:tinyhermes_deb up-to-date:
  bazel-bin/packaging/tinyhermes_0.1.0-1_arm64.deb
INFO: Build completed successfully, 1 total action

$ git diff origin/main -- crates/tinyhermes-panel/testdata crates/tinyhermes/src/golden.rs
(no output)
```

## Measured on `lmao-dark`

`TINYHERMES_METRICS` was set for the runs; the file is written at exit. The
frame time is `render_us + flush_us` per frame, the same method on both
revisions: the `2fe598e` binary (`/home/pondycrane/th-base/tinyhermes`) and the
current code head `b87d708` (`/home/pondycrane/th-r3/tinyhermes`), same prompt
and resumed session, 320×170. Each chat measurement was repeated three times
(three idle runs and three connected-turn runs per revision).

| Measurement | `2fe598e` (baseline) | `b87d708` (current head) |
|---|---|---|
| median frame, chat idle (3 runs) | **3.95 / 4.36 / 4.54 ms** (range 3.95–4.54; render 1.0–1.2, flush 3.3; n=64–66) | **4.03 / 4.42 / 4.06 ms** (range 4.03–4.42; render 1.0–1.2, flush 3.4; n=65) |
| median frame, chat connected turn (3 runs) | **4.54 / 4.05 / 4.52 ms** (range 4.05–4.54; render 1.1–1.2, flush 3.3; n=107–113) | **4.04 / 4.42 / 4.60 ms** (range 4.04–4.60; render 1.0–1.3, flush 3.2–3.4; n=111–115) |
| median frame, wizard idle | — | **5.9 ms** (render 1.4, flush 4.6; n=44; from the wizard runs) |
| first paint (chat) | 20–25 ms | 20–25 ms |
| first paint (wizard) | — | 29 ms |
| `VmHWM` | — | 5.2–5.6 MB chat; 4.7 MB wizard idle |
| screens | — | 8 (Welcome … Done) |

The earlier `7.7 ms` chat-idle figure was a long-reply turn (the capture
scrolled a long answer), not an idle chat. The earlier single-run pair measured
4.17 ms (baseline turn) vs 5.03 ms (head turn); the repeated runs give
3.95–4.54 ms (baseline idle), 4.03–4.42 ms (head idle), 4.05–4.54 ms (baseline
turn) and 4.04–4.60 ms (head turn), so the run-to-run spread is about 0.5–0.6 ms
and the head and baseline medians overlap. The 0.86 ms single-run difference is
within the ~1 ms session-to-session variation (the earlier session's head —
the same chat code — measured 5.03 ms, and the repeated `b87d708` runs give
4.04–4.60 ms; the panel's thermal state moves the median by that much), not a
steady-state frame-time addition. The head's
chat medians are below the 5 ms budget (the median is 4.0–4.6 ms; the p90 is
4.8–5.7 ms on most runs), and the setup code is not on the chat path (`setup`
is `None` while the chat runs).

The wizard's own steady-state frames are 5.9 ms (measured on the `da10555`
wizard runs; `b87d708` changes only the Welcome copy, not the frame cost). That
is accepted for the wizard screens: DoD 7's 5 ms budget is the chat path's frame time — the live
conversation's streaming updates — and the wizard is a static setup flow that
is read and advanced by a keypress, not streamed, so its frames are not
chat-path frames. The 5.9 ms is the wizard render (1.4 ms) plus the panel's
full-frame flush (4.6 ms); a keypress is on screen within one frame (~6 ms),
which is fine for setup. The live-turn capture after saving took the normal
chat path.

## NOT VERIFIED

- **Password-once authorization.** Dropped, as the issue allows; the public-key
  path is the fallback.
- **`NeedsLogin`/`Stopped` on device.** Not captured: logging out or stopping
  `tailscaled` would change the device's tailnet state. Both branches are
  unit-tested; the absent-tailscale branch is the LAN-only run above.
- **Save → reconnect at the client level.** The reconnect after Save is
  exercised by the device runs above; the client-level `SetupExit::Chat` path
  has no dedicated unit test (it would need a fake tunnel).
- **Store screenshots.** `packaging/screenshots/` holds exactly the six
  captures the listing carries, all fresh 320x170 frames from the head binary
  on `lmao-dark`: the wizard welcome plus the five chat states (tool rows,
  clarify prompt, resume picker, resume on launch, failed tool). The answered
  clarify capture and the stale `setup-test.png` were dropped — the store
  policy caps a listing at six, so an unlisted capture is dead weight.
- **Joining a tailnet from the device.** `tailscale up` is shown, never run; the
  device has no `OperatorUser`, so the app cannot join one itself.
- **A newly generated key reaching a live turn.** The config-dir key path
  (`~/.config/tinyhermes/id_ed25519`, 0600) reached a live turn under the
  sandbox; the key was the device's authorized `id_ed25519` copied there, not
  a newly generated one. Generating a new key is host/unit-tested (0600,
  idempotent, public half readable); adding a new public key to the gateway's
  `authorized_keys` would modify the gateway, so the live-turn path with a
  freshly generated key was not run.
- **A store install with root.** The extracted `.deb` binary under the shell's
  sandbox argv (temp `HOME`/`ZERO_CONFIG`) completed the wizard's four-step
  test and a live turn on `lmao-dark` (frame: `live-turn-device.png`); the
  real tile tap and root `dpkg -i` remain the owner's step, as recorded in
  `docs/p5/README.md`.
