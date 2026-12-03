# P5 — store packaging

Phase P5 of issue #10: the CardputerZero store package. Everything the
submission needs lives in the repo; nothing is submitted (the store PR and
the demo video are owner-approved steps).

## What exists

- **`app-builder.json`** (repo root) — the full metadata set of issue §7:
  `app_name` TinyHermes, `package_name` `tinyhermes`, `version` 0.1.0, and a
  `store` section with the one-line summary (52 chars, under the 80 cap), a
  detail-page description, `categories` `[AI, Development]`, all seven
  `permissions` (`network: true`, the rest false), `license` MIT,
  `source_repo`, `author` pondycrane / pondycrane@gmail.com, `share_code`
  `THMS`, `icon` and six `screenshots` pointing at `packaging/`.
- **`packaging/tinyhermes.png`** — the 256×256 store icon (the
  recommended size): the app's own artwork, a baby with headphones, redrawn
  from the 100×100 original (Lanczos upscale, then a 12-colour median-cut
  quantise so the flat-vector edges stay crisp). Square, **no
  rounded-corner mask and no border**; the transparent surround is kept,
  as half the accepted catalog icons do (`clawputer`, `cz-peers`, `czx`,
  `camillia`, `cardputer-mdx`, `esp32c5-spectrum`). It replaces the
  100×100 P0 placeholder at the same deb path.
- **`packaging/screenshots/`** — the P5-era six PNGs, **exactly 320×170**,
  taken from the real device captures of the P4-head binary (`docs/p4/`): a
  turn with tool rows, the clarify prompt bar, the answered card, the
  `/resume` picker, resume-on-launch, and a failed tool in red. Issue #23
  replaced these with seven fresh captures (six chat states + the wizard
  welcome); six are listed.
- **`packaging/BUILD.bazel`** — the deb gains the accepted-package control
  fields (`Section: APPLaunch`, `Priority: optional`, `Homepage`), still no
  `Depends` at all. Output name unchanged:
  `tinyhermes_0.1.0-1_arm64.deb`.

## The .deb (built with `tools/build-on-op4.sh`, i.e. op4 + `--config=remote --config=zero --config=release`)

- `/usr/bin/tinyhermes` — the static musl aarch64 binary, **1 654 656 B**
  (unchanged from P4: P5 touches no code), 0755.
- `/usr/share/APPLaunch/applications/tinyhermes.desktop` — `Type`, `Name`,
  `Exec`, `TryExec`, `Icon`, `Comment`, `Terminal=false`, plus the three
  `X-Gh0st-*` keys (`Bars=both`, `Background=true`, `Sandbox=false`), 0644.
  Issue #23 later moved to the plain stock five-key entry. This is the
  **only** desktop entry the package ships. The shell scans
  both `/usr/share/gh0st/applications` (`ours`) and
  `/usr/share/APPLaunch/applications` (`stock`), keying apps by file name
  (`apps::App::file` is "unique across both folders"); a second copy in the
  other folder under the same name is deduped, but a second entry under a
  *different* name (`zeroagent.desktop`, the Python client, retired in P6)
  showed a second tile. Both classes get the shell link: `run.rs` calls
  `Link::pair()` and passes the app's end to `child::spawn_with` for every
  launch, which the child exports as `GH0ST_SHELL_FD`. The store requires the
  `usr/share/APPLaunch/applications/<name>.desktop` path
  (`install_path_policy.py:110`), and `usr/share/gh0st/**` is not an
  allowed root, so the entry lives here and carries the grid keys itself.
- `/usr/share/APPLaunch/share/images/tinyhermes.png` — the 256×256 icon, 0644.
- Data tar owned `0/0` throughout — the same thing `dpkg-deb
  --root-owner-group` produces.
- Control: `Package tinyhermes`, `Version 0.1.0-1`, `Architecture arm64`,
  `Section APPLaunch`, `Priority optional`, `Maintainer pondycrane
  <pondycrane@gmail.com>`, `Homepage` the repo, **no `Depends` field**.

## What the validation said

`czdev` is not installed on the worker host, not on op4, and AppBuilder does
not import (its publish module pulls a GitHub token and would perform the
upload/PR — which are owner-approved). So `czdev publish --deb` was **not
run**; instead its preflight was replayed line for line from the published
source (CardputerZero/AppBuilder `scripts/czdev/publish.py`), and the store's
own policy script — the exact file CI runs (`store_meta_policy.py`, fetched
from CardputerZero/packages) — ran against a staged
`pool/main/tinyhermes/` layout the way czdev's pre-check stages it:

- `.desktop` inside the deb ✓, no root systemd services ✓, package name
  valid ✓, version/arch/size parsed ✓, 1.6 MB ≤ 2 GiB ✓.
