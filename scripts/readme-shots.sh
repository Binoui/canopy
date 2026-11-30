#!/bin/sh
# Retakes the README's pictures and its short film from the made-up sites in tests/readme_site.
# Needs Xvfb, xdotool and ffmpeg. Writes docs/assets/shots/.
set -eu
cd "$(dirname "$0")/.."
mkdir -p .cache/tmp
export TMPDIR="$PWD/.cache/tmp"
raw=.cache/readme-shots/raw
out=docs/assets/shots
rm -rf "$raw"
mkdir -p "$raw" "$out"
CANOPY_README_SHOTS="$PWD/$raw" \
  .claude/skills/verify-canopy/scripts/check.sh "$PWD" readme_shots

# Chrome pictures keep the full tab row and the complete open menu.
crop() {
  for theme in dark light; do
    ffmpeg -hide_banner -loglevel error -y -i "$raw/$1-$theme.png" \
      -vf "crop=${4:-640}:${5:-500}:$2:$3" -c:v libwebp -lossless 1 "$out/$1-$theme.webp"
  done
}
crop card 0 0 1240 700
crop files 0 0 1240 700
crop column 0 0 1240 700
# The map and History keep their whole panel; the filmstrip drops the tab row for the same height as the strip pictures.
crop forest 0 0 1240 800
crop history 0 0 1240 800
crop switcher 0 100 1240 700
crop palette 300 50
crop start 300 100

ffmpeg -hide_banner -loglevel error -y -framerate 12 -i "$raw/fork/%04d.png" \
  -vf "scale=1000:-1:flags=lanczos" -c:v libwebp_anim -q:v 75 -compression_level 6 -loop 0 \
  "$out/fork.webp"
ls -l "$out"
