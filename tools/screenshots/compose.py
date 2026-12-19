#!/usr/bin/env python3
"""Put raw markview captures into a macOS desktop scene with a caption.

    compose.py OUT.png "Caption" shot.png[=Label] [shot2.png[=Label2]] [--dark] [--title "x.md"]

One shot fills the stage; two or three go side by side, each with a small label
above its window. The scene is the macOS 27 "Golden Gate" wallpaper (light or
dark), a menu bar, a pill caption, and each capture inside a rounded window
with a title strip and traffic lights. Re-running with the same OUT replaces
the old image, which is how screenshots are kept current.
"""
import argparse
import datetime
import os
import sys

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
FONTS = os.environ.get(
    "MV_FONTS", "/home/user/work/markview/crates/markview-markdown/assets/fonts/reading"
)
W, H = 2560, 1600
MENU_H = 48
TITLE_H = 56
RADIUS = 26


def font(weight, size):
    name = {"regular": "Inter-Regular.ttf", "semibold": "Inter-SemiBold.ttf", "bold": "Inter-Bold.ttf"}[weight]
    return ImageFont.truetype(os.path.join(FONTS, name), size)


def rounded_mask(w, h, r, scale=4):
    big = Image.new("L", (w * scale, h * scale), 0)
    ImageDraw.Draw(big).rounded_rectangle((0, 0, w * scale - 1, h * scale - 1), r * scale, fill=255)
    return big.resize((w, h), Image.LANCZOS)


def disc(d, color, scale=6):
    big = Image.new("RGBA", (d * scale, d * scale), (0, 0, 0, 0))
    ImageDraw.Draw(big).ellipse((0, 0, d * scale - 1, d * scale - 1), fill=color)
    return big.resize((d, d), Image.LANCZOS)


DESKTOP = os.path.join(HERE, "assets", "desktop-dark.png")   # a real macOS 27 desktop: menu bar, Dock, wallpaper
DESKTOP_DOCK_TOP = 1540      # top edge of the Dock pill in assets/desktop-dark.png


def wallpaper(dark):
    img = Image.open(os.path.join(HERE, "assets", "gg-dark.png" if dark else "gg.png")).convert("RGB")
    scale = max(W / img.width, H / img.height)
    img = img.resize((round(img.width * scale), round(img.height * scale)), Image.LANCZOS)
    left, top = (img.width - W) // 2, (img.height - H) // 2
    return img.crop((left, top, left + W, top + H))


def frosted(base, box, tint, alpha, blur=24):
    """Blur the wallpaper under `box` and lay a tint over it (a vibrancy look)."""
    region = base.crop(box).filter(ImageFilter.GaussianBlur(blur))
    layer = Image.new("RGB", region.size, tint)
    return Image.blend(region, layer, alpha)


def menu_bar(canvas, dark):
    tint, fg = ((24, 22, 26), (245, 245, 245)) if dark else ((248, 246, 242), (28, 28, 30))
    canvas.paste(frosted(canvas, (0, 0, W, MENU_H), tint, 0.42 if dark else 0.38), (0, 0))
    d = ImageDraw.Draw(canvas)
    y = (MENU_H - 28) // 2 - 1
    x = 36
    d.text((x, y), "markview", font=font("bold", 26), fill=fg)
    x += d.textlength("markview", font=font("bold", 26)) + 38
    for item in ("File", "Edit", "View", "Window", "Help"):
        d.text((x, y), item, font=font("regular", 26), fill=fg)
        x += d.textlength(item, font=font("regular", 26)) + 38
    now = datetime.datetime(2026, 11, 1, 9, 41)
    stamp = now.strftime("%a %b %-d   %-I:%M %p")
    f = font("regular", 26)
    d.text((W - 36 - d.textlength(stamp, font=f), y), stamp, font=f, fill=fg)


DOCK_ICON = 112
DOCK_GAP = 22
DOCK_PAD = 22
DOCK_RESERVE = 250     # space kept free under the windows for the Dock


def squircle(size, top, bottom):
    """A rounded-square app icon with a vertical gradient, drawn at 4x."""
    big = size * 4
    grad = Image.new("RGB", (1, big))
    for y in range(big):
        t = y / (big - 1)
        grad.putpixel((0, y), tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3)))
    grad = grad.resize((big, big))
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, big - 1, big - 1), int(big * 0.225), fill=255)
    icon = grad.convert("RGBA")
    icon.putalpha(mask)
    return icon


