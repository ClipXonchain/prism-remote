#!/usr/bin/env bash
# Assembles the website into $1 (default: _site): pages + images from docs/assets + icons.
set -euo pipefail
OUT="${1:-_site}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
rm -rf "$OUT"
mkdir -p "$OUT/assets"
cp "$ROOT"/site/*.html "$ROOT"/site/*.css "$ROOT"/site/*.js "$ROOT"/site/robots.txt "$ROOT"/site/sitemap.xml "$OUT/"
cp "$ROOT"/docs/assets/*.png "$OUT/assets/"
cp "$ROOT/app/icons/128x128@2x.png" "$OUT/assets/icon.png"
cp "$ROOT/app/icons/32x32.png" "$OUT/assets/favicon.png"
cp "$ROOT/app/icons/128x128@2x.png" "$OUT/assets/icon-180.png"
touch "$OUT/.nojekyll"
echo "built $OUT"
