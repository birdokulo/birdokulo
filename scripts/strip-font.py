#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes the label font the map engine embeds (crates/birdokulo-map/assets/fonts/NotoSans.ttf) from Noto Sans as the
Noto project publishes it: the variable font (axes wght and wdth), version 2.015, SHA-256
511cc04b442ffcc3b24d65c2cc780bdffaf482b20ba0aebdc8f27b37017ff0f5.

The engine draws glyphs with fontdue, which reads the default outlines (glyf), metrics, cmap and a `kern` table only:
no variations (gvar, HVAR, MVAR, avar, fvar, STAT), no OpenType layout (GPOS, GSUB, GDEF; Noto Sans has no `kern`)
and no glyph names. Those tables are dropped and `post` becomes format 3; the timestamp is kept, so the output is
reproducible. 1.58 MB become 0.31 MB, and every glyph fontdue rasterises comes out byte for byte the same (all 2965
characters at 11, 13, 16, 24 and 40 px, with their metrics; checked 2026-12-18). Glyphs and outlines are not
touched. OFL-1.1 allows modified versions; the font's copyright notice names no reserved font name.

Needs fontTools (checked with 4.63.0):  python3 scripts/strip-font.py 'NotoSans[wdth,wght].ttf' out.ttf
"""

import sys

from fontTools.ttLib import TTFont

DROPPED = ["gvar", "HVAR", "MVAR", "avar", "fvar", "STAT", "GPOS", "GSUB", "GDEF"]


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit("usage: strip-font.py IN.ttf OUT.ttf")
    font = TTFont(sys.argv[1], recalcTimestamp=False)
    for tag in DROPPED:
        if tag in font:
            del font[tag]
    font["post"].formatType = 3.0
    font.save(sys.argv[2])


if __name__ == "__main__":
    main()
