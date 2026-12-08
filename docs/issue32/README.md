# Issue #32 — input strip evidence

Device captures for “tinyhermes: the input strip is one row and truncates a
long prompt from the front”.

## Device and revisions

- Device: `lmao-dark` (`192.168.50.132`), M5Stack Cardputer Zero, 320×170
  RGB565 panel, default theme.
- Baseline: `eea3c2a` (`fix(tinyhermes): LAN-only setup and carried-over
  config (#29) (#30)`), deb sha256
  `34165d231daad401524ac2a358b270d5b6064e66f56b6e4c540db641eb51e87b`,
  binary sha256
  `57b1c37dac175db6ec02ed9f057a00b19ac299d7420d25e29bb6922902c37a4c`.
- Changed: `6ee7b97` (`fix(tinyhermes): wrap the input strip and grow it to
  three rows (#32)`), deb sha256
  `02d56c57f8aa2b31286cd3cb4de52efb8e59d19c4a7789d21ce4d70bfc161577`,
  binary sha256
  `79020bb7b63ffbe79e3a8700f71e337cbe9bf0a36306acff526d07d851c6397f`.

Both debs were built on op4 from `git archive <revision>` with
`bazelisk build //packaging:tinyhermes_deb --config=remote --config=zero
--config=release`, extracted on the Zero, and run from the extracted
`usr/bin/tinyhermes`. `APPLaunch.service` was stopped for the panel and
started again afterwards. The session pointer (`last_session`, sha256
`4eef7e3e…`) was unchanged, and no control socket or pidfile was left behind.
`dpkg -i`/`sudo` was not used or verified.

## Captures

- `before-2row.png` / `after-2row.png`: the same prompt
  `The input strip should wrap this prompt instead of dropping its head. It
  needs two rows.` typed into the resumed session. Baseline keeps one row and
  the caret at the truncated tail's right edge; the fix wraps to two rows and
  puts the caret after the last wrapped row. Both captures have the caret
  visible.
- `before-200.png` / `after-200.png`: a 235-character prompt. Baseline keeps
  one truncated row; the fix shows the last three wrapped rows, a leading `…`
  in the prompt slot, and the caret after the final row. Both captures have
  the caret visible.
- `before-menu.png` / `after-menu.png`: `/` open on the same session. The
  slash menu is directly above the strip in both; the 30-pixel difference is
  the caret blink phase (baseline off, fix on), not the menu geometry.

The captures are 1× frames from `/dev/fb0` via `zremote cap`; the `-3x` PNGs
were not committed. The transcript shown is the P6 parity session already
published under `docs/p6/`; no Feishu content or credentials are present.
