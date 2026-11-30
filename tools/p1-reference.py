#!/usr/bin/env python3
"""Render the P1 demo scenario through the Python stack — the Before image.

The After image is docs/p1/panel-demo-device.png: the same scenario drawn on
the Zero's panel by //crates/tinyhermes:panel_demo (tinyhermes-panel's
canvas, shaped metrics, dirty-row flush). This script draws the identical
row list, palette and coordinates with zeroagent's own drawing stack (PIL +
ImageDraw + the system DejaVu faces), so the two images compare like with
like. The wrap points are also machine-verified — 2896 golden rows in
crates/tinyhermes-panel/testdata/ plus the live runner in
tools/test-p1-parity.py — these PNGs are the human-visible comparison.

    python3 tools/p1-reference.py docs/p1/panel-demo-python-reference.png
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import runpy

from PIL import Image, ImageDraw

z = runpy.run_path(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "zeroagent"),
                    run_name="zeroagent_module")

W, H = 320, 170
BG, FG, DIM, THOUGHT = z["BG"], z["FG"], z["DIM"], z["THOUGHT"]
TEAL, AMBER, RED, GREEN = z["TEAL"], z["AMBER"], z["RED"], z["GREEN"]
PANEL, RULE = z["PANEL"], z["RULE"]
F_PROSE, F_MONO, F_BOLD, F_SMALL, F_TINY = (
    z["F_PROSE"], z["F_MONO"], z["F_BOLD"], z["F_SMALL"], z["F_TINY"])
wrap, fit = z["wrap"], z["fit"]

TEXT_W = z["TEXT_W"]
TOP_H, INPUT_H, BODY_Y, LINE_H = z["TOP_H"], z["INPUT_H"], z["BODY_Y"], z["LINE_H"]
MAX_LINES, PAD_X = z["MAX_LINES"], z["PAD_X"]


def transcript_rows():
    """The same rows crates/tinyhermes/src/bin/panel_demo.rs lays out."""
    rows = []
    for i, l in enumerate(wrap("why is the panel path fast on this device?", F_PROSE, TEXT_W - 14)):
        rows.append((("› " if i == 0 else "  ") + l, TEAL, F_PROSE))
    rows.append(("● uname -m", GREEN, F_MONO))
    rows.append(("  aarch64", DIM, F_TINY))
    rows.append(("~ 采样到的事件流先落成 transcript 块，再按 14px 行距重排", THOUGHT, F_SMALL))
    answer = ("The Python client spends 41.9 ms per frame; the panel layer is the part under "
              "5 ms. Same wrap points as zeroagent: "
              "https://example.com/very/long/path/that/wraps/around?q=1#anchor — measured, not estimated.")
    for l in wrap(answer, F_PROSE, TEXT_W):
        rows.append((l, FG, F_PROSE))
    for l in wrap("中文文本按行宽折行，mixed with Latin words, exactly like the Python client does it.", F_PROSE, TEXT_W):
        rows.append((l, FG, F_PROSE))
    rows.append((fit("gateway reconnected", F_SMALL, TEXT_W), DIM, F_SMALL))
    rows.append(("✗ make -j8", RED, F_MONO))
    rows.append(("  exit code 2", DIM, F_TINY))
    return rows


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/p1/panel-demo-python-reference.png"
    img = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(img)
    d.rectangle([0, 0, W, TOP_H - 1], fill=PANEL)
    d.ellipse([3, 5, 8, 10], fill=AMBER)
    d.text((11, 1), "hermes", font=F_BOLD, fill=TEAL)
    mx = 11 + F_BOLD.getlength("hermes") + 6
    d.text((mx, 2), "· demo", font=F_TINY, fill=TEAL)
    right = "14k · working"
    rw = F_TINY.getlength(right)
    d.text((W - rw - 3, 2), right, font=F_TINY, fill=AMBER)
    d.line([0, TOP_H, W, TOP_H], fill=RULE)

    y = BODY_Y
    for text, col, font in transcript_rows()[:MAX_LINES]:
        d.text((PAD_X, y), text, font=font, fill=col)
        y += LINE_H

    d.line([0, H - INPUT_H - 1, W, H - INPUT_H - 1], fill=RULE)
    d.rectangle([0, H - INPUT_H, W, H], fill=PANEL)
    d.text((PAD_X, H - INPUT_H + 1), "›", font=F_BOLD, fill=TEAL)
    # zeroagent draws the hint at x0 + 5, right of where the caret sits
    # with no input (cx = x0 + getlength(shown) = x0)
    d.text((PAD_X + 17, H - INPUT_H + 1), "ask hermes…", font=F_PROSE, fill=DIM)
    # final demo frame: caret off
    img.save(out)
    print(out)


if __name__ == "__main__":
    main()
