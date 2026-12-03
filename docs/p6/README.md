# P6 — parity proof and retirement

Phase P6 of issue #10: run the Python `zeroagent` client and the Rust
`tinyhermes` client side by side on the same sessions, diff their behaviour and
captures, then remove the Python client. This directory holds the parity table,
the paired captures and the device measurements. The branch is
`agent/zero-rust-p6-cf21cdfdd348`, based on `origin/main` at `9d0f2c2`.

The Rust artifact measured here was built with `./tools/build-on-op4.sh`
(`bazelisk build //packaging:tinyhermes_deb --config=remote --config=zero
--config=release`) and is the same binary that is in
`dist/tinyhermes_0.1.0-1_arm64.deb`: 1 664 584 B, sha256
`c54ef913105b195b8a972da232fe173f663ccc1070dfc4296e4f6c09a3e66d7e`.
It was extracted from the deb and installed at `~/bin/tinyhermes-p6` on the
Zero (`192.168.50.132`); `APPLaunch.service` was stopped for the panel and
restarted afterwards.

## How the comparison was run

Both clients ran on the same device, against the same gateway, with the same
320×170 panel, default theme and the same `last_session` files. They cannot run
at the same time — the panel has one writer — so the runs are sequential, with
the client stopped and the panel freed between them.

- **Python**: the `zeroagent` file from this branch before deletion, copied to
  the device as `~/bin/zeroagent-p6.py`, with the same `zeroconf.py`. Its
  config needed one temporary deployment edit: the current gateway serves a
  dynamic `endpoint.api_origin` port (`127.0.0.1:50279`), while the Python
  client uses the fixed `remote_port = 48629`. The edit set `remote_port =
  50279`; this is a real Python limitation, not a parity claim. No source file
  was changed.
- **Rust**: the binary above, launched from `~/bin/tinyhermes-p6`. It reads the
  served port from `hermes gateway attach` and needs no port edit.
- **Drive**: `zremote` (retargeted to the Rust control socket for the Rust
  runs) and the same JSON control commands; `dd if=/dev/fb0 bs=1 count=108800`
  for each capture, decoded on the worker host with PIL + numpy.
- **Compare**: `/tmp/parity-diff.py`-style line bands (rows containing
  non-background pixels), palette counts and a pixel diff. Exact pixel equality
  is only meaningful when the transcript text is the same; across separate
  turns the content differs, so the line-band positions and state transitions
  are the comparison.

The stored sessions used were Session A
(`local-abd9087ec949353bd66c41cbcf6b220982aef18da09569f385a5ebbc412753ad`,
marker `412753ad`) and Session B
(`local-1d89af91fc9d9d4555c4dc7131e1a71a0d670b003b3e0035afa83e8bc5750031`,
marker `5750031`). Clarify/approval prompts are live-only, so those captures
are separate turns with the same prompt text, not the same stored session.

## Parity table

| Behaviour | Python evidence | Rust evidence | Verdict |
|---|---|---|---|
| Transcript layout, wrap points, colours, tool-row squashing | `python-resume.png` (resume Session A) | `rust-boot.png` (Rust resume-on-launch, Session A) | **Match.** Same body background `(8,16,16)`, panel `(16,24,33)`; 10/11 text bands align within 1 px; 7 837/54 400 pixels differ (antialiasing and font raster, not layout). |
| Live turn layout | `python-live2.png` (Session B turn 2) | `rust-live2.png` (same stored session, separate turn) | **Match.** Bands align within 2 px; the extra Rust band is the two-line reply vs Python's one-line reply (content, not layout); 7 929/54 400 pixels differ. |
| Input editing | `python-input.png` | `rust-input.png` | **Match.** Typed text appears in the same input row; same hint/bar; separate clean session. |
| Backspace | `python-backspace.png` | `rust-backspace.png` | **Match.** One character removed, cursor and bar unchanged. |
| Esc clears input | `python-esc.png` | `rust-esc.png` | **Match.** Input becomes `» ask hermes…`, transcript unchanged. |
| Scroll | `python-scroll.png` | `rust-scroll.png` | **Match.** With content that fits, both clamp and leave the frame unchanged. |
| Reasoning toggle | `python-thought-off.png`, `python-thought-on.png` | `rust-thought-off.png`, `rust-thought-on.png` | **Match.** Existing thought rows stay visible; the toggle gates new reasoning. |
| `/resume` picker | `python-picker.png` | `rust-picker.png` | **Match in layout/keys.** Same page header, session rows, markers, `Enter`/`Esc` behaviour. Contents differ because the session list evolved between runs; the Rust list includes sessions created by the Python runs. |
| Picker cancel | `python-picker-cancelled.png` | `rust-picker-cancelled.png` | **Match.** `resume cancelled` note and the transcript return. |
| `/help` | `python-help.png` | `rust-help.png` | **Match.** Same `commands: /new · /resume · /help · /quit`; the Rust capture shows the line twice because `/help` was submitted twice during capture, not because the client repeats it. |
| Clarify prompt bar | `python-clarify.png` | `rust-clarify.png` | **Match.** `⚑ clarify` row, question, `[1]… [2]…` choices, `» pick 1-9, Enter`; 12 791/54 400 pixels differ because the question text differs. |
| Answered clarify | `python-clarify-answered.png` | `rust-clarify-answered.png` | **Match.** Result JSON, `clarify` row, choices dimmed, `→ 1`, `» ask hermes…`. |
| Approval prompt bar | none | none | **NOT VERIFIED on device.** No approval prompt could be produced; see below. The ported suite covers both transports and answer mapping. |
| `/new`, `/quit` | ported suite | ported suite | **State transitions covered**, no device capture of `/new` or `/quit`; see NOT VERIFIED. |
| `last_session`, resume-on-launch | `python-resume.png` | `rust-boot.png` | **Match.** Rust reads `~/.config/tinyhermes/last_session` and migrates `~/.config/zeroagent/last_session` on first run; both resumed Session A. |

