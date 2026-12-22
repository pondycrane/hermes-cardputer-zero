# Issue #40 — /resume picker evidence

Device captures for “tinyhermes: /resume lists cron canary runs as resumable
sessions”.

## Device and revisions

- Device: `lmao-dark` (`192.168.50.132`), M5Stack Cardputer Zero, 320×170
  RGB565 panel, default theme.
- Baseline: `e20eb53` (`feat(tinyhermes): search and recency in the /resume
  picker (#38) (#39)`), deb sha256
  `9cd27195c1da1421d460a2bd8a39d1f0cbb5c80726f108cf7a8a8805b5c61d3c`,
  binary sha256
  `263b81f46bd433e6a0a348a6ccec43182e4aa47c1b4432a1aab54cc4e128dc65`.
- Changed: `21724b6` (`fix(tinyhermes): hide automated sessions from the
  /resume picker (#40)`), deb sha256
  `7b083cfd9c0419aab6384f30907e6a9c34626d5d350367a6ed3fd2caff47c664`,
  binary sha256
  `dc3aed480e76291ef927e00dfbcf847f4300b9894e8906173a27c85ed97986fc`.

Both debs were built on op4 from `git archive <revision>` with
`bazelisk build //packaging:tinyhermes_deb --config=remote --config=zero
--config=release`, extracted on the Zero, and run from the extracted
`usr/bin/tinyhermes`. `APPLaunch.service` (the user unit) was stopped for the
panel and started again afterwards; `last_session` (sha256
`345330b05cb6d4cb7dc59faef748bc4f13692343e9b4aa83e92bdcafc531da4a`,
`local-463dd40019e0d1cf0559d946d1bcded0ced21ff9583acb17c01770c07834cf4f`) was
unchanged, and no control socket, pidfile or temporary file was left behind.
`dpkg -i`/`sudo` was not used or verified.

## Captures

All captures are 1× frames from `/dev/fb0` (`dd if=/dev/fb0 bs=108800 count=1`),
decoded with `tools/decode-frame.py`, on the same resumed session and with
`/resume` open — the same store, viewport and theme in both revisions.

- `before-resume-picker.png`: the picker on the resumed session at the
  baseline. `↑/↓ page 1/3 · 25 sessions · capped at 200`; the cron rows that
  carry a message survive the message-count floor, so page 1 lists
  `class-canary-watch · Dec 21 19:10 · 17h · 2 msgs` at #4 and
  `class-canary-watch · Dec 21 12:59 · 23h · 2 msgs` at #9 among the human
  sessions.
- `after-resume-picker.png`: the same picker at the changed revision.
  `↑/↓ page 1/3 · 19 sessions · capped at 200`; the six cron rows are gone
  (25 − 6), the human rows are unchanged and keep their order and recency.
- `before-filter-canary.png`: `canary` typed into the picker at the baseline.
  `filter: canary` narrows to `7 matches · capped at 200`: the local
  `Hide canary test threads from /resume…` conversation plus six
  `class-canary-watch` cron runs.
- `after-filter-canary.png`: `canary` at the changed revision. `1 match ·
  capped at 200`: only the local conversation remains; the cron runs are not
  offered.

The row set was cross-checked with `hermes sessions list` on the gateway host:
its rows are the changed picker's rows plus the currently resumed session,
which the picker excludes by design. The picker lists the device gateway's own
test sessions (`class-canary-watch`, `Fleet Notify`, `WS-OK`, `WEB-OK`, …); no
Feishu content or credentials are present.
