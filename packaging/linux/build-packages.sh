#!/usr/bin/env bash
# Build .deb, .rpm and AppImage from an already built release binary.
#
#   cargo build --release -p markview
#   packaging/linux/build-packages.sh            # writes ./dist
#
# Needs: readelf, dpkg-deb, rpmbuild, rsvg-convert, and appimagetool (+ its
# type2 runtime) on PATH or next to this script. Set APPIMAGETOOL /
# APPIMAGE_RUNTIME to point elsewhere.
#
# Environment:
#   OUT             output folder (default ./dist)
#   MAX_GLIBC       fail if the binary needs a newer glibc than this (e.g. 2.35)
#   SKIP_APPIMAGE=1 build only the .deb and .rpm (otherwise a missing
#                   appimagetool or runtime is an error)
#   MAINTAINER      the .deb Maintainer field
#   HOMEPAGE        the project's web page, written into the .deb and .rpm
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
bin="${1:-$root/target/release/markview}"
out="${OUT:-$root/dist}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/markview/Cargo.toml" | head -1)"
maintainer="${MAINTAINER:-markview <noreply@example.invalid>}"
homepage="${HOMEPAGE:-}"
host_arch="${TARGET_ARCH:-$(uname -m)}"
case "$host_arch" in
  x86_64|amd64)
    arch_deb=amd64
    arch_rpm=x86_64
    arch_appimage=x86_64
    ;;
  aarch64|arm64)
    arch_deb=arm64
    arch_rpm=aarch64
    arch_appimage=aarch64
    ;;
  *)
    echo "unsupported Linux architecture: $host_arch" >&2
    exit 1
    ;;
esac
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

[ -x "$bin" ] || { echo "no binary at $bin (cargo build --release -p markview)" >&2; exit 1; }

# The newest glibc symbol version the binary links against is the oldest
# glibc it runs on. The packages declare it, so a distro with an older glibc
# refuses to install them instead of installing an app that cannot start.
glibc_floor="$(readelf -V --wide "$bin" | grep -o 'GLIBC_[0-9]\+\.[0-9]\+' | sed 's/^GLIBC_//' | sort -uV | tail -1)"
[ -n "$glibc_floor" ] || { echo "could not read the glibc version $bin needs" >&2; exit 1; }
echo "binary needs glibc >= $glibc_floor"
if [ -n "${MAX_GLIBC:-}" ] && [ "$(printf '%s\n%s\n' "$glibc_floor" "$MAX_GLIBC" | sort -V | tail -1)" != "$MAX_GLIBC" ]; then
  echo "binary needs glibc $glibc_floor, newer than MAX_GLIBC=$MAX_GLIBC; build on an older distro" >&2
  exit 1
fi

icons=(48 64 128 256 512)
render_icons() { # $1 = dir that receives usr/share/icons/...
  for s in "${icons[@]}"; do
    d="$1/usr/share/icons/hicolor/${s}x${s}/apps"
    mkdir -p "$d"
    rsvg-convert -w "$s" -h "$s" "$here/markview.svg" -o "$d/markview.png"
  done
  mkdir -p "$1/usr/share/icons/hicolor/scalable/apps"
  cp "$here/markview.svg" "$1/usr/share/icons/hicolor/scalable/apps/markview.svg"
}

stage_tree() { # $1 = staging root
  install -Dm755 "$bin" "$1/usr/bin/markview"
  install -Dm644 "$here/markview.desktop" "$1/usr/share/applications/markview.desktop"
  sed "s/@VERSION@/$version/; s/@DATE@/$(date -u +%F)/" "$here/markview.metainfo.xml" \
    | install -Dm644 /dev/stdin "$1/usr/share/metainfo/markview.metainfo.xml"
  install -Dm644 "$root/README.md" "$1/usr/share/doc/markview/README.md"
  install -Dm644 "$root/THIRD_PARTY_NOTICES.md" "$1/usr/share/doc/markview/THIRD_PARTY_NOTICES.md"
  if [ -n "${SPELL_MODEL_DIR:-}" ] && [ -d "$SPELL_MODEL_DIR" ]; then
    install -Dm644 "$SPELL_MODEL_DIR/onnx/model_quantized.onnx" "$1/usr/share/markview/models/electra-spell/model_quantized.onnx"
    install -Dm644 "$SPELL_MODEL_DIR/vocab.txt" "$1/usr/share/markview/models/electra-spell/vocab.txt"
    install -Dm644 "$SPELL_MODEL_DIR/en_freq_82k.txt" "$1/usr/share/markview/models/electra-spell/en_freq_82k.txt"
    if [ -f "$SPELL_MODEL_DIR/en_bigram_243k.txt" ]; then
      install -Dm644 "$SPELL_MODEL_DIR/en_bigram_243k.txt" "$1/usr/share/markview/models/electra-spell/en_bigram_243k.txt"
    fi
  fi
  if [ -n "${ORT_LIB_PATH:-}" ] && [ -f "$ORT_LIB_PATH" ]; then
    local ort_base
    ort_base="$(basename "$ORT_LIB_PATH")"
    install -Dm755 "$ORT_LIB_PATH" "$1/usr/lib64/markview/$ort_base"
    if [ "$ort_base" != "libonnxruntime.so" ]; then
      ln -sf "$ort_base" "$1/usr/lib64/markview/libonnxruntime.so"
    fi
  fi
  render_icons "$1"
}

refresh_caches='command -v update-desktop-database >/dev/null && update-desktop-database -q /usr/share/applications || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true'

