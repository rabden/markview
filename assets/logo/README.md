# markview logo

**Peek**: a soft white page with a folded corner and two eyes, "viewing"
your document, on a frosted orange-to-blue gradient tile. It has no
letters, so it works as a symbol at any size.

| File | Use |
| --- | --- |
| `markview-logo.svg` | The app icon. Also copied to `packaging/linux/markview.svg`, which the .deb/.rpm/AppImage and the macOS DMG builds render |
| `png/` | Exports at 16, 24, 32, 48, 64, 128, 256, 512 and 1024 px |

Colors: tile `#ff8a3d` → `#f6a6a0` → `#9a8bfa` → `#7fa8ff` (bottom left to
top right), page `#ffffff` → `#d9cdee`, eyes `#2a1a78` → `#120a3d`.

Only the shadows are blurred. The tile, its rim light, the page and the eyes
are plain shapes on shared outlines, so nothing drifts apart when a renderer
rasterizes filters at a different resolution.

To change it, edit `make_logo.py` and run `python3 assets/logo/make_logo.py`
(needs `cairosvg`); it rewrites the SVG and `png/`. Then copy
`markview-logo.svg` over `packaging/linux/markview.svg`.
