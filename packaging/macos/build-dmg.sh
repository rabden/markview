#!/usr/bin/env bash
# Build markview.app and a .dmg. Must run on a Mac (GPUI needs Metal and the
# macOS SDK, so this cannot be cross-built from Linux).
#
#   packaging/macos/build-dmg.sh          # native arch -> dist/markview-<ver>-<arch>.dmg
#   TARGET=x86_64-apple-darwin packaging/macos/build-dmg.sh   # Intel, from an Apple Silicon Mac
#
# Needs: Xcode command line tools, Rust (plus `rustup target add $TARGET` when
# cross-building), and librsvg (`brew install librsvg`) for the icon.
#
# The app is only ad-hoc signed, not notarized. On macOS 15 and later the old
# right-click > Open trick no longer works: open it once, then go to System
# Settings > Privacy & Security and click "Open Anyway" (or run
# `xattr -dr com.apple.quarantine /Applications/markview.app`). Notarizing
# needs a paid Apple Developer ID.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/markview/Cargo.toml" | head -1)"
target="${TARGET:-}"
if [ -n "$target" ]; then arch="${target%%-*}"; else arch="$(uname -m)"; fi
[ "$arch" = arm64 ] && arch=aarch64
target_dir="${CARGO_TARGET_DIR:-$root/target}"
out="${OUT:-$root/dist}"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

cd "$root"
cargo build --release --locked -p markview ${target:+--target "$target"}

app="$work/markview.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target_dir/${target:+$target/}release/markview" "$app/Contents/MacOS/markview"

iconset="$work/markview.iconset"; mkdir -p "$iconset"
for s in 16 32 64 128 256 512; do
  rsvg-convert -w "$s" -h "$s" "$root/packaging/linux/markview.svg" -o "$iconset/icon_${s}x${s}.png"
  rsvg-convert -w "$((s * 2))" -h "$((s * 2))" "$root/packaging/linux/markview.svg" -o "$iconset/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/markview.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>markview</string>
  <key>CFBundleDisplayName</key><string>markview</string>
  <key>CFBundleIdentifier</key><string>dev.markview.app</string>
  <key>CFBundleExecutable</key><string>markview</string>
  <key>CFBundleIconFile</key><string>markview</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDocumentTypes</key><array><dict>
    <key>CFBundleTypeName</key><string>Markdown</string>
    <key>CFBundleTypeRole</key><string>Editor</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key><array><string>net.daringfireball.markdown</string></array>
    <key>CFBundleTypeExtensions</key><array><string>md</string><string>markdown</string></array>
  </dict></array>
</dict></plist>
PLIST

# Ad-hoc sign so Apple Silicon will run it after the Gatekeeper prompt.
codesign --force --deep --sign - "$app"

stage="$work/dmg"; mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -volname "markview" -srcfolder "$stage" -ov -format UDZO \
  "$out/markview-$version-$arch.dmg"
echo "built $out/markview-$version-$arch.dmg"
