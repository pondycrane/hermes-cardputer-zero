#!/usr/bin/env python3
"""P1 layout-parity dump: zeroagent's wrap/fit/short/as_text/pack vs the corpus.

Generates the golden results the Rust side must reproduce:

    python3 tools/p1-dump-metrics.py --out crates/tinyhermes-panel/testdata/results.tsv

or prints the same TSV for a live comparison against the Rust parity binary:

    tools/test-p1-parity.py <panel-parity-bin>

Both halves of the comparison must see the same faces: this script uses
zeroagent's own F_PROSE/F_MONO/F_BOLD/F_SMALL/F_TINY (PIL + the system
DejaVu), the Rust side uses tinyhermes-panel's FontStore. The corpus lives
in crates/tinyhermes-panel/testdata/corpus.txt.

zeroagent is imported with runpy under a non-__main__ name (as
test-sym-map.py does) so the UI never starts, and zeroconf.py must sit
beside it — do not stub it.
"""
import argparse
import os
import runpy
import sys

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
CORPUS = os.path.join(
    ROOT, "crates", "tinyhermes-panel", "testdata", "corpus.txt")

WRAP_BUDGETS = [312, 298, 90, 40]
FIT_BUDGETS = [312, 84, 30, 8, 6, 0]

SHORTS = [0, 5, 999, 1000, 1001, 1499, 1500, 1501, 2499, 2500, 9999,
          12345, 999_499, 999_500, 1_049_999, 1_050_000, 12_345_678, -5]

AS_TEXT_CASES = [
    None,
    "",
    "plain text",
    "  padded  ",
    5,
    -7,
    2.5,
    2.0,
    0.00001,
    1e16,
    True,
    [1, "a", None],
    {"k": 1, "j": [True, 2.0]},
    {"error": "oops", "exit_code": 1},
    {"output": "line1\nline2", "exit_code": 137},
    {"nested": {"x": [1.5, "中文"]}},
]

PACK_VECTORS = [
    (13, 17, 23), (235, 241, 247), (110, 119, 131), (99, 108, 120),
    (45, 212, 191), (251, 191, 36), (248, 113, 113), (74, 222, 128),
    (22, 27, 34), (38, 45, 55), (0, 0, 0), (255, 255, 255),
    (1, 2, 3), (128, 128, 128), (255, 0, 0), (0, 255, 0), (0, 0, 255),
] + [(i * 10, 255 - i * 10, (i * 17) % 256) for i in range(25)]


def escape(s):
    return (s.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t")
            .replace("\x1f", "\\x1f").replace("\r", "\\r"))


def unescape(s):
    out, i = [], 0
    while i < len(s):
        c = s[i]
        if c == "\\" and i + 1 < len(s):
            n = s[i + 1]
            i += 2
            if n == "n":
                out.append("\n")
            elif n == "t":
                out.append("\t")
            elif n == "r":
                out.append("\r")
            elif n == "\\":
                out.append("\\")
            elif n == "x" and s[i:i + 2] == "1f":
                out.append("\x1f")
                i += 2
            else:
                out.append(c)
        else:
            out.append(c)
            i += 1
    return "".join(out)


def load_zeroagent():
    sys.path.insert(0, ROOT)
    return runpy.run_path(os.path.join(ROOT, "zeroagent"), run_name="zeroagent_module")


def rows(z):
    fonts = {k: z[n] for k, n in
             (("prose", "F_PROSE"), ("mono", "F_MONO"), ("bold", "F_BOLD"),
              ("small", "F_SMALL"), ("tiny", "F_TINY"))}
    corpus = [unescape(l) for l in open(CORPUS, encoding="utf-8").read().split("\n")]
    for fkey, font in sorted(fonts.items()):
        for s in corpus:
            # PIL's raqm path raises on a string holding a raw newline
            # (raqm_layout() failed); zeroagent never measures one either —
            # wrap() splits paragraphs first. Multi-line corpus strings only
            # go through wrap, single-line ones through everything.
            if "\n" in s:
                yield ("wrap", fkey, str(312), "\x1f".join(z["wrap"](s, font, 312)))
                continue
            yield ("width", fkey, "-", "%.6f" % font.getlength(s))
            for budget in WRAP_BUDGETS:
                lines = z["wrap"](s, font, budget)
                yield ("wrap", fkey, str(budget), "\x1f".join(lines))
            for budget in FIT_BUDGETS:
                yield ("fit", fkey, str(budget), z["fit"](s, font, budget))
    for n in SHORTS:
        yield ("short", "-", str(n), z["short"](n))
    for i, case in enumerate(AS_TEXT_CASES):
        yield ("as_text", "-", "c%d" % i, z["as_text"](case))
    for rgb in PACK_VECTORS:
        img = Image.new("RGB", (1, 1), rgb)
        packed = z["pack_rgb565"](img)
        yield ("pack", "-", "%d,%d,%d" % rgb,
               str(int.from_bytes(packed, "little")))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", help="write goldens here instead of stdout")
    args = ap.parse_args()
    z = load_zeroagent()
    # The expected field is escaped the same way the Rust side escapes it
    # (crate::parity::escape): backslash, newline, tab, CR, unit separator.
    lines = ["\t".join(r[:-1] + (escape(r[-1]),)) for r in rows(z)]
    if args.out:
        os.makedirs(os.path.dirname(args.out), exist_ok=True)
        with open(args.out, "w", encoding="utf-8") as fh:
            fh.write("\n".join(lines) + "\n")
        print("%s: %d rows" % (args.out, len(lines)))
    else:
        sys.stdout.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