- `store_meta_policy.py`: **no blocking errors, no uniqueness errors**
  against all 249 published packages; one advisory warning — `consider
  adding locales` (localized title/summary).
- `THMS` — 0 of 249 packages use it (free); display name `TinyHermes` — no
  collision.
- Live store index (`Packages`, binary-arm64): no `tinyhermes` entry →
  "New package", so 0.1.0-1 clears the version-newer check.
- `check_maintainer`: the deb's Maintainer is not a template placeholder.
- No root invocation in the shipped code: `grep -rn 'sudo|pkexec|doas|setuid'`
  over `crates/`, `spike/`, `packaging/` matches only a comment in
  `crates/tinyhermes/src/bin/input_demo.rs` stating there is *no* sudo here.
  `tools/install-launcher.sh` used `sudo` (the helper was retired in P6), but
  it was a dev helper for the human's launcher install, not part of the deb
  and never run by the app.
- Config under `$HOME/.config/tinyhermes/` with the `~/.config/zeroagent/`
  migration: implemented in P4 (`crates/tinyhermes-core/src/config.rs`,
  `session.rs`), unchanged here.
- Fonts: system DejaVu preferred with the embedded face as fallback
  (`crates/tinyhermes-panel/src/font.rs`), JetBrains Mono only behind a
  probe that returns `None` when absent — never a hard dependency; the mono
  role is DejaVu Sans Mono.

## On the device (192.168.50.132, built on op4)

The deb was scp'd to the Zero, extracted with `dpkg-deb -x` into
`~/tinyhermes-deb-check` (no root — same method as P0) and its
`/usr/bin/tinyhermes` run: it resumed the stored session and came up
`ready` (`resumed · gateway`); the deb's icon is confirmed 256×256 inside
the extracted tree. `APPLaunch.service` was stopped for the panel and
restarted after (active again).

![the deb's payload binary running on the Zero](deb-payload-run-device.png)

## The isolation requirement (P5-era finding, superseded)

> **Superseded by issue #23.** The client now keeps its SSH key and
> known-hosts file under `~/.config/tinyhermes/` and runs under the sandbox;
> the Settings > Apps isolation switch is no longer a required first-run
> step. See `docs/p6/README.md` and the README. The P5-era finding below is
> kept as the historical record.

The app **cannot run sandboxed**. `gh0st-core/src/sandbox.rs` keeps `.ssh`
in `HIDDEN` and tmpfs's it into every sandboxed launch; the client reaches
the gateway only through an SSH ControlMaster plus a per-connection ticket,
so a sandboxed run has no identity key and every reconnect fails with
`reconnect failed: 9 not accessible: No such file or directory` (and, under
`--unshare-user`, `Bad owner or permissions on
/etc/ssh/ssh_config.d/20-systemd-ssh-proxy.conf` because root-owned files
read back as the overflow uid). Plain `ssh` from an ordinary shell on the
same device succeeds, which is what makes it look like a client bug.

`X-Gh0st-Sandbox=false` does **not** cover this, because
`apps::exempt()` only honours it for `app.ours` — an entry in
`/usr/share/APPLaunch/applications` is `ours: false`, so the key is
dropped and the launch is sandboxed anyway. The switch that does work is
the Settings > Apps one, i.e. `gh0st.app.<file>.isolate` in
`~/.config/gh0st/config.json`:

```json
"gh0st.app.tinyhermes_desktop.isolate": false
```

`isolation()` reads it before `exempt()`, and `run.rs`'s
`let sandboxed = self.on_device && iso.sandbox;` then spawns the binary
directly while still handing it the shell link. It is read at launch, so
the tile must be relaunched after setting it.

Verified with it set: the binary launched from a plain shell resumed the
stored session (`resumed · gateway`), drove a turn and the reply
(`RUST OK`) painted.

**This is an open store question, not a solved one:** a user who installs
from the store gets the sandboxed launch, and nothing in the deb sets that
key. Either the submission documents the switch as a required first-run
step, or the client stops needing `~/.ssh` (a non-SSH route to the
gateway). Do not claim the store build "just works" until one of those is
settled.

## NOT VERIFIED (owner steps)

- `dpkg -i tinyhermes_0.1.0-1_arm64.deb` and the launcher tile launch —
  need root; the artifact sits in the Zero's home ready for it.
- `czdev publish --deb` itself (dry run) — czdev is not installed anywhere
  reachable; the replay above covers its checks, but the command was not
  run.
- The store submission and the demo video (launch → features → exit) —
  owner-approved; also `THMS` must be re-verified against the catalog at
  submit time (free against the 249-package pool as of this phase).
