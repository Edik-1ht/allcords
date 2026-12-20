"""Draws the Christmas tree of the Allcords home page.

Writes rust/assets/christmas-tree.png (600x840, transparent) and
rust/src/christmas_lights.rs: normalized spots the app animates (garland bulbs, bauble
shines, the star). Run: python tools/christmas_tree.py [preview.png]
"""
import math
import random
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

W, H = 300, 420  # layout units
OUT = 2  # output pixels per unit
S = 8  # drawing pixels per unit (supersampled)
ROOT = Path(__file__).resolve().parent.parent
rng = random.Random(7)

GREEN = (38, 128, 58)
GREEN_LIGHT = (92, 184, 96)
GREEN_DARK = (16, 74, 34)
LINE = (12, 46, 22)
SNOW = (248, 251, 255)
SNOW_SHADE = (190, 212, 236)
GOLD = (247, 194, 58)
GOLD_DARK = (170, 110, 16)
RED = (208, 40, 44)
BLUE = (52, 132, 218)
SILVER = (214, 222, 232)
TRUNK = (128, 82, 40)
TRUNK_DARK = (72, 42, 16)


def s(v):
    return v * S


def w_(v):
    return max(1, round(v * S))


TIERS = [(214, 330, 132, 7), (156, 264, 108, 6), (104, 204, 84, 5), (60, 144, 58, 4)]


def tier_outline(top, bottom, half, bumps):
    cx = W / 2
    pts = []
    for i in range(33):
        f = i / 32
        pts.append((cx - half * (f ** 0.8), top + (bottom - top) * f))
    width = 2 * half / bumps
    for b in range(bumps):
        x0 = cx - half + b * width
        for i in range(1, 17):
            a = math.pi * i / 16
            pts.append((x0 + width / 2 - math.cos(a) * width / 2, bottom + math.sin(a) * width * 0.38))
    for i in range(32, -1, -1):
        f = i / 32
        pts.append((cx + half * (f ** 0.8), top + (bottom - top) * f))
    return pts, width


def layer(img, draw_fn, blur=0, mask=None):
    over = Image.new("RGBA", img.size, (0, 0, 0, 0))
    draw_fn(ImageDraw.Draw(over))
    if blur:
        over = over.filter(ImageFilter.GaussianBlur(s(blur)))
    if mask is not None:
        over.putalpha(Image.composite(over.getchannel("A"), Image.new("L", img.size, 0), mask))
    img.alpha_composite(over)


def draw_tier(img, top, bottom, half, bumps):
    pts, width = tier_outline(top, bottom, half, bumps)
    big = [(s(x), s(y)) for x, y in pts]
    cx = W / 2
    # Shadow the tier casts on the one below.
    layer(img, lambda d: d.polygon([(x, y + s(5)) for x, y in big], fill=(0, 0, 0, 90)), blur=4)
    mask = Image.new("L", img.size, 0)
    ImageDraw.Draw(mask).polygon(big, fill=255)
    ImageDraw.Draw(img).polygon(big, fill=GREEN)

    def shading(d):
        d.polygon([(s(cx - 2), s(top + 6)), (s(cx - half), s(bottom + 6)), (s(cx - half * 0.25), s(bottom + 6))], fill=GREEN_LIGHT + (190,))
        d.polygon([(s(cx + 10), s(top + 18)), (s(cx + half * 1.1), s(bottom + 14)), (s(cx + half * 0.4), s(bottom + 14))], fill=GREEN_DARK + (170,))
        d.rectangle([s(cx - half), s(bottom - 8), s(cx + half), s(bottom + 30)], fill=GREEN_DARK + (110,))

    layer(img, shading, blur=7, mask=mask)

    def needles(d):
        # Short needles everywhere inside, light ones on the left, dark ones on the right.
        for _ in range(int(half * (bottom - top) / 9)):
            f = rng.random() ** 0.7
            y = top + 8 + (bottom - top + 6) * f
            x = cx + (rng.random() * 2 - 1) * half * (f ** 0.8)
            lean = (x - cx) / max(half, 1)
            color = GREEN_LIGHT if rng.random() < 0.5 - lean * 0.35 else GREEN_DARK
            length = 3 + rng.random() * 4
            angle = math.pi / 2 + lean * 0.9 + (rng.random() - 0.5) * 0.5
            d.line([(s(x), s(y)), (s(x + math.cos(angle) * length * (1 if lean >= 0 else -1) * 0.6), s(y + math.sin(angle) * length))],
                   fill=color + (150,), width=w_(0.9))

    layer(img, needles, mask=mask)
    d = ImageDraw.Draw(img)
    # Needle fringe on each lobe, then the folds.
    for b in range(bumps):
        x0 = cx - half + b * width
        for i in range(1, 12):
            a = math.pi * i / 12
            px = x0 + width / 2 - math.cos(a) * width / 2
            py = bottom + math.sin(a) * width * 0.38
            d.line([(s(px), s(py - 4)), (s(px + (rng.random() - 0.5) * 2), s(py + 2.5))], fill=GREEN_DARK, width=w_(1.1))
        box = [s(x0 + width * 0.16), s(bottom - width * 0.32), s(x0 + width * 0.84), s(bottom + width * 0.28)]
        d.arc(box, 30, 150, fill=GREEN_DARK, width=w_(1.6))
    d.line(big + [big[0]], fill=LINE, width=w_(2.4), joint="curve")
    return width