def glyph_icon(kind, size):
    """Generic, original glyphs on coloured tiles (stand-ins for a Dock's apps)."""
    big = size * 4
    palette = {
        "compass": ((92, 190, 255), (16, 102, 235)),
        "bubble": ((110, 224, 120), (28, 168, 64)),
        "photos": ((255, 255, 255), (238, 238, 240)),
        "music": ((255, 120, 150), (240, 52, 90)),
        "calendar": ((255, 255, 255), (244, 244, 246)),
        "notes": ((255, 226, 110), (250, 196, 36)),
        "gear": ((190, 192, 200), (120, 124, 136)),
        "mail": ((96, 188, 255), (30, 120, 240)),
        "folder": ((120, 200, 255), (52, 150, 235)),
        "bin": ((214, 218, 226), (150, 156, 170)),
    }
    top, bottom = palette[kind]
    icon = squircle(size, top, bottom)
    d = ImageDraw.Draw(icon)
    c = big // 2
    w = (255, 255, 255, 255)
    if kind == "compass":
        d.ellipse((c - 150 * size // 112, c - 150 * size // 112, c + 150 * size // 112, c + 150 * size // 112), outline=w, width=big // 30)
        k = big / 448
        d.polygon([(c + 90 * k, c - 90 * k), (c + 22 * k, c + 22 * k), (c - 22 * k, c - 22 * k)], fill=(255, 90, 80, 255))
        d.polygon([(c - 90 * k, c + 90 * k), (c - 22 * k, c - 22 * k), (c + 22 * k, c + 22 * k)], fill=w)
    elif kind == "bubble":
        k = big / 448
        d.ellipse((c - 150 * k, c - 120 * k, c + 150 * k, c + 100 * k), fill=w)
        d.polygon([(c - 90 * k, c + 70 * k), (c - 140 * k, c + 150 * k), (c - 20 * k, c + 95 * k)], fill=w)
    elif kind == "photos":
        k = big / 448
        for i, col in enumerate(((255, 99, 71), (255, 193, 7), (76, 175, 80), (33, 150, 243), (171, 71, 188), (255, 112, 67))):
            import math
            a = math.radians(i * 60)
            x, y = c + math.cos(a) * 62 * k, c + math.sin(a) * 62 * k
            d.ellipse((x - 62 * k, y - 62 * k, x + 62 * k, y + 62 * k), fill=col + (150,))
    elif kind == "music":
        k = big / 448
        d.ellipse((c - 90 * k, c + 30 * k, c - 10 * k, c + 100 * k), fill=w)
        d.rectangle((c - 22 * k, c - 110 * k, c - 2 * k, c + 70 * k), fill=w)
        d.polygon([(c - 22 * k, c - 110 * k), (c + 100 * k, c - 70 * k), (c + 100 * k, c - 30 * k), (c - 22 * k, c - 70 * k)], fill=w)
    elif kind == "calendar":
        k = big / 448
        d.rectangle((0, 0, big, int(110 * k)), fill=(240, 70, 60, 255))
        f = ImageFont.truetype(os.path.join(FONTS, "Inter-Bold.ttf"), int(190 * k))
        tw = d.textlength("1", font=f)
        d.text((c - tw / 2, c - 40 * k), "1", font=f, fill=(40, 40, 44, 255))
        # the top strip was drawn square; re-round the corners
        mask = Image.new("L", (big, big), 0)
        ImageDraw.Draw(mask).rounded_rectangle((0, 0, big - 1, big - 1), int(big * 0.225), fill=255)
        icon.putalpha(mask)
    elif kind == "notes":
        k = big / 448
        for i in range(4):
            y = c - 100 * k + i * 62 * k
            d.rounded_rectangle((c - 130 * k, y, c + 130 * k, y + 22 * k), 11 * k, fill=(255, 255, 255, 230))
    elif kind == "gear":
        import math
        k = big / 448
        for i in range(8):
            a = math.radians(i * 45)
            x, y = c + math.cos(a) * 128 * k, c + math.sin(a) * 128 * k
            d.ellipse((x - 34 * k, y - 34 * k, x + 34 * k, y + 34 * k), fill=w)
        d.ellipse((c - 118 * k, c - 118 * k, c + 118 * k, c + 118 * k), fill=w)
        d.ellipse((c - 52 * k, c - 52 * k, c + 52 * k, c + 52 * k), fill=(150, 154, 166, 255))
    elif kind == "mail":
        k = big / 448
        d.rounded_rectangle((c - 150 * k, c - 100 * k, c + 150 * k, c + 100 * k), 26 * k, fill=w)
        d.line([(c - 150 * k, c - 90 * k), (c, c + 20 * k), (c + 150 * k, c - 90 * k)], fill=(30, 120, 240, 255), width=int(18 * k))
    elif kind == "folder":
        k = big / 448
        d.rounded_rectangle((c - 150 * k, c - 90 * k, c + 150 * k, c + 110 * k), 30 * k, fill=w)
        d.rounded_rectangle((c - 150 * k, c - 120 * k, c - 20 * k, c - 60 * k), 24 * k, fill=w)
    elif kind == "bin":
        k = big / 448
        d.rounded_rectangle((c - 78 * k, c - 50 * k, c + 78 * k, c + 118 * k), 22 * k, fill=(255, 255, 255, 235))
        d.rounded_rectangle((c - 104 * k, c - 96 * k, c + 104 * k, c - 62 * k), 12 * k, fill=(255, 255, 255, 235))
        d.rounded_rectangle((c - 30 * k, c - 122 * k, c + 30 * k, c - 96 * k), 10 * k, fill=(255, 255, 255, 235))
        for dx in (-34, 0, 34):
            d.line([(c + dx * k, c - 20 * k), (c + dx * k, c + 88 * k)], fill=(150, 156, 170, 255), width=int(12 * k))
    return icon.resize((size, size), Image.LANCZOS)


def dock(canvas, dark):
    """A frosted Dock along the bottom edge: generic app tiles, markview open, a divider and a bin."""
    tiles = [glyph_icon(k, DOCK_ICON) for k in ("folder", "compass", "bubble", "mail", "photos", "calendar", "notes", "music")]
    mv = Image.open(os.path.join(HERE, "assets", "markview-icon.png")).convert("RGBA").resize((DOCK_ICON, DOCK_ICON), Image.LANCZOS)
    tail = [glyph_icon("gear", DOCK_ICON)]
    bin_icon = glyph_icon("bin", DOCK_ICON)
    items = tiles + [mv] + tail
    n = len(items) + 1
    div = 2 * DOCK_GAP
    width = DOCK_PAD * 2 + n * DOCK_ICON + (n - 1) * DOCK_GAP + div
    height = DOCK_ICON + DOCK_PAD * 2
    x0 = (W - width) // 2
    y0 = H - height - 22
    box = (x0, y0, x0 + width, y0 + height)
    tint, alpha = ((28, 26, 32), 0.40) if dark else ((250, 248, 244), 0.40)
    region = frosted(canvas, box, tint, alpha, blur=30)
    mask = rounded_mask(width, height, 52)
    # soft shadow, then the bar
    sh = Image.new("L", (width + 160, height + 160), 0)
    sh.paste(mask, (80, 90))
    sh = sh.filter(ImageFilter.GaussianBlur(26)).point(lambda v: int(v * 0.35))
    canvas.paste(Image.new("RGB", sh.size, (0, 0, 0)), (x0 - 80, y0 - 80), sh)
    canvas.paste(region, (x0, y0), mask)
    edge = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    ImageDraw.Draw(edge).rounded_rectangle((0, 0, width - 1, height - 1), 52, outline=(255, 255, 255, 90), width=2)
    canvas.paste(edge, (x0, y0), edge)
    x = x0 + DOCK_PAD
    for i, icon in enumerate(items):
        iy = y0 + DOCK_PAD
        canvas.paste(icon, (x, iy), icon)
        if icon is mv:  # running indicator
            dot = disc(10, (235, 235, 235, 255) if dark else (60, 60, 62, 255))
            canvas.paste(dot, (x + DOCK_ICON // 2 - 5, y0 + height - 17), dot)
        x += DOCK_ICON + DOCK_GAP
    # divider, then the bin
    lx = x - DOCK_GAP + div // 2
    ImageDraw.Draw(canvas, "RGBA").line((lx, y0 + 20, lx, y0 + height - 20), fill=(255, 255, 255, 110) if dark else (0, 0, 0, 60), width=2)
    x += div - DOCK_GAP
    canvas.paste(bin_icon, (x, y0 + DOCK_PAD), bin_icon)


def pill(canvas, text, center_x, top, size, dark, weight="semibold"):
    f = font(weight, size)
    d = ImageDraw.Draw(canvas)
    tw = d.textlength(text, font=f)
    padx, pady = int(size * 0.8), int(size * 0.42)
    w, h = int(tw + padx * 2), int(size * 1.25 + pady * 2)
    x0 = int(center_x - w / 2)
    box = (x0, top, x0 + w, top + h)
    region = frosted(canvas, box, (14, 14, 18) if True else (255, 255, 255), 0.46)
    mask = rounded_mask(w, h, h // 2)
    canvas.paste(region, (x0, top), mask)
    border = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    ImageDraw.Draw(border).rounded_rectangle((0, 0, w - 1, h - 1), h // 2, outline=(255, 255, 255, 56), width=2)
    canvas.paste(border, (x0, top), border)
    ImageDraw.Draw(canvas).text((x0 + padx, top + pady - 1), text, font=f, fill=(255, 255, 255))
    return h


def window(shot, title, scale):
    """The capture inside a rounded window with a title strip and traffic lights."""
    sw, sh = shot.size
    ww, hh = round(sw * scale), round(sh * scale)
    body = shot.convert("RGB").resize((ww, hh), Image.LANCZOS) if scale != 1 else shot.convert("RGB")
    # The title strip takes the colour of the app's own top-left pixel row.
    px = body.getpixel((min(6, ww - 1), 2))
    dark = sum(px) / 3 < 110
    strip = Image.new("RGB", (ww, TITLE_H), px)
    line = (255, 255, 255, 22) if dark else (0, 0, 0, 22)
    sd = ImageDraw.Draw(strip, "RGBA")
    sd.line((0, TITLE_H - 1, ww, TITLE_H - 1), fill=line, width=1)
    for i, color in enumerate(((255, 95, 87), (254, 188, 46), (40, 200, 64))):
        strip.paste(disc(22, color + (255,)), (26 + i * 36, (TITLE_H - 22) // 2), disc(22, (255, 255, 255, 255)))
    f = font("semibold", 22)
    tcol = (235, 235, 235) if dark else (60, 60, 62)
    tw = sd.textlength(title, font=f)
    sd.text(((ww - tw) / 2, (TITLE_H - 28) / 2 - 1), title, font=f, fill=tcol)
    full = Image.new("RGB", (ww, TITLE_H + hh))
    full.paste(strip, (0, 0))
    full.paste(body, (0, TITLE_H))
    return full, dark


def place(canvas, win, x, y, dark_app):
    w, h = win.size
    mask = rounded_mask(w, h, RADIUS)
    shadow = Image.new("L", (w + 240, h + 240), 0)
    shadow.paste(mask, (120, 120 + 28))
    shadow = shadow.filter(ImageFilter.GaussianBlur(44)).point(lambda v: int(v * 0.55))
    black = Image.new("RGB", shadow.size, (0, 0, 0))
    canvas.paste(black, (x - 120, y - 120), shadow)
    canvas.paste(win, (x, y), mask)
    edge = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    ImageDraw.Draw(edge).rounded_rectangle(
        (0, 0, w - 1, h - 1), RADIUS, outline=(255, 255, 255, 70 if dark_app else 120), width=2
    )
    canvas.paste(edge, (x, y), edge)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("caption")
    ap.add_argument("shots", nargs="+")
    ap.add_argument("--dark", action="store_true", help="dark wallpaper and menu bar")
    ap.add_argument("--title", default="markview")
    a = ap.parse_args()

    entries = []
    for spec in a.shots:
        path, _, label = spec.partition("=")
        entries.append((Image.open(path), label))

    global W, H, MENU_H, DOCK_RESERVE
    if os.path.exists(DESKTOP):
        canvas = Image.open(DESKTOP).convert("RGB")
        W, H = canvas.size
        MENU_H = 50
        DOCK_RESERVE = H - DESKTOP_DOCK_TOP + 64   # keeps 64 px clear above the Dock
    else:
        canvas = wallpaper(a.dark)
        menu_bar(canvas, a.dark)
        dock(canvas, a.dark)
    cap_h = pill(canvas, a.caption, W // 2, MENU_H + 16, 36, a.dark)

    top = MENU_H + 16 + cap_h + 22
    n = len(entries)
    gap = 56
    side = 90
    label_h = 66 if any(l for _, l in entries) else 0
    avail_w = (W - 2 * side - gap * (n - 1)) / n
    avail_h = H - top - DOCK_RESERVE - label_h
    scales = [min(1.0, avail_w / s.width, avail_h / (s.height + TITLE_H)) for s, _ in entries]
    wins = [window(s, a.title, sc) for (s, _), sc in zip(entries, scales)]
    total = sum(w.width for w, _ in wins) + gap * (n - 1)
    x = (W - total) // 2
    tallest = max(w.height for w, _ in wins)
    y0 = top + label_h + max(0, (avail_h + TITLE_H - tallest) // 3)
    for (win, dark_app), (_, label) in zip(wins, entries):
        if label:
            pill(canvas, label, x + win.width // 2, y0 - label_h + 4, 28, a.dark, "semibold")
        place(canvas, win, x, y0, dark_app)
        x += win.width + gap
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    canvas.save(a.out, optimize=True)
    print("wrote", a.out, canvas.size)


if __name__ == "__main__":
    sys.exit(main())
