# P0 — Bazel skeleton and the gh0st-app SDK spike

Phase P0 of issue #10. What was built, where it ran, and what it showed.

## What exists

- `MODULE.bazel`, `.bazelversion` (8.9.0), `.bazelrc` (`--config=remote`,
  `--config=zero`), `platforms/` and `toolchains/` (see the comments there for
  how exec keeps the host toolchain while target resolves to the musl one).
- `@gh0st` — `gh0st-app`, `gh0st-ui`, `gh0st-core`, `gh0st-dbus` fetched
  from upstream, pinned by commit and archive sha256 (see
  `third_party/gh0st/README.md` and the `http_archive` in `MODULE.bazel`),
  built by Bazel from the fetched sources, including `gh0st-ui`'s
  font/icon baking build script.
- The Cargo workspace from issue §4 (`tinyhermes-{core,panel,input,transport,
  sim,testdriver}` + the `tinyhermes` binary crate), with `Cargo.lock` as the
  source of truth for Bazel's `crate_universe`.
- `//crates/tinyhermes:hello` — the spike: one page, one line, drawn through
  `gh0st-app`, then the app leaves (`crates/tinyhermes/src/spike.rs`).
- `//packaging:tinyhermes_deb` — `tinyhermes_0.1.0-1_arm64.deb` with
  `/usr/bin/tinyhermes`, a plain desktop file (no `X-Gh0st-*` keys) and the
  tile icon at `/usr/share/APPLaunch/share/images/tinyhermes.png`.
- `tools/build-on-op4.sh`, `tools/deploy.sh`, `tools/decode-frame.py`.

## What ran, and what it showed

Built on op4 (`192.168.50.202`, aarch64, Bazel 8.9.0 via `.bazelversion`,
hermetic rules_rust toolchain — no system cargo/rustc) with:

    /usr/local/bin/bazelisk build //crates/tinyhermes:hello \
        //crates/tinyhermes:tinyhermes_bin //packaging:tinyhermes_deb \
        //packaging:assets --config=remote --config=zero --config=release

`--config=release` carries `-Cpanic=abort` (see `.bazelrc`): the panic
strategy is scoped to shipped-binary builds because a `rust_test` target
cannot compile with panic=abort on stable rustc. P0's measurements were
taken with the whole release profile, panic=abort included, on every
crate.

The binary is `ELF 64-bit LSB executable, ARM aarch64, statically linked,
stripped` (1,369,408 bytes for `hello` at the P0 head; the same command
run at this head gives 1,369,696, because panic-location line numbers move
with the sources — treat the size as the P0 record, not a current figure).

On the Zero (`192.168.50.132`, panel stopped first with
`systemctl --user stop APPLaunch.service`, restored after):

- `~/tinyhermes-hello` — exit 0 on three consecutive runs; the panel then
  showed the gh0st top bar (`Hello`) plus the page's one line:
  `docs/p0/hello-device.png`.
- the `.deb` extracted with `dpkg-deb -x` into a user directory and its
  `/usr/bin/tinyhermes` run — exit 0; the panel showed the top bar
  (`TinyHermes`) plus `hermes · ready`: `docs/p0/tinyhermes-deb-device.png`.

Both frames were captured with `dd if=/dev/fb0 bs=108800 count=1` and decoded
by `tools/decode-frame.py`; `docs/p0/baseline-zeroagent-view.png` is the same
capture method against the Python client for comparison.

## Cache

A second build from a fresh `--output_base` with the disk cache disabled
reached the deb entirely from the op4 remote cache
(`grpc://192.168.50.202:9092`):

    INFO: 436 processes: 202 remote cache hit, 234 internal.
    INFO: Build completed successfully, 436 total actions

(the `internal` actions are symlink/runfiles-tree actions, which Bazel does
not cache.)

## What P0 does not claim

`dpkg -i` on the Zero and the launcher tile launch need root, which the
worker does not have; the requester performs both after review. See the PR
body for the full NOT VERIFIED list.