### The clarify bug found by the comparison

The first Rust clarify capture had a stale `◌ clarify` generating row above the
real `⚑ clarify` row. Cause: a `message.delta` with `"text": null` created an
empty agent block between `tool.generating` and `tool.start`, so `tool.start`
did not pop the generating placeholder. Python drops the null delta. The fix is
in `crates/tinyhermes-core/src/app.rs` (ignore null text) with the regression
test `null_message_delta_does_not_strand_a_generating_row`; the rebuilt binary
was recaptured. The stale row is gone in `rust-clarify.png`.

## Device measurements

### Peak RSS

`TINYHERMES_METRICS=/tmp/tinyhermes-metrics.txt` writes `rss_kb` from
`/proc/self/status` `VmHWM` at exit. A fresh one-turn run ended at
`rss_kb=4644` (4.53 MiB); an idle `/proc/<pid>/status` read was `VmRSS/VmHWM
4 620 kB`. The target is < 10 MB; Python's issue baseline is 50.4 MB.

The first new-binary reading was 23 664 kB. Cause: `FontStore::load()` eagerly
read the 19 484 784-byte Noto CJK collection into a `Face` that drawing never
used (CJK renders with DejaVu `.notdef`, as in Python). The client now probes
the collection path for a diagnostic note only and keeps no face; the
`ttc_collection_index_is_explicit` test still parses the TTC directly. This is
the deliberate "CJK probe only" difference; it is what brings RSS under the
target.

### First paint

Two labels, because they measure different spans:

- **In-process**: `first_paint_us=23 739` (23.7 ms) from `run()` entry to after
  the first `render_frame`; this excludes exec/loader. A second run was
  20 873 µs. Target < 150 ms.
- **Exec to first framebuffer write**: `strace -tt -e trace=execve,pwrite64`
  shows `execve` at 13:37:21.755812 and the first `pwrite64` at
  13:37:21.844891 — **89.079 ms** under `strace`. That includes loader and
  syscall tracing overhead; the uninstrumented exec span was not separately
  timed, but the in-process number plus the loader gap is far below 150 ms.
  Both measured spans pass.

Python's issue baseline is 1.04 s; P1's later Python measurements were 761–818
ms warm / 762 ms cold after its own fixes, so the comparison here is against
the issue's baseline, not a fresh Python timing.

### Frame

`TINYHERMES_METRICS` writes `frameN_us`, `render_us` and `flush_us` per frame.
For the 128-frame fresh turn in `rust-metrics.txt`:

| span | p50 | p95 | max | under 5 ms |
|---|---|---|---|---|
| render | 0.85 ms | 1.11 ms | 2.41 ms | 128/128 |
| render + flush | 5.49 ms | 6.42 ms | 23.74 ms (frame 0) | 45/128 |

