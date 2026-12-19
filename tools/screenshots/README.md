# Screenshots

`python3 shots.py [NN ...]` launches the release build under Xvfb at 2x scale
(`GPUI_X11_SCALE_FACTOR=2`) with a demo profile, captures each screen and wraps
it with `compose.py` in a macOS 27 "Golden Gate" desktop (wallpaper in
`assets/`) with a caption above the window. Output names are fixed
(`NN-name.png`), so a re-run replaces the old image of the same screen.

Needs: Xvfb, xdotool, ImageMagick (`import`), Python 3 with Pillow, and
Mesa's lavapipe (`mesa-vulkan-drivers`). Paths at the top of `drive.py`
(`DEMO`, `BIN`) and `compose.py` (`MV_FONTS`, assets) point at the cloud
layout used when this was written; `demo/docs` is the demo library.
