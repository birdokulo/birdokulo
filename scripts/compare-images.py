#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Compares the pictures of scripts/render-fixtures.sh with the reference pictures, with a tolerance: a pixel differs
# when one of its channels differs by more than --channel (default 24 of 255); a picture fails when more than
# --pixels (default 0.5 %) of its pixels differ. Writes a picture of the differences (red) for each one that fails.
# PNG is read and written here (8-bit RGB/RGBA, not interlaced – what the snapshot example writes), no dependencies.
#   scripts/compare-images.py --reference=<dir> --candidate=<dir> [--diff=<dir>] [--channel=24] [--pixels=0.005]
# Without any reference picture it says so (OPEN: references not yet checked in) and exits 0; exit status 1 when a
# picture fails or a reference has no candidate.
import struct
import sys
import zlib
from pathlib import Path


def option(name, default=None):
    return next((a.split("=", 1)[1] for a in sys.argv[1:] if a.startswith(f"--{name}=")), default)


def read_png(path):
    """(width, height, RGBA bytes)"""
    data = Path(path).read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path}: not a PNG")
    pos, idat, head = 8, [], None
    while pos < len(data):
        length, kind = struct.unpack_from(">I4s", data, pos)
        chunk = data[pos + 8:pos + 8 + length]
        if kind == b"IHDR":
            head = struct.unpack(">IIBBBBB", chunk)
        elif kind == b"IDAT":
            idat.append(chunk)
        elif kind == b"IEND":
            break
        pos += 12 + length
    width, height, depth, colour, _, _, interlace = head
    if depth != 8 or colour not in (2, 6) or interlace:
        raise ValueError(f"{path}: only 8-bit RGB or RGBA without interlacing")
    bpp = 4 if colour == 6 else 3
    raw = zlib.decompress(b"".join(idat))
    stride = width * bpp
    out = bytearray(height * stride)
    prev = bytearray(stride)
    at = 0
    for y in range(height):
        f = raw[at]
        line = bytearray(raw[at + 1:at + 1 + stride])
        at += 1 + stride
        for i in range(stride):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if f == 1:
                line[i] = (line[i] + a) & 255
            elif f == 2:
                line[i] = (line[i] + b) & 255
            elif f == 3:
                line[i] = (line[i] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        out[y * stride:(y + 1) * stride] = line
        prev = line
    if bpp == 3:
        rgba = bytearray()
        for i in range(0, len(out), 3):
            rgba += out[i:i + 3] + b"\xff"
        out = rgba
    return width, height, bytes(out)


def write_png(path, width, height, rgba):
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)
    rows = b"".join(b"\x00" + rgba[y * width * 4:(y + 1) * width * 4] for y in range(height))
    Path(path).write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
                           + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def compare(ref, cand, channel):
    """(pixels that differ, picture of the differences): the candidate greyed, differing pixels red"""
    count, diff = 0, bytearray(len(ref))
    for i in range(0, len(ref), 4):
        if max(abs(ref[i + k] - cand[i + k]) for k in range(4)) > channel:
            count += 1
            diff[i:i + 4] = b"\xff\x00\x00\xff"
        else:
            g = (cand[i] + cand[i + 1] + cand[i + 2]) // 6 + 128
            diff[i:i + 4] = bytes((g, g, g, 255))
    return count, bytes(diff)


def main():
    reference, candidate = option("reference"), option("candidate")
    if not reference or not candidate:
        print("usage: compare-images.py --reference=<dir> --candidate=<dir> [--diff=<dir>]", file=sys.stderr)
        sys.exit(2)
    channel, share = int(option("channel", "24")), float(option("pixels", "0.005"))
    diff_dir = option("diff")
    refs = sorted(Path(reference).glob("*.png")) if Path(reference).is_dir() else []
    if not refs:
        print(f"::warning::no reference pictures in {reference} – the comparison is OPEN until they are checked in "
              "(docs/map.md, \"Headless drawing in CI\")")
        return
    failed = False
    for ref_path in refs:
        cand_path = Path(candidate) / ref_path.name
        if not cand_path.exists():
            print(f"::error::{ref_path.name}: no candidate picture in {candidate}")
            failed = True
            continue
        rw, rh, ref = read_png(ref_path)
        cw, ch, cand = read_png(cand_path)
        if (rw, rh) != (cw, ch):
            print(f"::error::{ref_path.name}: {cw}×{ch}, the reference is {rw}×{rh}")
            failed = True
            continue
        count, diff = compare(ref, cand, channel)
        part = count / (rw * rh)
        verdict = "ok" if part <= share else "DIFFERS"
        print(f"{ref_path.name}: {count} of {rw * rh} pixels differ ({part:.3%}, allowed {share:.3%}) – {verdict}")
        if part > share:
            failed = True
            print(f"::error::{ref_path.name} differs from its reference in {part:.3%} of its pixels")
            if diff_dir:
                Path(diff_dir).mkdir(parents=True, exist_ok=True)
                write_png(Path(diff_dir) / ref_path.name, rw, rh, diff)
    for cand_path in sorted(Path(candidate).glob("*.png")):
        if not (Path(reference) / cand_path.name).exists():
            print(f"::warning::{cand_path.name} has no reference picture yet")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