def snow_caps(img, top, bottom, half, bumps, width, lobes):
    """Snow resting on some lobes, following their round top."""
    cx = W / 2

    def caps(d, color, dy):
        for b in lobes:
            x0 = cx - half + b * width
            box = [s(x0 + width * 0.1), s(bottom - width * 0.42 + dy), s(x0 + width * 0.9), s(bottom + width * 0.2 + dy)]
            d.chord(box, 200, 340, fill=color)

    layer(img, lambda d: caps(d, SNOW_SHADE + (255,), 1.6))
    layer(img, lambda d: caps(d, SNOW + (255,), 0))


def garland(img, top, bottom, half, phase):
    """A string of lights sagging across the tier. Returns the bulb centres."""
    cx = W / 2
    pts = []
    for i in range(41):
        f = i / 40
        y0 = top + (bottom - top) * (0.45 + 0.35 * f)
        span = half * ((y0 - top) / (bottom - top)) ** 0.8
        x = cx - span * 0.92 + 2 * span * 0.92 * f
        y = y0 + math.sin(f * math.pi) * 8 + math.sin(f * math.pi * 6 + phase) * 1.5
        pts.append((x, y))
    d = ImageDraw.Draw(img)
    d.line([(s(x), s(y)) for x, y in pts], fill=(30, 30, 30), width=w_(1.2), joint="curve")
    bulbs = []
    for i in range(2, 40, 5):
        x, y = pts[i]
        bulbs.append((x, y + 3))
    return bulbs


def bauble(d, cx, cy, r, color):
    dark = tuple(int(c * 0.5) for c in color)
    d.line([(s(cx), s(cy - r - 6)), (s(cx), s(cy - r))], fill=GOLD_DARK, width=w_(0.8))
    d.rounded_rectangle([s(cx - r * 0.32), s(cy - r - 2.6), s(cx + r * 0.32), s(cy - r + 1)], radius=s(0.8), fill=GOLD, outline=GOLD_DARK, width=w_(0.6))
    d.ellipse([s(cx - r), s(cy - r), s(cx + r), s(cy + r)], fill=dark)
    d.ellipse([s(cx - r + 0.9), s(cy - r + 0.9), s(cx + r - 0.9), s(cy + r - 0.9)], fill=tuple(int(c * 0.78) for c in color))
    d.ellipse([s(cx - r + 0.9), s(cy - r + 0.9), s(cx + r * 0.5), s(cy + r * 0.4)], fill=color)
    d.ellipse([s(cx - r * 0.62), s(cy - r * 0.64), s(cx - r * 0.1), s(cy - r * 0.18)], fill=(255, 255, 255, 235))
    d.ellipse([s(cx + r * 0.25), s(cy + r * 0.3), s(cx + r * 0.55), s(cy + r * 0.6)], fill=(255, 255, 255, 70))
    return (cx - r * 0.36, cy - r * 0.41)


