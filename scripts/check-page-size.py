#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Android's 16 KB page size: every LOAD segment of a shared library must be aligned to at least 16 KB (0x4000), or the
# library does not load on a device with 16 KB pages – Google Play asks it of every 64-bit library (arm64-v8a,
# x86_64). Reads the ELF program headers itself (no readelf, no dependencies), so it runs on any runner.
#   scripts/check-page-size.py [--align=16384] <lib.so>…
# Prints each LOAD segment's alignment; exit status 1 if one is smaller, 2 if a file is not an ELF library.
import struct
import sys

PT_LOAD = 1


def load_alignments(path):
    """The p_align of every PT_LOAD segment, in file order"""
    with open(path, "rb") as f:
        data = f.read()
    if data[:4] != b"\x7fELF":
        raise ValueError("not an ELF file")
    bits, order = data[4], data[5]
    if bits not in (1, 2) or order not in (1, 2):
        raise ValueError("unknown ELF class or byte order")
    e = "<" if order == 1 else ">"
    if bits == 2:  # ELF64
        phoff, = struct.unpack_from(e + "Q", data, 0x20)
        phentsize, phnum = struct.unpack_from(e + "HH", data, 0x36)
        fmt, align_at = e + "I", 0x30
        align_fmt = e + "Q"
    else:  # ELF32
        phoff, = struct.unpack_from(e + "I", data, 0x1C)
        phentsize, phnum = struct.unpack_from(e + "HH", data, 0x2A)
        fmt, align_at = e + "I", 0x1C
        align_fmt = e + "I"
    aligns = []
    for i in range(phnum):
        at = phoff + i * phentsize
        p_type, = struct.unpack_from(fmt, data, at)
        if p_type == PT_LOAD:
            aligns.append(struct.unpack_from(align_fmt, data, at + align_at)[0])
    return bits * 32, aligns


def main():
    need = 0x4000
    files = []
    for a in sys.argv[1:]:
        if a.startswith("--align="):
            need = int(a.split("=", 1)[1], 0)
        else:
            files.append(a)
    if not files:
        print(__doc__ or "usage: check-page-size.py [--align=16384] <lib.so>…", file=sys.stderr)
        sys.exit(2)
    failed = False
    for path in files:
        try:
            bits, aligns = load_alignments(path)
        except (OSError, ValueError, struct.error) as err:
            print(f"::error::{path}: {err}", file=sys.stderr)
            sys.exit(2)
        if not aligns:
            print(f"::error::{path}: no LOAD segment", file=sys.stderr)
            sys.exit(2)
        small = [a for a in aligns if a < need]
        listed = ", ".join(hex(a) for a in aligns)
        if small:
            failed = True
            print(f"::error::{path} (ELF{bits}): LOAD segments aligned {listed} – each must be at least {hex(need)}",
                  file=sys.stderr)
        else:
            print(f"{path} (ELF{bits}): {len(aligns)} LOAD segments aligned {listed} – at least {hex(need)}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
