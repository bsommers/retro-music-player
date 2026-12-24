"""Generate the app icon in every format from one pixel-grid description.

Run via scripts/make-icons.sh. Needs Pillow. Output is deterministic.
Writes assets/icon.svg, icon.png (1024), icon.icns, icon.ico.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 1024
# Rounded-square plate with the margin macOS expects around app icons.
PLATE = (100, 100, 824, 180)  # x, y, side, corner radius
SCREEN = (172, 172, 680, 96)
CELL = 40  # the screen is a 17x17 grid of 40px cells
BORDER = "#7C70DA"  # light blue frame
BLUE = "#352879"  # screen
SHADOW = "#1F174F"
INK = "#F4F2FF"
ACCENT = "#FFB86B"

# (col, row, width, height) in grid cells: two beamed eighth notes.
NOTE = [
    (6, 3, 8, 2),  # beam
    (6, 5, 1, 6),  # left stem
    (13, 5, 1, 5),  # right stem
    (5, 10, 2, 1), (4, 11, 3, 1), (4, 12, 2, 1),  # left head
    (12, 9, 2, 1), (11, 10, 3, 1), (11, 11, 2, 1),  # right head
]
CURSOR = [(2, 14, 1, 1)]  # the blinking block of an 8-bit prompt
BARS = [(10, 14, 1, 1), (12, 13, 1, 2), (14, 14, 1, 1)]


def cells(rects, dx=0, dy=0):
    ox, oy = SCREEN[0], SCREEN[1]
    for c, r, w, h in rects:
        yield (ox + c * CELL + dx, oy + r * CELL + dy, w * CELL, h * CELL)


def layers():
    """Yield (fill, [x, y, w, h]) back to front."""
    for rect in cells(NOTE, 14, 14):
        yield SHADOW, rect
    for rect in cells(NOTE):
        yield INK, rect
    for rect in cells(CURSOR):
        yield BORDER, rect
    for rect in cells(BARS):
        yield ACCENT, rect


def svg():
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {SIZE} {SIZE}" '
        f'width="{SIZE}" height="{SIZE}" role="img" aria-label="Retro Music Player">',
        '  <rect x="{0}" y="{1}" width="{2}" height="{2}" rx="{3}" fill="{4}"/>'.format(*PLATE, BORDER),
        '  <rect x="{0}" y="{1}" width="{2}" height="{2}" rx="{3}" fill="{4}"/>'.format(*SCREEN, BLUE),
        '  <g shape-rendering="crispEdges">',
    ]
    for fill, (x, y, w, h) in layers():
        out.append(f'    <rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{fill}"/>')
    out += ["  </g>", "</svg>", ""]
    return "\n".join(out)


def png():
    scale = 4  # supersample so the rounded corners are smooth
    img = Image.new("RGBA", (SIZE * scale, SIZE * scale), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)

    def box(x, y, w, h):
        return [x * scale, y * scale, (x + w) * scale - 1, (y + h) * scale - 1]

    for (x, y, side, radius), fill in ((PLATE, BORDER), (SCREEN, BLUE)):
        draw.rounded_rectangle(box(x, y, side, side), radius * scale, fill=fill)
    for fill, (x, y, w, h) in layers():
        draw.rectangle(box(x, y, w, h), fill=fill)
    return img.resize((SIZE, SIZE), Image.LANCZOS)


def main():
    assets = Path(sys.argv[1])
    assets.mkdir(parents=True, exist_ok=True)
    (assets / "icon.svg").write_text(svg(), encoding="utf-8")
    img = png()
    img.save(assets / "icon.png", optimize=True)
    img.save(assets / "icon.icns")
    img.save(
        assets / "icon.ico",
        sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)],
    )
    print(f"wrote icon.svg, icon.png, icon.icns, icon.ico to {assets}")


if __name__ == "__main__":
    main()
