#!/usr/bin/env python3
"""Generate the Rainbow Super Tool brand assets from ONE source.

The mark is a letter "R" built only from the characters z/z/l/+/w/h/y
(the author's handle: zzl+why), coloured with 45-degree rainbow stripes
(stripe index = (row + col) % 7).

Outputs (assets/branding/):
  logo.txt        plain text-art used by the CLI / GUI "about" & install pages
  rainbow.ico     multi-size Windows icon (16..256) for the exe / NSIS installer
  rainbow-256.png 256px PNG (docs, README)
  rainbow-64.png  64px PNG
"""
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "branding"

ART = [
    "zzzzzzzz",
    "zzzzzzzz",
    "ll      yy",
    "ll      ww",
    "zzzzzzzz",
    "zzzzz  ++",
    "ll  hhh",
    "ll    yyy",
    "ll      ww",
]

# 7 stripe colours, red -> violet (45 deg diagonal, index = (row + col) % 7)
RAINBOW = [
    "#ff2d55",
    "#ff9500",
    "#ffe620",
    "#34c759",
    "#32ade6",
    "#5e5ce6",
    "#bf5af2",
]
BG = "#14141f"


def hex_rgb(h: str):
    h = h.lstrip("#")
    return tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))


def write_logo_txt() -> None:
    (OUT / "logo.txt").write_text("\n".join(ART) + "\n", encoding="utf-8")


def render_icon_png(size: int) -> Image.Image:
    """Render the mark at `size` px via 4x supersampling."""
    ss = 4
    big = size * ss
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # rounded dark plate (keeps the icon readable on light and dark taskbars)
    pad = int(big * 0.02)
    d.rounded_rectangle(
        [pad, pad, big - pad, big - pad], radius=int(big * 0.18), fill=hex_rgb(BG) + (255,)
    )
    cols, rows = max(len(r) for r in ART), len(ART)
    inner = big * 0.82
    cell = inner / max(cols, rows)
    ox = (big - cols * cell) / 2
    oy = (big - rows * cell) / 2
    for r, line in enumerate(ART):
        for c, ch in enumerate(line):
            if ch == " ":
                continue
            x0 = ox + c * cell
            y0 = oy + r * cell
            rgb = hex_rgb(RAINBOW[(r + c) % 7])
            d.rectangle([x0, y0, x0 + cell - 1, y0 + cell - 1], fill=rgb + (255,))
    return img.resize((size, size), Image.LANCZOS)


def write_icons() -> None:
    sizes = [16, 24, 32, 48, 64, 128, 256]
    imgs = [render_icon_png(s) for s in sizes]
    imgs[-1].save(OUT / "rainbow.ico", format="ICO", sizes=[(s, s) for s in sizes])
    imgs[-1].save(OUT / "rainbow-256.png")
    imgs[sizes.index(64)].save(OUT / "rainbow-64.png")


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    write_logo_txt()
    write_icons()
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
