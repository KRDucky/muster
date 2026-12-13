#!/usr/bin/env python3
"""Writes Muster's app icon (1024x1024 PNG): the light-theme accent, a white "M".

Usage: python3 scripts/make-icon.py OUT.png, then `npx tauri icon OUT.png` in app/.
The accent is oklch(0.52 0.1 192) from app/src/styles/tokens.css.
"""
import math
import sys

from PIL import Image, ImageDraw, ImageFont


def oklch_to_srgb(l, c, h):
    a, b = c * math.cos(math.radians(h)), c * math.sin(math.radians(h))
    l_, m_, s_ = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3, (l - 0.1055613458 * a - 0.0638541728 * b) ** 3, (l - 0.0894841775 * a - 1.2914855480 * b) ** 3
    rgb = (
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_,
    )
    encode = lambda x: 12.92 * x if x <= 0.0031308 else 1.055 * x ** (1 / 2.4) - 0.055
    return tuple(round(255 * min(1, max(0, encode(x)))) for x in rgb)


def main(out):
    size = 1024
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle((0, 0, size - 1, size - 1), radius=220, fill=oklch_to_srgb(0.52, 0.1, 192))
    font = None
    for name in ("DejaVuSans-Bold.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "arialbd.ttf", "Arial Bold.ttf"):
        try:
            font = ImageFont.truetype(name, 640)
            break
        except OSError:
            continue
    font = font or ImageFont.load_default(size=640)
    draw.text((size / 2, size / 2 + 20), "M", font=font, fill="white", anchor="mm")
    image.save(out)


if __name__ == "__main__":
    main(sys.argv[1])