A one-row thought toggle (`rust-metrics-toggle.txt`) ended at
`frame26_us=3 289 render_us=389 flush_us=2 899` — **3.29 ms**, under 5 ms.
Render-only frames always pass. The **full streaming frame does not meet the
5 ms target**: flush dominates (p50 4.55 ms), and only 45/128 streaming frames
are under 5 ms. This is stated as a partial result, not a pass; the render
target and the one-row changed-frame target are met.

## Deliberate differences

1. **No `EVIOCGRAB`.** The client reads the keypad passively when the gh0st
   shell link is present, and the shell keeps the gesture; hold-Esc is the
   shell's 3000 ms threshold. A standalone run has no shell link and no grab.
2. **Panel/keymap paths from the environment.** `ZERO_FB` and `ZERO_KEYPAD`
   override the defaults; the client does not hard-code the panel.
3. **Config under `~/.config/tinyhermes/`.** `~/.config/zeroagent/` is a legacy
   fallback (panel/keypad only for the device config), and `last_session` is
   migrated on first run.
4. **Identity is still the SSH key, not the keyring.** The transport uses
   `ssh_key` through the ControlMaster. The Secret Service keyring sketched in
   §5/P3 is **not implemented**. The wizard's own key lives under
   `~/.config/tinyhermes/` so a sandboxed store launch can see it; a device
   that already has `~/.ssh/id_ed25519` keeps using it unsandboxed.
5. **Dirty-row flush.** The Rust client writes changed rows instead of
   repainting the full frame; this is what makes the render/flush split above
   meaningful.
6. **Dynamic gateway port discovery.** Rust reads the served
   `endpoint.api_origin`/`url` port; Python's fixed `remote_port` needed the
   temporary edit described above.
7. **CJK probe only.** See the RSS section: the Noto collection is probed, not
   held; drawing uses DejaVu `.notdef` exactly as Python did.
8. **Startup/resume timing.** Both clients paint the header quickly but wait
   for the gateway before the resumed transcript appears; the Rust resume
   capture needed ~8 s, while a 5 s capture showed only the header. This is a
   gateway/resume cost, not a first-paint failure.

The header marker OCR difference (`5750031` in Python vs `750031` in the Rust
capture) is a font/OCR artifact, not a confirmed code difference: the Rust
marker is the last 8 characters of the stored session id. No code change was
made for it.

## Store installs and the sandbox

The `.deb` entry is installed under `/usr/share/APPLaunch/applications`, which
the shell treats as a stock entry (`ours: false`), so a store launch runs under
the launcher's `bwrap` sandbox. TinyHermes is built for that:

- every `ssh` passes `-F /dev/null` and
  `-o UserKnownHostsFile=~/.config/tinyhermes/known_hosts` (plus
  `GlobalKnownHostsFile=/dev/null`), because the sandbox hides `~/.ssh` and
  makes the root-owned `/etc/ssh` files unreadable under `--unshare-user`;
- the wizard's own key is `~/.config/tinyhermes/id_ed25519` (0600), and the
  known-hosts file persists beside the config;
- a saved config that still names `~/.ssh/id_ed25519` keeps working when the
  app is unsandboxed (the bench runs), and under the sandbox fails with
  `ssh key ~/.ssh/id_ed25519 missing: /setup creates one under
  ~/.config/tinyhermes`, so `/setup` can create its own key; add the public
  half to the gateway's `authorized_keys`.

`-F /dev/null` also skips `~/.ssh/config`: a host alias there no longer
applies, so enter the real host in the wizard. Tailscale SSH is keyless and
needs no stanza.

The Settings > Apps isolation switch is no longer a required first-run step.
On `lmao-dark`, the built deb's binary under the shell's sandbox argv (temp
`HOME`/`ZERO_CONFIG`) completed the wizard's four-step test (ssh, hermes,
attach, ws) and a live turn: the panel showed the reply and status `ready`
(frame: `docs/setup/live-turn-issue23.png`).
The underlying store UX (the tile tap) still needs root to install the real
`.deb`; the owner does that, and the sandbox-argv run is the device proof.

## Retirement and retention

Deleted (the client and Python-only helpers):

- `zeroagent` — the client; deleted, not parked; no `zeroagent.py` copy remains
  in the repo, and the device copies used for the comparison were removed
  (`~/bin/zeroagent*`; only `zeroconf.py` and `zremote` remain there).
- `tools/test-session-flow.py` — ported to the Rust suite
  (`bazel test //crates/tinyhermes-core:session_flow_test`, 52 checks).
- `tools/test-sym-map.py` — its golden corpus is frozen in
  `crates/tinyhermes-panel/testdata/`; the generator and live comparison are
  retired.