# ---- .deb -------------------------------------------------------------
deb="$work/deb"
stage_tree "$deb"
mkdir -p "$deb/DEBIAN"
size_kb=$(du -sk "$deb/usr" | cut -f1)
{
  echo "Package: markview"
  echo "Version: $version"
  echo "Section: text"
  echo "Priority: optional"
  echo "Architecture: $arch_deb"
  echo "Installed-Size: $size_kb"
  # libxcb and libxkbcommon(-x11) are linked; Wayland and Vulkan are opened
  # at run time, so they are listed by hand.
  echo "Depends: libc6 (>= $glibc_floor), libgcc-s1, libfontconfig1, libfreetype6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libxcb1, libvulkan1"
  # gio (libglib2.0-bin) moves deleted files to the Trash.
  echo "Recommends: mesa-vulkan-drivers, libglib2.0-bin"
  echo "Maintainer: $maintainer"
  [ -z "$homepage" ] || echo "Homepage: $homepage"
  echo "Description: Quick Markdown viewer and Notion-style editor"
  echo " Opens Markdown files in a read-only preview and switches to a block editor"
  echo " with Ctrl+E. Renders tables, math, Mermaid diagrams and image grids."
} > "$deb/DEBIAN/control"
for script in postinst postrm; do
  printf '#!/bin/sh\nset -e\n%s\nexit 0\n' "$refresh_caches" > "$deb/DEBIAN/$script"
  chmod 755 "$deb/DEBIAN/$script"
done
dpkg-deb --root-owner-group --build "$deb" "$out/markview_${version}_${arch_deb}.deb" >/dev/null
echo "built $out/markview_${version}_${arch_deb}.deb"

# ---- .rpm -------------------------------------------------------------
rpmroot="$work/rpm"
mkdir -p "$rpmroot"/{BUILD,RPMS,SOURCES,SPECS,SRPMS,stage}
stage_tree "$rpmroot/stage"
cat > "$rpmroot/SPECS/markview.spec" <<EOF
%global debug_package %{nil}
%global _build_id_links none
%define __strip /bin/true
AutoReqProv: no
Name:      markview
Version:   $version
Release:   1
Summary:   Quick Markdown viewer and Notion-style editor
License:   MIT
$( [ -z "$homepage" ] || echo "URL:       $homepage" )
Requires:  glibc >= $glibc_floor, libgcc, libstdc++, fontconfig, freetype, libxkbcommon, libxkbcommon-x11, libwayland-client, libxcb, vulkan-loader
Recommends: mesa-vulkan-drivers
# gio, which moves deleted files to the Trash.
Recommends: glib2

%description
Opens Markdown files in a read-only preview and switches to a block editor
with Ctrl+E. Renders tables, math, Mermaid diagrams and image grids.

%install
cp -a $rpmroot/stage/usr %{buildroot}/usr

%files
/usr/bin/markview
/usr/share/applications/markview.desktop
/usr/share/metainfo/markview.metainfo.xml
/usr/share/icons/hicolor/*/apps/markview.*
/usr/share/doc/markview
$( [ -n "${SPELL_MODEL_DIR:-}" ] && [ -d "${SPELL_MODEL_DIR:-}" ] && echo "/usr/share/markview" )
$( [ -n "${ORT_LIB_PATH:-}" ] && [ -f "${ORT_LIB_PATH:-}" ] && echo "/usr/lib64/markview" )

%post
update-desktop-database -q /usr/share/applications 2>/dev/null || :
gtk-update-icon-cache -q -t /usr/share/icons/hicolor 2>/dev/null || :

%postun
update-desktop-database -q /usr/share/applications 2>/dev/null || :
gtk-update-icon-cache -q -t /usr/share/icons/hicolor 2>/dev/null || :

%changelog
* $(LC_ALL=C date -u '+%a %b %d %Y') markview - $version-1
- Built by packaging/linux/build-packages.sh
EOF
rpmbuild -bb --define "_topdir $rpmroot" --target "$arch_rpm" "$rpmroot/SPECS/markview.spec" >/dev/null
cp "$rpmroot"/RPMS/"$arch_rpm"/markview-"$version"-1."$arch_rpm".rpm "$out/"
echo "built $out/markview-$version-1.$arch_rpm.rpm"

# ---- AppImage ---------------------------------------------------------
if [ "${SKIP_APPIMAGE:-}" = 1 ]; then
  echo "skipping AppImage (SKIP_APPIMAGE=1)"
  exit 0
fi
tool="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
[ -n "$tool" ] || tool="$here/appimagetool"
runtime="${APPIMAGE_RUNTIME:-$here/runtime-$arch_appimage}"
if [ ! -x "$tool" ] || [ ! -f "$runtime" ]; then
  echo "appimagetool ($tool) or runtime ($runtime) not found; set SKIP_APPIMAGE=1 to build without the AppImage" >&2
  exit 1
fi
app="$work/markview.AppDir"
stage_tree "$app"
cp "$here/markview.desktop" "$app/markview.desktop"
cp "$app/usr/share/icons/hicolor/512x512/apps/markview.png" "$app/markview.png"
ln -s usr/share/icons/hicolor/512x512/apps/markview.png "$app/.DirIcon"
cat > "$app/AppRun" <<'EOF'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
if [ -f "$here/usr/lib64/markview/libonnxruntime.so" ] && [ -z "${ORT_DYLIB_PATH:-}" ]; then
  export ORT_DYLIB_PATH="$here/usr/lib64/markview/libonnxruntime.so"
fi
exec "$here/usr/bin/markview" "$@"
EOF
chmod 755 "$app/AppRun"
# The AppImage bundles no libraries, so it runs on distros with glibc >= the
# floor printed above, like the packages.
ARCH="$arch_appimage" APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream --runtime-file "$runtime" \
  "$app" "$out/markview-$version-$arch_appimage.AppImage" >/dev/null
echo "built $out/markview-$version-$arch_appimage.AppImage"
