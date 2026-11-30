# P3 — transport

Phase P3 of issue #10: the port of `crates/tinyhermes-transport` — the SSH
ControlMaster tunnel, the `hermes gateway attach` ticket mint, the
hand-rolled WebSocket client, JSON-RPC correlation, the 10 s watchdog and
reconnect on drop — with host-side tests and on-device evidence.

## What exists

- **`config`** — the `[gateway]` section loaded with zeroconf.py's
  precedence (`ZERO_CONFIG`/explicit path > the deployment config files >
  the built-in defaults), then the `ZERO_GATEWAY_*` env overrides. A small
  TOML-subset reader; a missing or malformed file falls back to the
  defaults, exactly like `zeroconf.py`. The ticket is never a config value.
- **`tunnel`** — zeroagent's `Tunnel`: stale-master cleanup (`ssh -O exit`,
  the `/proc` stale-pid scan matching the private ControlPath **and** the
  exact `-L` spec, then SIGTERM → SIGKILL), one ControlMaster carrying both
  the forward and every ticket mint, `up`/`alive`/`ensure`/`down`,
  `last_error` from the ssh stderr file, and the single-use ticket mint
  (`hermes gateway attach --start --timeout 60` over the control path).
  The ticket rides inside the subprotocol list, lives in memory only, and
  the URL is rewritten to the forwarded loopback port — zeroagent's
  `ticket()` byte for byte, including the "ticket must be in the
  subprotocols" refusal.
- **`ws`** — the hand-rolled WebSocket: no TLS, client-side masking, the
  `Sec-WebSocket-Accept` verification (own SHA-1 + base64, ~100 lines),
  subprotocol offer and the server's choice surfaced to the caller,
  reader-side fragmentation, and zeroagent's 4 MiB `MAX_FRAME` cap. A peer
  ping, pong or close is SURFACED to the caller, never answered inside
  `read()` — every frame the client sends goes out through the one shared
  writer, so a reader writing its own pong from a stream clone can never
  interleave inside another writer's half-sent frame. The partial
  reassembly state lives on the struct, so a control frame interleaved
  between fragments (RFC 6455 §5.4) ends one `read()` and the next one
  resumes the message instead of aborting it. ~450 lines, no dependency
  tree.
