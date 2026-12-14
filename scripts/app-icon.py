#!/usr/bin/env python3
"""Draws the app icon into crates/kb-app/bundle: icon.png (1024 px),
icon.icns for macOS and icon.ico for Windows. Needs Pillow."""

from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

S = 4  # drawn at 4x, then scaled down for smooth edges
N = 1024 * S
out = Path(__file__).resolve().parent.parent / "crates/kb-app/bundle"


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def draw():
    icon = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    # macOS icon grid: an 824 px tile centred on the 1024 canvas.
    pad, size = 100 * S, 824 * S
    radius = 185 * S

    shadow = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle(
        (pad, pad + 12 * S, pad + size, pad + size + 12 * S), radius, fill=(0, 0, 0, 90)
    )
    icon.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(18 * S)))

    # The tile: the app's blue, lighter at the top.
    tile = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    top, bottom = (58, 150, 255), (0, 86, 184)
    gradient = Image.new("RGBA", (1, N))
    for y in range(N):
        gradient.putpixel((0, y), lerp(top, bottom, y / N) + (255,))
    gradient = gradient.resize((N, N))
    mask = Image.new("L", (N, N), 0)
    ImageDraw.Draw(mask).rounded_rectangle((pad, pad, pad + size, pad + size), radius, fill=255)
    tile.paste(gradient, (0, 0), mask)
    icon.alpha_composite(tile)

    d = ImageDraw.Draw(icon)
    white = (255, 255, 255, 255)
    soft = (255, 255, 255, 150)

    # A note: a page with its title line and text lines.
    px0, py0, px1, py1 = 262 * S, 262 * S, 602 * S, 712 * S
    d.rounded_rectangle((px0, py0, px1, py1), 40 * S, fill=white)
    ink = (0, 102, 204, 255)
    d.rounded_rectangle((px0 + 50 * S, py0 + 60 * S, px1 - 90 * S, py0 + 100 * S), 20 * S, fill=ink)
    for i, end in enumerate((px1 - 50 * S, px1 - 110 * S, px1 - 70 * S, px1 - 150 * S)):
        y = py0 + (160 + i * 62) * S
        d.rounded_rectangle((px0 + 50 * S, y, end, y + 24 * S), 12 * S, fill=(0, 102, 204, 90))

    # Its links: lines to two more notes, drawn as dots.
    hub = (602 * S, 532 * S)
    nodes = [(722 * S, 392 * S), (702 * S, 692 * S)]
    for node in nodes:
        d.line((hub, node), fill=soft, width=26 * S)
    for x, y in nodes + [hub]:
        r = 50 * S if (x, y) != hub else 42 * S
        d.ellipse((x - r, y - r, x + r, y + r), fill=white)
        d.ellipse((x - r + 22 * S, y - r + 22 * S, x + r - 22 * S, y + r - 22 * S), fill=ink)

    return icon.resize((1024, 1024), Image.LANCZOS)


icon = draw()
out.mkdir(parents=True, exist_ok=True)
icon.save(out / "icon.png")
icon.save(out / "icon.icns", sizes=[(16, 16), (32, 32), (64, 64), (128, 128), (256, 256), (512, 512), (1024, 1024)])
icon.save(out / "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
print("wrote", ", ".join(p.name for p in sorted(out.iterdir())))
