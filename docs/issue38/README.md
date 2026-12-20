# Issue #38 — /resume picker evidence

Device captures for “tinyhermes: /resume has no session search, and the
picker shows no recency”.

## Device and revisions

- Device: `lmao-dark` (`192.168.50.132`), M5Stack Cardputer Zero, 320×170
  RGB565 panel, default theme.
- Baseline: `dce04f3` (`fix(tinyhermes): keep partial frames across a reader
  tick (#34) (#37)`), deb sha256
  `e573bf8ddf26416aec13267ee5bf8d66a81de47cbe49a1483b85e3f5c6e4ca46`,
  binary sha256
  `c6d46661d8eb435af8f7ba31773695336254196c5b59ee07f39e94ad5a9fb3f0`.
- Changed: `59e28b8` (`feat(tinyhermes): search and recency in the /resume
  picker (#38)`), deb sha256
  `dc28395e6cb6f15e603f90122560272f6a474780aab4e0456e54707165d3c8f3`,
  binary sha256
  `beb7f97b6e333b3620d9de868565cc3aa747a3cfb88f6844fc13f7224cd66e41`.

Both debs were built on op4 from `git archive <revision>` with
`bazelisk build //packaging:tinyhermes_deb --config=remote --config=zero
--config=release`, extracted on the Zero, and run from the extracted
`usr/bin/tinyhermes`. `APPLaunch.service` (the user unit) was stopped for the
panel and started again afterwards; `last_session` (sha256
`6560d85d204ba598e6524167ea3352a699a2f4280e89626497dd98220e6a5b8d`) was
unchanged, and no control socket or pidfile was left behind. `dpkg -i`/`sudo`
was not used or verified.

## Captures

All captures are 1× frames from `/dev/fb0` (`dd if=/dev/fb0 bs=108800 count=1`),
decoded with `tools/decode-frame.py`, on the resumed session and with `/resume`
open — the same store, viewport and theme in both revisions.

- `before-resume-picker.png` / `after-resume-picker.png`: the picker on the
  same resumed session. Baseline: gateway order, no recency, zero-message
  `class-canary-watch` cron sessions in the list, `↑/↓ page 1/12 · 100
  sessions`, and the input hint `pick 1-9, Enter · tab: details`. The change:
  `last_active_at` order with a per-row recency (`17m`, `9h`, …), the
  zero-message sessions hidden (`15 sessions`), the raised page
  (`capped at 200`), and the input hint `type to filter · Enter resume · Esc
  cancel`.
- `after-filter-canary.png`: `canary` typed into the picker. The filter line
  reads `filter: canary`, the list narrows to the matching sessions, and the
  hint reads `5 matches · capped at 200`.
- `after-filter-nomatch.png`: `zzz` typed into the picker. The list says
  `no matches for "zzz" · backspace widens · Esc cancels` and keeps the
  filter line, rather than claiming the store is empty.

The picker lists the device gateway's stored sessions; the titles shown are
the repo's own test sessions (`class-canary-watch`, `Fleet Notify`, `Off-LAN
connectivity check`, `Sign into Hermes mobile app`, `Enable Tailscale for
remote Hermes access`, `Flash and monitor Cardputer with Spro…`, and the
resumed test session). No Feishu content or credentials are present.