- `tools/test-p1-parity.py`, `tools/p1-dump-metrics.py`,
  `tools/p1-reference.py` — the P1 goldens are frozen; replay is
  `bazel test //crates/tinyhermes:tinyhermes_test --config=remote --config=zero`.
- `tools/install-launcher.sh`, `tools/make-icon.py`,
  `packaging/zeroagent-launcher`, `packaging/zeroagent.desktop.in`,
  `packaging/zeroagent.png` — the Python launcher/icon path, replaced by the
  `.deb` desktop entry and the P5 256×256 icon.

Kept, and why:

- `zeroconf.py` — still imported by `zremote` for deployment values; it is not
  a client dependency. Updated to TinyHermes config candidates with legacy
  `~/.config/zeroagent/` fallbacks.
- `zremote` — the drive-and-capture harness the parity proof depends on;
  retargeted to `/usr/bin/tinyhermes` and the Rust process name. Changes are
  limited to the default app path, `comm`-based process matching, the
  TinyHermes messages/paths, and the config defaults; the JSON control protocol
  is unchanged. There is still no `quit` subcommand; send `{"cmd":"quit"}`.
- `tools/test-shell-link.py` — still tests the live gh0st shell-link contract.
- `tools/decode-frame.py`, `tools/build-on-op4.sh`, `tools/deploy.sh`,
  `tools/install-hooks.sh` — capture/build/deploy/hook tooling.
- `docs/` — the evidence the parity proof and earlier phases depend on,
  including `docs/launcher/`'s historical icon evidence.
- `packaging/` — the Rust `.deb`, desktop entry, icon and screenshots.

## NOT VERIFIED

- **Approval prompt on device.** No approval prompt could be produced, so
  there is no paired approval capture. The ported suite covers both prompt
  transports and the answer mapping (`approval_prompt_two_transports_and_answers`,
  `approval_free_text_is_coerced_to_deny`); the device visual is not verified.
- **`/new` and `/quit` device captures.** Their state transitions are covered
  by the ported suite (`slash: plain /new resets and creates`, `/help`, `/quit`
  parsing); no device capture was taken.
- **Python baseline re-measurement.** The 50.4 MB / 1.04 s / 41.9 ms figures
  are issue §9's baseline; P6 measured Rust, not a fresh Python RSS/frame run.
- **Fresh Bazel cache-hit proof in P6.** The build succeeded after the font
  change, but the fresh-output-base cache-hit evidence was not re-run in P6;
  it is a P0/P5 artifact.
- **`.deb` install and tile launch.** Needs root; the owner runs `dpkg -i` and
  the launcher tile test (also listed in `docs/p5/README.md`).
- **`czdev publish --deb`, store submission, demo video.** Owner steps; the
  P5 preflight replay is in `docs/p5/README.md`, not a czdev run.
- **A real tile tap/root install.** The sandbox-argv run (the built deb's
  binary under the shell's `bwrap` argv, temp `HOME`/`ZERO_CONFIG`) is the
  device proof; the real tile tap still needs a root `dpkg -i`, which is the
  owner's step.
- **Full resume timing.** The captures show the transcript by ~8 s, but the
  gateway resume span was not instrumented end-to-end.
- **Header marker OCR.** The `5750031`/`750031` difference is unresolved; it is
  likely font/OCR, not a code difference.

## Captures

Paired files are `python-*.png` and `rust-*.png` in this directory; all are
exactly 320×170, default theme, same viewport.

| Python | Rust |
|---|---|
| `python-resume.png` | `rust-boot.png` |
| `python-live2.png` | `rust-live2.png` |
| `python-input.png` | `rust-input.png` |
| `python-backspace.png` | `rust-backspace.png` |
| `python-esc.png` | `rust-esc.png` |
| `python-scroll.png` | `rust-scroll.png` |
| `python-thought-off.png` | `rust-thought-off.png` |
| `python-thought-on.png` | `rust-thought-on.png` |
| `python-picker.png` | `rust-picker.png` |
| `python-picker-cancelled.png` | `rust-picker-cancelled.png` |
| `python-help.png` | `rust-help.png` |
| `python-clarify.png` | `rust-clarify.png` |
| `python-clarify-answered.png` | `rust-clarify-answered.png` |

`python-boot.png` and `python-turn.png` are Python first-frame/turn evidence;
`rust-fresh-turn.png` is the Rust fresh turn used for the frame metrics. They
are not paired with each other because the content differs.