- **`rpc`** — zeroagent's `Gateway` + its reconnect loop. Frames classify
  into server→client **requests** (method + id: `approval`, `clarify`, … —
  answered with a result, or `-32601` for a method the client cannot
  render: an empty `{}` result would read as success and let the agent act
  on an answer nobody gave), gateway **events** (method, no id), and
  **responses** correlated by id so an error is attributed to the method
  that caused it. The watchdog arms session requests (10 s, zeroagent's
  `RESUME_TIMEOUT`); a fire pops the request, so a late reply is attributed
  to nothing. The keepalive ping (20 s, zeroagent's `ping_interval`) and
  its timeout (20 s, the Python client's `ping_timeout` default) live in
  the reader too: a gateway that keeps the TCP connection open but never
  answers is closed and the reconnect loop takes over, instead of the
  client sitting "ready" forever. `connect()` closes any pre-existing
  connection before it dials (generation bump; the old reader exits
  silently, so a hung-but-open socket cannot keep feeding events into the
  new session). The reconnect loop re-mints (a ticket is single-use) with
  the 2→30 s doubling backoff and is started at most once however many
  close frames arrive — the running flag is set synchronously in `spawn`,
  so two close events arriving together cannot spawn two loops; its `Drop`
  signals `stop` and waits boundedly (the backoff sleep checks `stop` in
  100 ms slices). `apply_session_result` carries zeroagent's stored-key
  rules (the runtime id never becomes the store key; a duplicate create
  reply never re-arms a live session).
- **`signal`** — SIGTERM/SIGKILL helpers for the stale-ssh cleanup (the
  app's own signal handling stays in tinyhermes-input).
- `//crates/tinyhermes:transport_demo` — the exit-criterion driver: tunnel
  up → mint → dial → session flow (create / resume via the resume-check) →
  `prompt.submit` → the turn streamed as timestamped lines → clean exit
  (`--settle N`), or `--watch --reprompt SECS` for the reconnect evidence.
  The consuming app loop is P4; no panel, no keypad here.

## Deviations from zeroagent, and why

1. **The forward's remote port is discovered, not only pinned.**
   zeroagent forwards `local_port → remote_port` (48630 → 48629) and
   rewrites the minted URL's netloc to the loopback port. That worked while
   the long-running gateway instance listened on 48629. Killing that
   instance made the systemd unit (`Restart=always`) bring the gateway back
   on an **ephemeral port** (35783) — `gateway attach` is the only
   discovery mechanism, and a pinned forward would break zeroagent the same
   way. `Tunnel::reforward` re-aims the forward at the port the minted
   ticket carries and mints again over the same ControlMaster; the
   configured port stays the initial guess.
2. **`up`/`alive` also trust a live ControlPath master.** zeroagent trusts
   the listener only while its own ssh child runs. This deployment's ssh
   (OpenSSH 10.x on both hosts) has a second lifecycle: spawned without its
   own process group and with `ControlPersist`, ssh forks the master to the
   background and the parent exits 0 — the forward and the control path
   keep working without the child, and the child-only check reads a
   perfectly good tunnel as dead (reproduced on both hosts; Python's
   `Popen` shows the same behaviour). `up`/`alive` accept the child-alive
   path **or** `ssh -O check` against our private control socket, which an
   unrelated process cannot answer.

## Host-side tests (no device)

`bazel test //crates/tinyhermes-transport:tinyhermes_transport_test …
--config=remote --config=zero` on op4 — **25 tests, all passing** (24
host-side; the ignored `real_ssh` one passed on the device, see below):

- the WS codec against a scripted stand-in server: the SHA-1 vectors and
  the RFC 6455 `Sec-WebSocket-Accept` example, base64 vectors, a full
  handshake with subprotocol selection, client masking verified server-side,
  text round-trip, a server ping SURFACED to the caller and answered with a
  matching pong through the writer, a peer close surfaced without a
  side-effect echo, a fragmented message reassembled, a non-101 rejection,
  a wrong accept hash refused, and an oversized frame refused at the 4 MiB
  cap.
- RPC correlation against the stand-in: the create response correlates by
  id and arms the session (`apply_session_result`), a gateway event
  classifies as an event, an unsupported server request is consumed and
  answered `-32601` (never `{}`) — with the stand-in reading the error
  frame and asserting its shape server-side — a late reply after the
  watchdog fires is dropped, and `submit` refuses when the session is not
  ready.
- the tunnel's stale-pid matcher over a fake `/proc` (control-path match,
  exact-forward-spec match, unrelated ssh and non-ssh processes skipped,
  own pid excluded), the config parser against the tracked
  `config.example.toml` shape plus the malformed/missing fallbacks, the
  zeroconf-parity defaults, the forward spec and stderr path derivation,
  and the scrub rules (secret replacement, ticket-shaped text — `ticket=`,
  `ticket:`, and with a space after either — and long query strings).

## On the device (`192.168.50.132`, built on op4, deployed as a static musl
binary — 649 720 B for the demo at this head, re-run after the round-2 fixes)

The demo is an artifact, so it is built with **both** configs:
`bazel build //crates/tinyhermes:transport_demo --config=zero --config=release
--config=remote`. `--config=release` is the only place `-Cpanic=abort` lives
(it cannot sit in `build:zero`, which reaches `--test` compilation and would
make the tests unbuildable), so a demo built without it is 690 112 B and not
the profile the shipped binary uses. The `.deb` at this head is unchanged
(`94ba8de5…`, the P1 artifact): P3 adds the transport crate but not a new
code path in `tinyhermes` itself.

- **A turn streams end-to-end** (`docs/p3/fresh-create-turn.log`): tunnel
  up, ticket minted over the same ControlMaster, WebSocket connected with
  the gateway's subprotocol, `session.create`, `prompt.submit`, the turn
  streamed (`message.start`, `session.usage` model=DeepSeek-V4.1-Flash-1017,
  `agent.step`), `message.complete: reply = "tinyhermes transport ok"`,
  then a clean exit with no ssh left behind.
- **A killed gateway recovers without restarting the client**
  (`docs/p3/turn-and-gateway-kill-recovery.log`): the client resumed a
  stored session and completed turns; `hermes-gateway.service` was then
  `SIGKILL`ed on the gateway host while the client stayed running; the
  client logged
  `ws closed (#1) — reconnecting without a restart`, one backoff step
  (`attach failed: TimeoutExpired` while the gateway rebooted), then
  reconnected (`attach --start` boots the gateway again; the mint's ticket
  revealed the new port and the forward was re-aimed), resumed the **same**
  session through the resume-check, and the reprompted `prompt.submit`s
  streamed to `message.complete` on the recovered connection. The client
  process was never restarted and exited only on `SIGTERM`
  (`signal — exiting` / `transport-demo: gone`, no ssh left behind —
  `pgrep` for the tunnel's ssh after the exit found none).
- **The tunnel against a real SSH session** (`docs/p3/tunnel-real-ssh.log`):
  the crate's own `real_ssh` test, run on the device against the gateway
  host's sshd (`test tunnel::tests::real_ssh_tunnel_forwards_and_reuses …
  ok`, invocation in the log header; on 48631 so it cannot touch a live
  zeroagent forward) — ControlMaster up, the forwarded port carrying the
  remote service (an SSH banner read through the forward), a control-path
  command answered over the same multiplexed connection (the mint's route),
  a second `up()` after the tunnel's own child is killed behind its back,
  and `down()` leaving the forward port closed.

## NOT VERIFIED

- **The pinned-port path against the deployment's own config**: the
  evidence runs used the deployed `~/.config/zeroagent/config.toml` values;
  the gateway now serves an ephemeral port, so the configured
  `remote_port = 48629` is only the discovery seed. If the gateway is
  pinned back to a fixed port (the requester's call — the service file is
  theirs), the configured path is exercised as-is.
- **A physical-panel run of the transport** is not a thing — the transport
  has no UI; the panel is P4's.
