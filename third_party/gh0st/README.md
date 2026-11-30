# The gh0st (CardPuterZeroOS) app SDK — fetched by Bazel, not committed

Bazel fetches the `gh0st` app SDK from upstream, pinned by commit and
verified by the archive sha256, and builds it from those fetched sources.
Nothing upstream is committed here.

- Upstream: <https://github.com/therezor/CardPuterZeroOS>, MIT.
- Pinned commit: `8b946e4090f4c598c9a0c4a3dc2b003950366534`
  (2026-11-29 20:14:27 +0000, "v0.5.2 beta: version, changelog, README").
- Archive sha256 (codeload tarball of that commit):
  `e45163d24e79cc535950256fc20be225dcfb64a7781b3b4de2444ad2fb23dbfe`
  (2,786,913 bytes).
- The pin lives in `MODULE.bazel` (`http_archive` via `use_repo_rule`).
  Bazel stores fetched archives in its repository cache
  (`--repository_cache=~/.cache/bazel-repo` in `.bazelrc`), so a fresh
  `--output_base` reuses the stored copy instead of re-downloading.

## What this directory carries

- `BUILD.bazel` — a package marker: the http_archive references the two
  files below by label, and Bazel loads labels only from declared
  packages, which need a BUILD file to exist. It exports nothing else.
- `BUILD.gh0st.bazel` — the archive's root build file (`build_file`):
  filegroups for what `gh0st-ui`'s build.rs bakes in (`fonts`, `icons`)
  and what `gh0st-app`'s doc include needs (`sdk_md`).
- `crates-build-files.patch` — the four per-crate `BUILD.bazel` files,
  applied onto the archive by the http_archive's `patches`. Labels inside
  resolve within `@gh0st`; registry crates come from `@crates`
  (crate_universe, driven by the workspace `Cargo.lock`).

## Cargo side

The `gh0st-*` crates are not workspace members. Cargo reaches the same
pinned sources as git dependencies at the same commit (the
`[workspace.dependencies]` in the root `Cargo.toml`), so cargo and Bazel
build the same upstream code from the same pin. Their package metadata is
inherited from upstream's own workspace root inside the checkout. The
archive's `tests/` and `examples/` are not built by any Bazel target, and
some of them read fixtures from the upstream tree
(`os/store/testdata/…`, `os/repo/gh0st.sources`) that cargo builds from
the git checkout do find — the archive carries the whole upstream tree.

## Updating

Update the commit SHA (and recompute the tarball sha256) in `MODULE.bazel`
and the same `rev` in the root `Cargo.toml`, then re-run the op4 build. The
patch's per-crate `BUILD.bazel` files do not change unless the crate layout
does.

## Mirror (P5, before the first store submission)

The fetch depends on GitHub being up. A mirror of the 2.7 MB tarball on op4
(or a release asset) with its `urls` entry added first is a P5 follow-up
(issue #10 §4); the sha256 pin already makes today's fetch immutable.
