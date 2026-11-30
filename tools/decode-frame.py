#!/usr/bin/env python3
"""Decode a raw /dev/fb0 capture (320x170 RGB565, stride 640) to PNG.

The Zero's panel driver is read with dd on the device:

    ssh -i ~/.cache/zero_key pondycrane@192.168.50.132 \
        'dd if=/dev/fb0 bs=108800 count=1' > /tmp/frame.raw

then decoded here, where PIL lives:

    tools/decode-frame.py /tmp/frame.raw docs/p0/hello-device.png
"""
import sys

from PIL import Image

W, H = 320, 170

def main():
    if len(sys.argv) != 3:
        print(__doc__)
        sys.exit(2)
    raw = open(sys.argv[1], "rb").read()
    if len(raw) < W * H * 2:
        print(f"short capture: {len(raw)} bytes", file=sys.stderr)
        sys.exit(1)
    img = Image.new("RGB", (W, H))
    px = img.load()
    for y in range(H):
        row = raw[y * W * 2:(y + 1) * W * 2]
        for x in range(W):
            v = int.from_bytes(row[x * 2:x * 2 + 2], "little")
            px[x, y] = (
                ((v >> 11) & 31) * 255 // 31,
                ((v >> 5) & 63) * 255 // 63,
                (v & 31) * 255 // 31,
            )
    img.save(sys.argv[2])
    print(sys.argv[2])

if __name__ == "__main__":
    main()
