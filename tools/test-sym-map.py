#!/usr/bin/env python3
"""Sym-layer parser tests.

On the Zero, where the device keymap exists:

    python3 tools/test-sym-map.py /home/pondycrane/bin/zeroagent.py

On a host without the device keymap, point it at a copy of the map:

    python3 tools/test-sym-map.py --map /tmp/keymap.map

The module is executed with runpy under a non-__main__ name so main() does not
start the UI.  Pillow is required because zeroagent's render path is imported;
this tool uses the real package, not a stub.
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


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("module", nargs="?",
                    default=os.path.join(os.path.dirname(os.path.dirname(
                        os.path.abspath(__file__))), "zeroagent"))
    ap.add_argument("--map", default=DEFAULT_MAP,
                    help="keymap file to parse (default: the device keymap)")
    args = ap.parse_args()

    sys.path.insert(0, os.path.dirname(os.path.abspath(args.module)))
    g = runpy.run_path(args.module, run_name="zeroagent_test")
    load_sym_map = g["load_sym_map"]

    sym = load_sym_map(args.map)
    assert len(sym) == 32, "expected 32 sym entries, got %d" % len(sym)
    assert sym == EXPECTED, "map differs: %r" % sym
    assert sym[92] == "/", "SYM[92] = %r" % sym.get(92)
    # The module-level SYM is parsed from the device path at import.  Only
    # assert it on a machine where that path exists; a host copy is still
    # enough to test the parser itself.
    if os.path.exists(DEFAULT_MAP):
        assert g["SYM"] == sym, "module-level SYM is not the parsed map"

    # A truncated file (last line has no keysym) must keep the lines it has and
    # not crash; a missing file must fall back to {}.
    tmp = tempfile.NamedTemporaryFile("w", delete=False)
    try:
        tmp.write("keycode 26 = exclam\n"
                  "keycode 27 = at\n"
                  "keycode 92 =\n")
        tmp.close()
        assert load_sym_map(tmp.name) == {26: "!", 27: "@"}
    finally:
        os.unlink(tmp.name)
    assert load_sym_map("/nonexistent/keymap.map") == {}

    print("ok: 32 entries, SYM[92]='/', truncated and missing files fall back")


if __name__ == "__main__":
    main()
