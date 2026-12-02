# DoD 7/8 device evidence (issue #21)

## DoD 7 — resumed tool-heavy session

Session `local-143c4a0e05762aa85551f53f2e288cd493bb198d9955afd393e5830a35a5c7bf`
("Run uname, ls crates, and grep checks"; 8 messages, 3 tool calls). Created on
the device with `/new`, then this prompt was submitted:

> issue-22 DoD7: make three separate terminal tool calls, one command each, in
> this order: `uname -m`, then `ls crates`, then `grep -m1 idle docs/p6/README.md`.
> Then answer in two sentences with what you found.

- `dod7-turn-live.png` — the turn as it ran: `working`, one `● 5 tools…` run row.
- `dod7-picker.png` — `/resume` list with the session at row 3
  ("Run uname, ls crates, and grep checks · 8 msgs").
- `dod7-resume-baseline.png` — baseline `/usr/bin/tinyhermes` resumed view: one
  `● terminal` row per call (a wall), then the answer.
- `dod7-resume.png` — branch resumed view: prompt tail, one `● 3 tools · ✓`
  summary, answer. No `● terminal` wall.

The baseline has no quiet projection; its resumed view is the comparison.

## DoD 8 — idle frame time

Method: both binaries resumed the same stored session above, gateway connected,
idle (no live turn), dark theme, 320x170 panel, 10-line body. `TINYHERMES_METRICS`
named a file; the last 128 frames of each run were used (>= 128). Frame times are
`render_us` and `flush_us`; p50/p95 by linear interpolation between closest ranks
over those frames.

- baseline `/usr/bin/tinyhermes` sha256 `c54ef913105b195b8a972da232fe173f663ccc1070dfc4296e4f6c09a3e66d7e`
  — 303 frames, 146.47 s (`metrics-baseline-idle.txt`).
- branch `/home/pondycrane/bin/tinyhermes-issue22` sha256 `a220fd0f83740f5a4f2cf1fefb9226046f9f9f5636a3ee46855ec5f40639ed0c`
  — 299 frames, 146.47 s (`metrics-branch-idle.txt`); 177 frames, 85.94 s
  (`metrics-branch-idle2.txt`).

| run | `render_us` p50 | `render_us` p95 | `flush_us` p50 | `flush_us` p95 |
|---|---|---|---|---|
| baseline | 2591.0 | 2642.6 | 5265.5 | 5321.0 |
| branch 1 | 2934.0 | 2964.0 | 5122.0 | 5442.9 |
| branch 2 | 2930.0 | 2968.6 | 4706.5 | 5441.2 |

DoD 8: **not met**. The branch `render_us` p50 is 13.2% higher in run 1 and
13.1% higher in run 2; the `render_us` p95 is 12.2%/12.3% higher. The
`flush_us` p50 is 2.7% lower in run 1 and 10.6% lower in run 2; its p95 is
2.3% higher in both runs. The quiet view draws the conversation (the prompt)
that the baseline's tool wall pushed off-screen, so the quiet projection does
not draw less on this session. The projection was kept as-is per the
verification-round note; no code change was made for this measurement.

No streaming numbers: no live turn was run while measuring (the request allowed
streaming numbers only if a live turn was reachable while measuring; these are
idle numbers).