def candy_cane(img, x, y, length, angle):
    a = math.radians(angle)
    ux, uy = math.sin(a), -math.cos(a)
    px, py = math.cos(a), math.sin(a)
    path = [(x + ux * length * i / 39, y + uy * length * i / 39) for i in range(40)]
    r = length * 0.22
    hx, hy = x + ux * length + px * r, y + uy * length + py * r
    for i in range(1, 31):
        t = math.pi * i / 30
        path.append((hx - px * r * math.cos(t) + ux * r * math.sin(t), hy - py * r * math.cos(t) + uy * r * math.sin(t)))
    big = [(s(u), s(v)) for u, v in path]
    d = ImageDraw.Draw(img)
    d.line(big, fill=(110, 18, 22), width=w_(6.4), joint="curve")
    d.line(big, fill=(255, 255, 255), width=w_(4.8), joint="curve")
    for i in range(0, len(big) - 4, 7):
        d.line(big[i:i + 4], fill=(212, 34, 38), width=w_(4.8))
    for e in (big[0], big[-1]):
        d.ellipse([e[0] - s(2.4), e[1] - s(2.4), e[0] + s(2.4), e[1] + s(2.4)], fill=(255, 255, 255))


def gift(img, x, y, w, h, color, ribbon):
    dark = tuple(int(c * 0.6) for c in color)
    d = ImageDraw.Draw(img)
    d.rectangle([s(x), s(y + 5), s(x + w), s(y + h)], fill=color, outline=dark, width=w_(1))
    layer(img, lambda dd: dd.rectangle([s(x + w * 0.6), s(y + 5), s(x + w), s(y + h)], fill=(0, 0, 0, 60)))
    d = ImageDraw.Draw(img)
    d.rectangle([s(x - 1.5), s(y), s(x + w + 1.5), s(y + 7)], fill=color, outline=dark, width=w_(1))
    d.rectangle([s(x + w / 2 - 2.4), s(y), s(x + w / 2 + 2.4), s(y + h)], fill=ribbon)
    d.rectangle([s(x - 1.5), s(y + 2.2), s(x + w + 1.5), s(y + 5)], fill=ribbon)
    bx, by = x + w / 2, y
    for side in (-1, 1):
        d.ellipse([s(bx + side * 7.5 - 5), s(by - 6), s(bx + side * 7.5 + 5), s(by + 1)], fill=ribbon, outline=tuple(int(c * 0.7) for c in ribbon), width=w_(0.8))
    d.ellipse([s(bx - 2.8), s(by - 3.6), s(bx + 2.8), s(by + 1.6)], fill=ribbon, outline=tuple(int(c * 0.7) for c in ribbon), width=w_(0.8))


def star(img, cx, cy, outer, inner):
    pts = []
    for i in range(10):
        r = outer if i % 2 == 0 else inner
        a = -math.pi / 2 + i * math.pi / 5
        pts.append((s(cx + r * math.cos(a)), s(cy + r * math.sin(a))))
    layer(img, lambda d: d.ellipse([s(cx - 40), s(cy - 40), s(cx + 40), s(cy + 40)], fill=(255, 210, 90, 90)), blur=14)
    d = ImageDraw.Draw(img)
    d.polygon(pts, fill=GOLD)
    for k in range(5):  # faceted: lit and shaded halves of each point
        tip, left = pts[2 * k], pts[(2 * k - 1) % 10]
        d.polygon([(s(cx), s(cy)), left, tip], fill=(255, 226, 128) if k in (0, 4) else (238, 176, 40))
    d.line(pts + [pts[0]], fill=GOLD_DARK, width=w_(1.8), joint="curve")


