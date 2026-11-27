#!/usr/bin/env python3
"""Draws VitDirStat's LiveArea images as 8-bit indexed PNGs.

Each image is a small flat treemap of category colours with 2 px gaps on the
dark background. Run from the repo root:

    python3 tools/make_livearea.py

Standard library only. The output goes to crates/vitdirstat/static/sce_sys/.
"""

import os
import struct
import zlib

BG = 0x0F0F0F
# Games, Apps, Media, Saves, System, Cruft, Other (spec, dark column).
CATEGORY = [0x81D7A5, 0x7BAEFF, 0xE99AF7, 0xF5CF77, 0xCEA580, 0xFFA581, 0x8A8A8A]
PALETTE = [BG] + CATEGORY

# Category index and weight, largest first, shaped like a modded card.
BLOCKS = [(0, 41.2), (1, 6.1), (2, 3.0), (5, 1.6), (4, 1.2), (3, 0.6)]

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "crates", "vitdirstat", "static", "sce_sys")


def squarify(weights, x, y, w, h):
    """Squarified layout in floats, matching vitdirstat-core's order."""
    total = sum(weights)
    areas = [wt * w * h / total for wt in weights]
    out = []
    x_end, y_end = x + w, y + h
    i = 0
    while i < len(areas):
        cw, ch = x_end - x, y_end - y
        side = min(cw, ch)
        j, s = i + 1, areas[i]
        worst = _worst(areas[i:j], s, side)
        while j < len(areas):
            nxt = _worst(areas[i : j + 1], s + areas[j], side)
            if nxt > worst:
                break
            worst, s, j = nxt, s + areas[j], j + 1
        last = j == len(areas)
        if cw >= ch:
            thick = cw if last else s / ch
            pos = y
            for k in range(i, j):
                end = y_end if k + 1 == j else pos + areas[k] / thick
                out.append((x, pos, x + thick, end))
                pos = end
            x += thick
        else:
            thick = ch if last else s / cw
            pos = x
            for k in range(i, j):
                end = x_end if k + 1 == j else pos + areas[k] / thick
                out.append((pos, y, end, y + thick))
                pos = end
            y += thick
        i = j
    return [tuple(round(v) for v in r) for r in out]


def _worst(row, s, side):
    lo, hi = min(row), max(row)
    return max(side * side * hi / (s * s), s * s / (side * side * lo))


def draw(width, height, area, gap=2):
    """A width x height index buffer with the blocks laid out inside area."""
    pixels = bytearray(width * height)
    ax, ay, aw, ah = area
    # Laying out in area + gap and trimming each cell's right and bottom
    # edge by the gap leaves exactly `gap` between neighbours.
    rects = squarify([b[1] for b in BLOCKS], ax, ay, aw + gap, ah + gap)
    for (cat, _), (x0, y0, x1, y1) in zip(BLOCKS, rects):
        for yy in range(y0, y1 - gap):
            row = yy * width
            pixels[row + x0 : row + x1 - gap] = bytes([cat + 1]) * (x1 - gap - x0)
    return pixels


def write_png(path, width, height, pixels):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    raw = b"".join(b"\x00" + bytes(pixels[y * width : (y + 1) * width]) for y in range(height))
    plte = b"".join(struct.pack(">I", c)[1:] for c in PALETTE)
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 3, 0, 0, 0))
    png += chunk(b"PLTE", plte)
    png += chunk(b"IDAT", zlib.compress(raw, 9))
    png += chunk(b"IEND", b"")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(png)


def main():
    images = [
        ("icon0.png", 128, 128, (16, 16, 96, 96)),
        (os.path.join("livearea", "contents", "bg.png"), 840, 500, (456, 48, 336, 404)),
        (os.path.join("livearea", "contents", "startup.png"), 280, 158, (16, 16, 248, 126)),
    ]
    for name, w, h, area in images:
        path = os.path.normpath(os.path.join(OUT, name))
        write_png(path, w, h, draw(w, h, area))
        print(f"wrote {path}")


if __name__ == "__main__":
    main()
