# First-run setup (issue #19)

A fresh install has **neutral gateway defaults**: no hosts, an empty SSH user,
and `hermes` as the remote command. In that state `tinyhermes` opens the setup
wizard instead of the chat and does **not** start the SSH tunnel. The wizard
writes `~/.config/tinyhermes/config.toml` (or `$ZERO_CONFIG`) and then enters
the chat; from then on the file marks the install as configured.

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
| **Network** | reads `tailscale status --json`; shows `tailnet up · name · N peer(s)`, `tailnet down · state`, or `tailnet unavailable · …` | next |
| **Gateway** | hostnames, tried in order. Type one, Enter adds it; Up/Down select; Enter on an empty field advances once a host exists | next |
| **SSH user** | the account on the gateway | next |
| **Credential** | the credential ladder (below), with the public key and the check result | check / continue |
| **Hermes** | the remote `hermes` command; neutral default `hermes` | run the test |
| **Test** | ssh, hermes, attach, ws — one row each | done, or back to the failing field |
| **Done** | a summary of what will be written | **save and enter the chat** |

`Esc` goes back one screen. On the gateway screen it first clears the typed
host, then removes the selected host, then goes back. On **Welcome** from
`/setup` it returns to the chat without saving. On a first run there is no chat
to return to, so the note says `save or quit (Ctrl+C)`; the only exits are
save or quit. `Ctrl+C` quits from any screen.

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

- Path: `$ZERO_CONFIG` when set, else `~/.config/tinyhermes/config.toml`.
- Mode **0600**, directory 0700. Written to a temp file, `fsync`ed, renamed,
  `chmod 0600`, and the directory is `fsync`ed. A partial write never replaces
  a working config.
- The other tables (`[device]`, `[remote]`) are preserved verbatim; the writer
  replaces only `[gateway]`.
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
   and the Credential screen shows its public half, wrapped so the whole key is
   readable. Add it to the gateway's `~/.ssh/authorized_keys`, then press Enter
   to re-check. The public half is also at
   `~/.ssh/tinyhermes_ed25519.pub` for copying over the network.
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
three → Hermes. The rows keep the failure detail so the next attempt has a
clue. On success, Enter goes to Done; Done's Enter saves and enters the chat,
which reconnects through the saved gateway.

## Recovering from a failure

- **`tailnet down`** — the wizard cannot join a tailnet: `tailscale up` needs
  an operator or root and returns `Access denied: checkprefs access denied` as
  a normal user. The Network screen shows the command to run elsewhere (or with
  the right privileges); it never runs it.
- **`tailnet unavailable`** — `tailscale status --json` did not parse or
  `tailscaled` is not answering. The wizard still works over the LAN or a
  tailnet address; the status is informational.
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
entered the chat. The device's original config was restored afterwards.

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
