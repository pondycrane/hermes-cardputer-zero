#!/usr/bin/env python3
"""P1 layout-parity: the Python originals vs the Rust port, live.

Feeds the same corpus strings through zeroagent's wrap/fit/short/as_text/
pack_rgb565 (this interpreter, with PIL's real metrics) and through the Rust
parity binary, and asserts identical output. It must run from a clean
checkout: zeroagent and zeroconf.py come from the repo root, the corpus and
goldens from crates/tinyhermes-panel/testdata.

The Rust binary is built on op4 (never on the Zero, never on this host):

    tools/build-on-op4.sh //crates/tinyhermes:panel_parity
    python3 tools/test-p1-parity.py panel_parity

Pass the binary path as the first argument. Everything else — corpus,
budgets, case lists — is shared with crates/tinyhermes/src/parity.rs; keep
them in sync (the golden test catches drift in the results, the case lists
are checked against the dump script by hand).
"""
import importlib.util
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)


def _load_dump():
    """The dump script (hyphenated file name) as a module."""
    spec = importlib.util.spec_from_file_location(
        "p1_dump_metrics", os.path.join(HERE, "p1-dump-metrics.py")
    )
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


dump = _load_dump()


def main():
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    bin_path = sys.argv[1]

    z = dump.load_zeroagent()
    # Both sides emit the escaped TSV (the unit separator in wrap results
    # is escaped like any other control character).
    want = ["\t".join(r[:-1] + (dump.escape(r[-1]),)) for r in dump.rows(z)]

    got = subprocess.run(
        [bin_path], capture_output=True, text=True, check=True
    ).stdout.split("\n")
    if got and got[-1] == "":
        got.pop()

    if len(want) != len(got):
        print(f"FAIL: row count differs: python {len(want)}, rust {len(got)}")
        return 1
    bad = 0
    for i, (w, g) in enumerate(zip(want, got)):
        if w != g:
            bad += 1
            if bad <= 10:
                print(f"row {i}:\n  python {w!r}\n  rust   {g!r}")
    if bad:
        print(f"FAIL: {bad} of {len(want)} rows differ")
        return 1
    print(f"ok: {len(want)} rows identical (wrap/fit/short/as_text/pack)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
