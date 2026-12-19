"""markview icon: Peek (white page with eyes) on the Prism gradient tile.

Every visible shape is drawn without filters, so the tile, its rim light and
the page line up exactly at any size; only the soft shadows are blurred, and
they sit behind what they shade."""
import os, sys, cairosvg

TILE = 'x="32" y="32" width="448" height="448" rx="100"'
X0, Y0, X1, Y1, R, F = 148, 104, 364, 404, 46, 74   # page box, corner radius, fold


def page_path():
    return (f'M{X0+R} {Y0}H{X1-F}L{X1} {Y0+F}V{Y1-R}a{R} {R} 0 0 1 -{R} {R}'
            f'H{X0+R}a{R} {R} 0 0 1 -{R} -{R}V{Y0+R}a{R} {R} 0 0 1 {R} -{R}Z')


def fold_path(r=22):
    return f'M{X1-F} {Y0}V{Y0+F-r}a{r} {r} 0 0 0 {r} {r}H{X1}Z'


def icon():
    page = page_path()
    defs = f'''
<linearGradient id="tile" x1="0" y1="1" x2="1" y2="0">
  <stop offset="0" stop-color="#ff8a3d"/><stop offset="0.45" stop-color="#f6a6a0"/>
  <stop offset="0.75" stop-color="#9a8bfa"/><stop offset="1" stop-color="#7fa8ff"/></linearGradient>
<radialGradient id="glow" cx="0.3" cy="0.15" r="0.8">
  <stop offset="0" stop-color="#ffffff" stop-opacity="0.45"/><stop offset="1" stop-color="#ffffff" stop-opacity="0"/></radialGradient>
<linearGradient id="rim" x1="0" y1="0" x2="0" y2="1">
  <stop offset="0" stop-color="#ffffff" stop-opacity="0.7"/><stop offset="0.35" stop-color="#ffffff" stop-opacity="0.08"/>
  <stop offset="0.8" stop-color="#ffffff" stop-opacity="0.04"/><stop offset="1" stop-color="#ffffff" stop-opacity="0.25"/></linearGradient>
<clipPath id="tileclip"><rect {TILE}/></clipPath>
<radialGradient id="paper" cx="0.38" cy="0.28" r="0.85">
  <stop offset="0" stop-color="#ffffff"/><stop offset="0.55" stop-color="#f7f3fb"/><stop offset="1" stop-color="#d9cdee"/></radialGradient>
<linearGradient id="paperlow" x1="0" y1="0" x2="0" y2="1">
  <stop offset="0.6" stop-color="#b0709a" stop-opacity="0"/><stop offset="1" stop-color="#b0709a" stop-opacity="0.22"/></linearGradient>
<linearGradient id="fold" x1="0" y1="1" x2="1" y2="0">
  <stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#ddd3f3"/></linearGradient>
<linearGradient id="eye" x1="0" y1="0" x2="0" y2="1">
  <stop offset="0" stop-color="#2a1a78"/><stop offset="1" stop-color="#120a3d"/></linearGradient>
<filter id="soft" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="9"/></filter>
<filter id="softer" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="20"/></filter>'''
    b = []
    # tile: shadow behind, then fill, glow and rim light, all on the same outline
    b.append(f'<rect {TILE} fill="#3b1d5c" opacity="0.28" transform="translate(0 7)" filter="url(#soft)"/>')
    b.append(f'<rect {TILE} fill="url(#tile)"/>')
    b.append(f'<rect {TILE} fill="url(#glow)"/>')
    # stroke centred on the edge, clipped to the tile: only its inner half shows
    b.append(f'<rect {TILE} fill="none" stroke="url(#rim)" stroke-width="6" clip-path="url(#tileclip)"/>')
    # page: shadow, paper, a little shade low down, fold
    b.append(f'<path d="{page}" fill="#6a2f5c" opacity="0.32" transform="translate(0 14)" filter="url(#softer)"/>')
    b.append(f'<path d="{page}" fill="url(#paper)"/>')
    b.append(f'<path d="{page}" fill="url(#paperlow)"/>')
    b.append(f'<path d="{fold_path()}" fill="url(#fold)"/>')
    # eyes
    for cx in (222, 292):
        t = f'rotate(-10 {cx} 251)'
        b.append(f'<rect x="{cx-15}" y="214" width="30" height="74" rx="15" fill="url(#eye)" transform="{t}"/>')
        b.append(f'<ellipse cx="{cx-5}" cy="228" rx="5" ry="8" fill="#ffffff" fill-opacity="0.55" transform="{t}"/>')
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">'
            f'<title>markview</title><defs>{defs}</defs>\n' + "\n".join(b) + '\n</svg>\n')


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__))
    os.makedirs(f"{out}/png", exist_ok=True)
    s = icon()
    open(f"{out}/markview-logo.svg", "w").write(s)
    for px in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
        cairosvg.svg2png(bytestring=s.encode(), write_to=f"{out}/png/markview-logo-{px}.png", output_width=px, output_height=px)
