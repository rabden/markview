#!/usr/bin/env bash
# Build the optional NeuroEdit-Apex v3 model pack for GitHub Releases:
#   dist/neuroedit-apex-v3.tar.gz
#   dist/neuroedit-apex-v3.tar.gz.sha256
#
# Upload both files to a GitHub Release tagged `models-neuroedit-apex-v3` on
# https://github.com/rabden/markview/releases so Markview users can download
# the AI grammar engine on demand from Settings -> Writing while keeping the
# main Markview installer tiny (0 MB bundled model).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"
src="${1:-${HOME}/.local/share/markview/models/neuroedit-apex}"
out="${OUT:-$root/dist}"
asset="neuroedit-apex-v3.tar.gz"

required=(
  "neuroedit_apex.onnx"
  "neuroedit_apex.onnx.data"
  "tokenizer.json"
  "config.json"
  "verb-form-vocab.txt"
  "en_freq_82k.txt"
)
optional=(
  "en_bigram_243k.txt"
)

for f in "${required[@]}"; do
  if [ ! -f "$src/$f" ]; then
    echo "error: missing required model file: $src/$f" >&2
    exit 1
  fi
done

mkdir -p "$out"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/neuroedit-apex"

for f in "${required[@]}"; do
  cp "$src/$f" "$stage/neuroedit-apex/$f"
done
for f in "${optional[@]}"; do
  if [ -f "$src/$f" ]; then
    cp "$src/$f" "$stage/neuroedit-apex/$f"
  fi
done

tar --format=ustar -C "$stage" -czf "$out/$asset" neuroedit-apex
(cd "$out" && sha256sum "$asset" > "${asset}.sha256")

echo "Built GitHub Release assets:"
ls -lh "$out/$asset" "$out/${asset}.sha256"
cat "$out/${asset}.sha256"
