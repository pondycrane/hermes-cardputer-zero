# Vendored gh0st (CardPuterZeroOS) — third_party/gh0st

The `gh0st` app SDK (`gh0st-app`) and the crates it needs are vendored here
and built from these sources by Bazel targets (see the `BUILD.bazel` files).

- Upstream: <https://github.com/therezor/CardPuterZeroOS>, MIT.
- Pinned commit: `8b946e4090f4c598c9a0c4a3dc2b003950366534`
  (2026-11-29 20:14:27 +0000, "v0.5.2 beta: version, changelog, README").
  The SHA is also recorded in `MODULE.bazel`.
- Vendored: `crates/gh0st-app`, `crates/gh0st-ui`, `crates/gh0st-core`,
  `crates/gh0st-dbus` (gh0st-app's transitive dependencies), plus
  `assets/fonts` and `assets/icons` (what `gh0st-ui`'s build.rs bakes) and
  `docs/sdk.md` (what `gh0st-app/src/lib.rs` includes).

## Deltas from upstream

- `crates/gh0st-app/Cargo.toml`: the upstream `[dev-dependencies]`
  (`gh0st-keyringd`) is dropped. This tree is consumed through Bazel
  targets, which build no dev-dependency, and vendoring `gh0st-keyringd`
  would pull its crypto dependency tree along for nothing. Everything else
  is upstream, unmodified.
- There is no `third_party/gh0st/Cargo.toml` workspace root: these crates are
  members of the repository's root Cargo workspace, whose
  `[workspace.package]`/`[workspace.dependencies]` carry the values upstream's
  workspace root provided.

## What the Bazel targets build

Only the library targets: the `src/` trees of the four crates. The vendored
`tests/` and `examples/` are kept for reference but are not built by any
Bazel target, and some of them read fixtures from the upstream tree that are
not vendored here (`os/store/testdata/…`, `os/repo/gh0st.sources`), so they
cannot be built from this tree alone.

## Updating

Re-vendor the same paths from a new upstream commit, update the SHA here and
in `MODULE.bazel`, and re-run the op4 build. The crates' `BUILD.bazel` files
do not change unless the crate layout does.
