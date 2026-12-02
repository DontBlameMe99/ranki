#!/usr/bin/env bash
# Renders the app icons every platform needs from assets/rai.svg.
#
# Needs ImageMagick (`magick`) and Comfortaa, the wordmark's font. The dev shell
# points fontconfig at Comfortaa; without it ImageMagick substitutes silently and
# the wordmark comes out in another face. The results are committed, so this
# only runs when the source drawing changes.
set -euo pipefail

cd "$(dirname "$0")/.."

if ! grep -qi 'Font: Comfortaa' <<<"$(magick -list font)"; then
  printf 'make-icons: Comfortaa is not installed, so the wordmark would render in a substitute font\n' >&2
  exit 1
fi

# Timestamps and text chunks would make identical pixels a different file.
png_chunks=(-define 'png:exclude-chunk=date,time')

svg=assets/rai.svg
out=assets/icons
res=android/app/src/main/res
# The drawing is a wordmark with wide margins around it, so each icon is built
# from the trimmed art. The adaptive foreground stays inside the 66dp circle an
# Android launcher is allowed to mask, which the desktop icons need not.
art_share=0.55
desktop_share=0.92

mkdir -p .tmp "$out"
master="$(mktemp -p .tmp icons.XXXXXX.png)"
trimmed="$(mktemp -p .tmp icons.XXXXXX.png)"
trap 'rm -f "$master" "$trimmed"' EXIT

magick -background none -density 384 "$svg" -resize 1024x1024 \
  -depth 8 "${png_chunks[@]}" "PNG32:$master"
magick "$master" -trim +repage "${png_chunks[@]}" "PNG32:$trimmed"

# Centered on a square canvas: `share` of the width, at `size` pixels a side.
compose() {
  local size=$1 share=$2 target=$3
  local width
  width=$(awk -v size="$size" -v share="$share" \
    'BEGIN { printf "%d", size * share }')
  magick "$trimmed" -resize "${width}x" -background none -gravity center \
    -extent "${size}x${size}" "${png_chunks[@]}" "PNG32:$target"
}

desktop="$(mktemp -p .tmp icons.XXXXXX.png)"
trap 'rm -f "$master" "$trimmed" "$desktop"' EXIT
compose 1024 "$desktop_share" "$desktop"

magick "$desktop" -resize 512x512 "${png_chunks[@]}" "PNG32:$out/ranki.png"
magick "$desktop" -define icon:auto-resize=256,128,64,48,32,24,16 \
  "$out/ranki.ico"

for density in mdpi:108 hdpi:162 xhdpi:216 xxhdpi:324 xxxhdpi:432; do
  name=${density%%:*}
  size=${density##*:}
  mkdir -p "$res/drawable-$name"
  compose "$size" "$art_share" "$res/drawable-$name/ic_launcher_foreground.png"
done

printf 'Wrote %s/ranki.png, %s/ranki.ico and the adaptive foreground layers\n' \
  "$out" "$out"
