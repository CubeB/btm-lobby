#!/usr/bin/env python3
"""Draws btm-lobby.ico and btm-lobby.png, the lobby's icon on Windows, with the shapes of btm-lobby.svg.

    python3 assets/make_icon.py

It needs Pillow. The files it writes are committed, so a build needs neither. Change the SVG and this together.
"""

from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
# What Windows asks for: 16 to 64 in lists and title bars at its display scales, 256 for large tiles.
SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
WINDOW = 64
# Each picture is drawn this many times larger and then reduced, for smooth edges.
FINER = 16

BACK, LINE, HUB, NODE = "#1d2a3a", "#7fa3c7", "#f2b544", "#dce8f4"
CENTRE = (32, 34)
NODES = [(32, 15), (15, 46), (49, 46)]


def draw(size: int) -> Image.Image:
    """The icon at `size` pixels; the SVG's view box is 64 by 64."""
    s = size * FINER / 64
    image = Image.new("RGBA", (size * FINER,) * 2)
    d = ImageDraw.Draw(image)

    def disc(at, r, colour):
        x, y = at
        d.ellipse([(x - r) * s, (y - r) * s, (x + r) * s, (y + r) * s], fill=colour)

    d.rounded_rectangle([2 * s, 2 * s, 62 * s, 62 * s], radius=14 * s, fill=BACK)
    for x, y in NODES:
        d.line([CENTRE[0] * s, CENTRE[1] * s, x * s, y * s], fill=LINE, width=round(4 * s))
    disc(CENTRE, 9, HUB)
    for node in NODES:
        disc(node, 6, NODE)
    return image.resize((size, size), Image.Resampling.BOX)


def main() -> None:
    pictures = {n: draw(n) for n in SIZES}
    largest = pictures[max(SIZES)]
    rest = [p for p in pictures.values() if p is not largest]
    largest.save(HERE / "btm-lobby.ico", sizes=[(n, n) for n in SIZES], append_images=rest)
    pictures[WINDOW].save(HERE / "btm-lobby.png", optimize=True)


if __name__ == "__main__":
    main()
