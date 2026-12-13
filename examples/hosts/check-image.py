#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Checks that a screenshot (PNG, 8-bit, not interlaced) or a frame (binary PPM) shows a map, not a blank screen:
the most common colour covers at most 98 % of the pixels and there are at least 16 distinct colours (at 5 bits a
channel). The platform's own screenshot (simctl, adb screencap, xwd) proves more than the read-back of the surface:
the frame reached the screen.

    examples/hosts/check-image.py <image> [--region x y width height]

Exit 0 if it shows a map. Standard library only."""

import struct
import sys
import zlib
from collections import Counter


def read_ppm(data):
    fields = []
    i = 0
    while len(fields) < 4:
        while data[i : i + 1].isspace():
            i += 1
        if data[i : i + 1] == b"#":
            i = data.index(b"\n", i) + 1
            continue
        j = i
        while not data[j : j + 1].isspace():
            j += 1
        fields.append(data[i:j])
        i = j
    if fields[0] != b"P6" or fields[3] != b"255":
        raise ValueError("only binary PPM with 8-bit channels")
    width, height = int(fields[1]), int(fields[2])
    pixels = data[i + 1 : i + 1 + width * height * 3]
    return width, height, 3, pixels


def read_png(data):
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos, idat, header = 8, b"", None
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length
    width, height, depth, colour, _, _, interlace = header
    channels = {2: 3, 6: 4}.get(colour)
    if depth != 8 or channels is None or interlace:
        raise ValueError(f"PNG of depth {depth}, colour type {colour}, interlace {interlace} not handled")
    raw = zlib.decompress(idat)
    stride = width * channels
    out = bytearray(height * stride)
    prev = bytearray(stride)
    for y in range(height):
        f = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        for x in range(stride):
            a = line[x - channels] if x >= channels else 0
            b = prev[x]
            c = prev[x - channels] if x >= channels else 0
            if f == 1:
                line[x] = (line[x] + a) & 255
            elif f == 2:
                line[x] = (line[x] + b) & 255
            elif f == 3:
                line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[x] = (line[x] + pred) & 255
        out[y * stride : (y + 1) * stride] = line
        prev = line
    return width, height, channels, bytes(out)


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    path = args[0]
    data = open(path, "rb").read()
    width, height, channels, pixels = read_png(data) if data[:4] == b"\x89PNG" else read_ppm(data)
    x0, y0, w, h = 0, 0, width, height
    if "--region" in args:
        i = args.index("--region")
        x0, y0, w, h = (int(v) for v in args[i + 1 : i + 5])
        w, h = min(w, width - x0), min(h, height - y0)
    colours = Counter()
    for y in range(y0, y0 + h, 2):  # every other row and column: enough to tell a map from a blank screen
        row = pixels[(y * width + x0) * channels : (y * width + x0 + w) * channels]
        for x in range(0, len(row), 2 * channels):
            colours[(row[x] >> 3, row[x + 1] >> 3, row[x + 2] >> 3)] += 1
    total = sum(colours.values())
    top = colours.most_common(1)[0][1] / total if total else 1.0
    print(f"{path}: {width} x {height}, most common colour {100 * top:.1f} %, distinct colours {len(colours)}")
    if total == 0 or top > 0.98 or len(colours) < 16:
        print("FAIL: blank")
        sys.exit(1)
    print("PASS")


if __name__ == "__main__":
    main()
