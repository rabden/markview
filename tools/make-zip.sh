#!/usr/bin/env bash
# Zip the source for sharing: the whole tree with TEST_RESULTS.txt, without
# build output, screenshots or leftovers from patching.
#
#   tools/make-zip.sh                 # writes dist/markview.zip
#   tools/make-zip.sh /path/out.zip
#
# SLIM=1 also leaves out the screenshot tool's wallpapers and demo documents
# (about 15 MB); tools/screenshots then needs them put back to run.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
name="$(basename "$root")"
out="${1:-$root/dist/markview.zip}"
case "$out" in /*) ;; *) out="$PWD/$out" ;; esac
mkdir -p "$(dirname "$out")"
rm -f "$out"

excludes=(
  "$name/target/*" "$name/dist/*" "$name/screenshots/*"
  "$name/packaging/linux/appimagetool" "$name/packaging/linux/runtime-x86_64"
  '*.orig' '*.rej' '*~' '*/__pycache__/*'
)
if [ "${SLIM:-}" = 1 ]; then
  excludes+=("$name/tools/screenshots/assets/*" "$name/tools/screenshots/demo/*")
fi

cd "$(dirname "$root")"
zip -qr "$out" "$name" -x "${excludes[@]}"
echo "wrote $out ($(du -h "$out" | cut -f1))"