def main():
    img = Image.new("RGBA", (s(W), s(H)), (0, 0, 0, 0))
    # Warm light around the tree. The ground of snow is drawn by the app, to the window's edges.
    layer(img, lambda d: d.ellipse([s(20), s(60), s(280), s(400)], fill=(255, 190, 90, 34)), blur=30)
    d = ImageDraw.Draw(img)
    d.rectangle([s(136), s(336), s(164), s(392)], fill=TRUNK, outline=TRUNK_DARK, width=w_(1.4))
    for xx in (143, 151, 158):
        d.line([s(xx), s(344), s(xx + 0.6), s(390)], fill=TRUNK_DARK, width=w_(1))

    widths = []
    for top, bottom, half, bumps in TIERS:
        widths.append(draw_tier(img, top, bottom, half, bumps))
    for (top, bottom, half, bumps), width, lobes in zip(TIERS, widths, [(1, 4, 6), (0, 3, 5), (1, 3), (0, 2)]):
        snow_caps(img, top, bottom, half, bumps, width, lobes)

    bulbs = []
    for (top, bottom, half, _), phase in zip(TIERS, (0.3, 1.4, 2.2, 0.8)):
        bulbs += garland(img, top, bottom, half, phase)
    d = ImageDraw.Draw(img)
    for x, y in bulbs:  # unlit bulbs; the app lights them
        d.ellipse([s(x - 2.2), s(y - 2.8), s(x + 2.2), s(y + 2.8)], fill=(90, 90, 96), outline=(30, 30, 30), width=w_(0.5))

    for x, y, length, angle in [(170, 128, 26, 10), (118, 196, 30, -8), (196, 262, 30, 12), (100, 322, 32, -10)]:
        candy_cane(img, x, y, length, angle)
    d = ImageDraw.Draw(img)
    baubles = [
        (134, 112, 7, GOLD), (166, 96, 6.5, RED), (150, 134, 8, BLUE),
        (92, 182, 8.5, RED), (210, 186, 8.5, GOLD), (150, 172, 8, SILVER),
        (74, 244, 9, BLUE), (228, 240, 9, RED), (140, 232, 9.5, RED), (176, 214, 8, GOLD),
        (54, 312, 9.5, GOLD), (246, 306, 9.5, BLUE), (160, 300, 10, BLUE), (204, 324, 9, SILVER), (120, 286, 9, GOLD),
    ]
    shines = [bauble(d, *b) for b in baubles]

    gift(img, 66, 368, 44, 30, RED, GOLD)
    gift(img, 188, 362, 46, 36, BLUE, SILVER)
    gift(img, 112, 380, 30, 22, GOLD, RED)
    gift(img, 166, 384, 26, 18, (40, 140, 80), RED)

    star_center = (150, 46)
    star(img, *star_center, 25, 10.5)

    out = img.resize((W * OUT, H * OUT), Image.LANCZOS)
    out.save(ROOT / "rust" / "assets" / "christmas-tree.png", optimize=True)

    def table(name, doc, spots):
        rows = "\n".join(f"    ({x / W:.4f}, {y / H:.4f})," for x, y in spots)
        return f"/// {doc}\npub const {name}: [(f32, f32); {len(spots)}] = [\n{rows}\n];\n"

    (ROOT / "rust" / "src" / "christmas_lights.rs").write_text(
        "// Generated by tools/christmas_tree.py: positions in christmas-tree.png, from 0 to 1.\n"
        f"pub const STAR: (f32, f32) = ({star_center[0] / W:.4f}, {star_center[1] / H:.4f});\n"
        + table("BULBS", "Bulbs of the garland, lit by the app.", bulbs)
        + table("LIGHTS", "Shine of every bauble, where a sparkle twinkles.", shines),
        encoding="utf-8",
        newline="\n",
    )
    print(len(bulbs), "bulbs,", len(shines), "baubles")
    if len(sys.argv) > 1:
        preview = Image.new("RGBA", out.size, (18, 18, 20, 255))
        preview.alpha_composite(out)
        preview.save(sys.argv[1])


if __name__ == "__main__":
    main()
