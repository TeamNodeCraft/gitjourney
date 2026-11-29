#!/usr/bin/env python3
"""The project icon: the cursive J of the wordmark's "Journey", cut out of its outline.

    python3 scripts/icon.py www/brand/gitjourney.svg www/brand

writes icon.svg (the J alone, for browser tabs) and icon-tile.svg (the J on a dark rounded
square, for home screens). The word's letters are joined, so the J is clipped along where it
meets the "o": its top swash reaches further right than its stem, above the o's top.
"""
import re, sys

src, out = sys.argv[1], sys.argv[2]
svg = open(src).read()
d = re.findall(r'<path fill="(#[0-9a-fA-F]{6})"[^>]*\sd="([^"]+)"', svg)[1]
colour, path = d
# (the J's right edge, from its top swash down its stem; found by eye on a grid of the outline)
clip = "M500 0 H1115 V284 H1068 L1052 330 L1041 366 L1034 398 L1034 800 H500 Z"
# a square around the J (x 684..1110, y 96..692), centred
size, cx, cy = 640, 897, 394
vb = f"{cx - size // 2} {cy - size // 2} {size} {size}"
body = f'<clipPath id="j"><path d="{clip}"/></clipPath><path fill="{colour}" fill-rule="evenodd" clip-path="url(#j)" d="{path}"/>'
open(f"{out}/icon.svg", "w").write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vb}">{body}</svg>\n')
# the tile: a little more room around the J, on the site's dark background
t = 820
tvb = f"{cx - t // 2} {cy - t // 2} {t} {t}"
tile = f'<rect x="{cx - t // 2}" y="{cy - t // 2}" width="{t}" height="{t}" rx="{t * 0.22:.0f}" fill="#16171c"/>'
open(f"{out}/icon-tile.svg", "w").write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{tvb}">{tile}{body}</svg>\n')
print("ok", vb, tvb)
