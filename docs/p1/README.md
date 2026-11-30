# P1 — panel and text

Phase P1 of issue #10: the port of `zeroagent`'s rendering layer into
`crates/tinyhermes-panel`, with the layout parity proven and the panel
output captured on the device.

## What exists

- **`canvas`** — packed-RGB565 canvas (the panel's own format, so a flush
  is a row copy), fill/line primitives, coverage-blended `draw_text` with
  PIL's `la` text anchor, and a per-face glyph-coverage cache (raster once
  per glyph per size, reuse every frame; capped at 4096 entries).
- **`metrics`** — the shaped measurement that reproduces PIL's
  `getlength()`: FreeType's `hmtx` advances, the legacy `kern` pair values,
  DejaVu's GSUB `liga` ligatures, scaled by `px / units_per_em` (not
  ab_glyph's `ScaleFont`, which is what made the P0 spike measure 77.8 px
  against PIL's 90.66), each quantity quantised onto the 1/64-px grid the
  way harfbuzz's FT backend does. Default-ignorable characters (ZWSP & co)
  drop out of the stream, as raqm drops them.
- **`gsub`** — hand-rolled GSUB reader for the `liga` ligature
  substitutions (lookup type 4 + type 9 extensions, coverage formats 1-2).
- **`layout`** — `wrap` / `fit` / `short` ported line-for-line from
  `zeroagent` (down to the half-to-even `round()` in `short` and the
  never-overrun `fit`), plus `as_text`/`JsonValue` in `tinyhermes-core`.
- **`font`** — the five `zeroagent` faces (DejaVu Sans 12/10/9, Mono 11,
  Bold 12) loaded from the device's standard paths, tolerant of absence
  (embedded DejaVu fallback, licence beside the file), Noto Sans CJK opened
  explicitly as face 0 of its `.ttc` collection, and a JetBrains Mono
  probe that returns `None` when the font is absent — it is absent on this
  device, so the Mono face falls back as designed.
- **`screen`** — `Screen`: 320×170 RGB565, stride 640, 108 800 bytes.
  First frame = one full-frame `pwrite` (exactly zeroagent's `show`);
  after that, only the rows that changed are written, contiguous runs
  coalesced into one `pwrite` each — the gh0st dirty-row rule. Device path
  resolution: `LV_LINUX_FBDEV_DEVICE` → `APPLAUNCH_LINUX_FBDEV_DEVICE` →
  `/dev/fb0`.
- **`theme`** — the palette and geometry constants, verbatim.
- Targets: `//crates/tinyhermes:panel_parity` (the live parity binary),
  `//crates/tinyhermes:panel_demo` (the device demo), tests under
  `//crates/tinyhermes-panel:tinyhermes_panel_test`,
  `//crates/tinyhermes:tinyhermes_test`,
  `//crates/tinyhermes-core:tinyhermes_core_test`.

## Layout parity — the exit criterion

Mixed Latin/CJK transcript text lays out identically to the Python client:

- **Golden replay** (`//crates/tinyhermes:tinyhermes_test`): 2896 rows —
  every corpus string through width/wrap/fit for the five faces at the
  client's budgets, plus `short`, `as_text`, `pack_rgb565` vectors —
  generated from `zeroagent` + PIL by `tools/p1-dump-metrics.py`, asserted
  equal to the Rust output line by line.
- **Live both-sides run** (`tools/test-p1-parity.py`, retired in P6): fresh
  PIL output vs the Rust `panel_parity` binary — `ok: 2896 rows identical
  (wrap/fit/short/as_text/pack)`. The frozen goldens are the reference now.
- The corpus is `crates/tinyhermes-panel/testdata/corpus.txt` (kerning
  pairs, CJK, unbreakable tokens, blank lines, embedded newlines); format
  and provenance in `testdata/README.md`.

## On the device

`//crates/tinyhermes:panel_demo` (static musl, built on op4) draws a
transcript-sized block of mixed Latin/CJK text through the new layer —
status bar, user line, tool row, thinking row, answer prose with a
hard-broken URL, CJK mixed line, failed tool — and prints the per-phase
frame times. Run on `192.168.50.132` with `APPLaunch.service` stopped,
panel captured with `dd`, service restored after.

- `docs/p1/panel-demo-device.png` — the capture.
- `docs/p1/panel-demo-python-reference.png` — the same scenario through
  zeroagent's own stack (`tools/p1-reference.py`, retired in P6): same wrap
  points, same truncation, same palette. CJK renders as the `.notdef` box in
  both — that is what DejaVu (the only face zeroagent measured and drew with)
  does with CJK, and parity with it is this phase's contract; the Noto
  face is loaded and ready for the frame phase to make the CJK decision
  deliberately.

## Frame time, measured on the Zero

In-process timers (`Instant` around each phase), 5 runs, panel stopped:

| span | value |
|---|---|
| first frame (cold glyph rasters + full-frame `pwrite`) | render 4.0–4.3 ms + flush 2.8–7.1 ms (the flush varies with page-cache state; 170 rows, 108 800 bytes, one `pwrite`) |
| changed frame (render full screen, flush **10 of 170 rows**, 6 400 of 108 800 bytes, one `pwrite`) | render **1.2 ms** + flush 2.8–3.4 ms ≈ **4.0–4.6 ms** |
| unchanged frame (warm cache, nothing to write) | 3.9 ms per frame over 20 frames |
| exec → exit of the demo binary | 287–293 ms steady (5 runs, `date +%s%N` around the process) |

Re-running the same binary at the same head reproduces the frame byte-for-byte,
so `panel-demo-device.png` is deterministic and not a lucky capture.

The in-process render+flush for a changed frame is under the 5 ms target
(Python baseline: 41.9 ms per frame). The flush is the gh0st dirty-row
rule doing its job: 6% of the frame bytes for a one-row status change.

## Known edges, all deliberate

- Bold and the other faces all apply GSUB `liga` (the parity corpus pins
  this — an earlier draft without it drifted on fi/fl/ff words).
- `wrap` with `max_px <= 0` terminates instead of spinning forever (the
  Python original would hang; no caller passes one).
- Exotic direction marks (U+2028/U+2029) are not zeroed — PIL zeroes them
  in Sans but not Mono, so there is no face-independent rule; the corpus
  does not exercise them.
- The glyph cache clears itself at 4096 entries.
