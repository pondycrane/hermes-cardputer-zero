#!/usr/bin/env python3
"""Sym-layer parser tests.

On the Zero, where the device keymap exists:

    python3 tools/test-sym-map.py /home/pondycrane/bin/zeroagent.py

On a host without the device keymap, point it at a copy of the map:

    python3 tools/test-sym-map.py --map /tmp/keymap.map

EXPECTED below is a snapshot of today's device keymap
(/usr/share/keymaps/tca8418_keypad_m5stack_keymap.map): when the device map
legitimately changes, update EXPECTED — the mismatch print shows exactly which
entries differ.  The module is executed with runpy under a non-__main__ name so
main() does not start the UI.  Pillow is required because zeroagent's render
path is imported; this tool uses the real package, not a stub.
"""
import argparse
import os
import runpy
import sys
import tempfile

EXPECTED = {
    26: "!", 27: "@", 39: "#", 40: "$", 41: "%", 43: "^", 51: "&", 52: "*",
    53: "(", 94: ")", 55: "~", 69: "`", 70: "_", 71: "-", 72: "+", 73: "=",
    74: "[", 75: "]", 76: "{", 77: "}", 79: ";", 80: ":", 81: "'", 82: '"',
    83: "<", 85: ">", 86: "\\", 89: "|", 90: ",", 91: ".", 92: "/", 93: "?",
}
DEFAULT_MAP = "/usr/share/keymaps/tca8418_keypad_m5stack_keymap.map"


def diff_map(sym):
    """Line-by-line difference between the parsed map and EXPECTED."""
    out = []
    for code in sorted(set(sym) | set(EXPECTED)):
        got, want = sym.get(code), EXPECTED.get(code)
        if got != want:
            out.append("  keycode %d: got %r, expected %r" % (code, got, want))
    return "\n".join(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("module", nargs="?",
                    default=os.path.join(os.path.dirname(os.path.dirname(
                        os.path.abspath(__file__))), "zeroagent"))
    ap.add_argument("--map", default=DEFAULT_MAP,
                    help="keymap file to parse (default: the device keymap)")
    args = ap.parse_args()

    if not os.path.exists(args.map):
        raise SystemExit("map file missing: %s" % args.map)

    sys.path.insert(0, os.path.dirname(os.path.abspath(args.module)))
    g = runpy.run_path(args.module, run_name="zeroagent_test")
    load_sym_map = g["load_sym_map"]

    sym = load_sym_map(args.map)
    assert len(sym) == len(EXPECTED), \
        "expected %d sym entries, got %d" % (len(EXPECTED), len(sym))
    assert sym == EXPECTED, "map differs:\n" + diff_map(sym)
    assert sym[92] == "/", "SYM[92] = %r" % sym.get(92)
    # The module-level SYM is parsed from the device path at import.  Only
    # assert it on a machine where that path exists; a host copy is still
    # enough to test the parser itself.
    if os.path.exists(DEFAULT_MAP):
        assert g["SYM"] == sym, "module-level SYM is not the parsed map"

    # A truncated file (last line has no keysym) must keep the lines it has and
    # not crash; a missing file and an undecodable file must both fall back to
    # {} — a corrupt keymap must never stop the client from starting.
    tmp = tempfile.NamedTemporaryFile("w", delete=False)
    try:
        tmp.write("keycode 26 = exclam\n"
                  "keycode 27 = at\n"
                  "keycode 92 =\n")
        tmp.close()
        assert load_sym_map(tmp.name) == {26: "!", 27: "@"}
    finally:
        os.unlink(tmp.name)
    assert load_sym_map("/nonexistent/keymap.map") == {}, "missing file"
    bad = tempfile.NamedTemporaryFile("wb", delete=False, suffix=".map")
    try:
        bad.write(b"keycode 92 = slash \xff\xfe\n")
        bad.close()
        assert load_sym_map(bad.name) == {}, "corrupt file must yield {}"
    finally:
        os.unlink(bad.name)

    print("ok: %d entries, SYM[92]='/', truncated, missing and corrupt "
          "files fall back" % len(sym))


if __name__ == "__main__":
    main()
