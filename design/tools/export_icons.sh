#!/usr/bin/env bash
# Rasterise the Molt Updater icons. Needs ImageMagick 7 (`magick`) built with librsvg.
# 16-32 px come from the hand-tuned small master, 48 px and up from the full icon.
# rsvg-convert would be used directly if installed; the output is the same renderer.
set -euo pipefail
cd "$(dirname "$0")/../brand"
mkdir -p png molt.iconset
render() { # svg size out
  local density
  density=$(python3 -c "import re,sys; vb=re.search(r'viewBox=\"[^\"]* ([0-9.]+) [0-9.]+\"', open('$1').read()).group(1); print(96*$2/float(vb))")
  magick -background none -density "$density" "$1" -resize "$2x$2" "PNG32:$3"
}
for s in 16 24 32; do render molt-icon-small.svg $s png/molt-icon-$s.png; done
for s in 48 64 128 256 512 1024; do render molt-icon.svg $s png/molt-icon-$s.png; done
# Windows .ico: 16, 24, 32, 48, 64, 128, 256, every entry PNG-compressed (Vista and later).
python3 ../tools/make_ico.py molt.ico png/molt-icon-{16,24,32,48,64,128,256}.png
# Linux symbolic and macOS menu-bar template images (black + alpha; 18 pt @1x/@2x).
render molt-symbolic.svg 18 png/MoltTemplate.png
render molt-symbolic.svg 36 png/MoltTemplate@2x.png
# macOS iconset. Build the .icns on a Mac with: iconutil -c icns molt.iconset
# (or on Linux with png2icns / icnsutil, neither of which is installed here).
cp png/molt-icon-16.png   molt.iconset/icon_16x16.png
cp png/molt-icon-32.png   molt.iconset/icon_16x16@2x.png
cp png/molt-icon-32.png   molt.iconset/icon_32x32.png
cp png/molt-icon-64.png   molt.iconset/icon_32x32@2x.png
cp png/molt-icon-128.png  molt.iconset/icon_128x128.png
cp png/molt-icon-256.png  molt.iconset/icon_128x128@2x.png
cp png/molt-icon-256.png  molt.iconset/icon_256x256.png
cp png/molt-icon-512.png  molt.iconset/icon_256x256@2x.png
cp png/molt-icon-512.png  molt.iconset/icon_512x512.png
cp png/molt-icon-1024.png molt.iconset/icon_512x512@2x.png
if command -v png2icns >/dev/null; then png2icns molt.icns png/molt-icon-{16,32,128,256,512,1024}.png
elif command -v icnsutil >/dev/null; then icnsutil compose molt.icns molt.iconset/*.png
else echo "No png2icns or icnsutil: molt.icns not built (run iconutil -c icns molt.iconset on macOS)."; fi
