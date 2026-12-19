# Packaging

- Linux: `cargo build --release -p markview && bash packaging/linux/build-packages.sh`
  writes `.deb`, `.rpm` and `.AppImage` to `dist/`. The AppImage step needs
  `appimagetool` and `runtime-x86_64` from github.com/AppImage next to the
  script (or `SKIP_APPIMAGE=1` to leave it out; otherwise their absence is an
  error). The packages declare the glibc the binary needs, read from the
  binary; build on the oldest distro you want to support (releases use
  Ubuntu 22.04, glibc 2.35) and set `MAX_GLIBC=2.35` to fail if a newer
  build slips in. `MAINTAINER` and `HOMEPAGE` fill the package metadata.
- macOS: `bash packaging/macos/build-dmg.sh` on a Mac (cannot be cross-built
  from Linux). `TARGET=x86_64-apple-darwin` builds the Intel DMG on an Apple
  Silicon Mac. The app is unsigned (ad hoc): on macOS 15+ users open it once,
  then allow it in System Settings > Privacy & Security > Open Anyway.
- `.github/workflows/release.yml`, once the project has a GitHub repo: tests,
  then builds both Mac DMGs and the Linux packages; a `v*` tag must match the
  version in `crates/markview/Cargo.toml` and produces a draft GitHub Release
  with `SHA256SUMS`. Fill in `APPIMAGETOOL_SHA256` and
  `APPIMAGE_RUNTIME_SHA256` there from the sums its first run prints.
- Source zip: `tools/make-zip.sh` (`SLIM=1` leaves out the screenshot
  tool's 15 MB of wallpapers).
