#!/usr/bin/env python3
"""Render the TinyHermes grid icon (100x100 PNG). Flat fills, no AA.

At 48-56 px on the panel the "baby" has to come from geometry, not detail:
an oversized head, one hair curl off the crown, a skin tone rather than white,
and big eyes over a small mouth with round blush cheeks.  The headband arcs
over the skull and the cups overhang the head edges on both sides.

Run from anywhere with Pillow installed:

    python3 tools/make-icon.py

It writes packaging/zeroagent.png (installed as zeroagent.png) and the 1x and
6x evidence files under docs/launcher/.  The 6x file is a nearest-neighbour
upscale so the pixel edges stay visible.
"""
from collections import Counter
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
ICON = ROOT / "packaging" / "zeroagent.png"
EVIDENCE = ROOT / "docs" / "launcher"

# gh0st Mint palette, plus the infant cues the tile needs: skin, hair, blush.
TEAL = (0x2D, 0xD4, 0xBF, 255)   # #2DD4BF
DARK = (0x16, 0x1B, 0x22, 255)   # #161B22
INK = (0xEB, 0xF1, 0xF7, 255)    # #EBF1F7
SKIN = (0xFA, 0xDC, 0xC4, 255)   # #FADCC4
HAIR = (0x96, 0x69, 0x4E, 255)   # #96694E
BLUSH = (0xF0, 0xAA, 0xA0, 255)  # #F0AAA0

S, CX = 100, 50
SCALE = 6


def rect(px, x0, y0, x1, y1, c):
    for y in range(y0, y1):
        for x in range(x0, x1):
            if 0 <= x < S and 0 <= y < S:
                px[x, y] = c


def disc(px, cx, cy, r, c):
    r2 = r * r
    for y in range(int(cy - r), int(cy + r) + 1):
        for x in range(int(cx - r), int(cx + r) + 1):
            if (x - cx) ** 2 + (y - cy) ** 2 <= r2 and 0 <= x < S and 0 <= y < S:
                px[x, y] = c


def band(px, cx, cy, r_out, r_in, c, y_max):
    """Upper arc of a ring -- the headphone headband."""
    ro2, ri2 = r_out * r_out, r_in * r_in
    for y in range(int(cy - r_out), y_max + 1):
        for x in range(int(cx - r_out), int(cx + r_out) + 1):
            d = (x - cx) ** 2 + (y - cy) ** 2
            if ri2 <= d <= ro2 and 0 <= x < S and 0 <= y < S:
                px[x, y] = c


def draw():
    im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    px = im.load()

    # Dark tile with 3px corner steps.
    rect(px, 4, 4, 96, 96, DARK)
    rect(px, 2, 10, 4, 90, DARK)
    rect(px, 96, 10, 98, 90, DARK)
    rect(px, 10, 2, 90, 4, DARK)
    rect(px, 10, 96, 90, 98, DARK)

    # Cue 1: oversized head (r=27) -- the strongest baby signal.
    disc(px, CX, 60, 27, SKIN)

    # Hair fringe across the crown.
    rect(px, 27, 38, 73, 44, HAIR)

    # Headband over the skull, behind the curl.
    band(px, CX, 58, 34, 28, TEAL, 46)

    # Cue 2: the curl -- a stalk that hooks left. Survives at 1x.
    rect(px, 49, 20, 52, 28, HAIR)
    rect(px, 44, 20, 52, 23, HAIR)
    rect(px, 44, 23, 47, 27, HAIR)

    # Cue 4: big, dark, wide-set eyes with catchlights.
    disc(px, 39, 62, 4, DARK)
    disc(px, 61, 62, 4, DARK)
    px[37, 60] = INK
    px[59, 60] = INK

    # Tiny mouth (infant proportion: eyes >> mouth).
    rect(px, 46, 73, 54, 75, TEAL)
    rect(px, 44, 72, 47, 73, TEAL)
    rect(px, 53, 72, 56, 73, TEAL)

    # Cue 4: round cheeks.
    rect(px, 30, 68, 37, 73, BLUSH)
    rect(px, 63, 68, 70, 73, BLUSH)

    # Cups overhang the head on both sides.
    rect(px, 20, 50, 30, 76, TEAL)
    rect(px, 70, 50, 80, 76, TEAL)
    rect(px, 22, 54, 28, 72, INK)
    return im


def ascii_preview(im, size=50):
    """Print a terminal preview at roughly the size the grid shows."""
    chars = {
        (0, 0, 0, 0): " ",
        DARK: ".",
        TEAL: "T",
        INK: "#",
        SKIN: "s",
        HAIR: "h",
        BLUSH: "b",
    }
    step = S // size
    rows = []
    for y in range(0, S, step):
        row = "".join(chars.get(im.getpixel((x, y)), "?") for x in range(0, S, step))
        rows.append(row)
    return "\n".join(rows)


def main():
    im = draw()
    ICON.parent.mkdir(parents=True, exist_ok=True)
    EVIDENCE.mkdir(parents=True, exist_ok=True)

    im.save(ICON)
    im.save(EVIDENCE / "icon-1x.png")
    im.resize((S * SCALE, S * SCALE), Image.Resampling.NEAREST).save(
        EVIDENCE / "icon-6x.png"
    )

    counts = Counter(im.getdata())
    print(f"wrote {ICON} ({im.size[0]}x{im.size[1]} {im.mode})")
    print(f"wrote {EVIDENCE / 'icon-1x.png'}")
    print(f"wrote {EVIDENCE / 'icon-6x.png'} ({S * SCALE}x{S * SCALE})")
    print(f"colors: {len(counts)} (transparent + {len(counts) - 1} flat fills)")
    preview = ascii_preview(im)
    if "?" in preview:
        print("warning: blended/unknown pixels")
    print()
    print(preview)


if __name__ == "__main__":
    main()
