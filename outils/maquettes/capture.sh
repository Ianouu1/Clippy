#!/usr/bin/env bash
# Capture chaque maquette en 1440x900 avec Edge headless -> outils/maquettes/png/<nom>.png
# Les vignettes viennent de outils/apercu/out/t*.jpg (voir apercu.sh).
set -e
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$here/png"
for f in "$here"/*.html; do
  n="$(basename "$f" .html)"
  "/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --disable-gpu --hide-scrollbars \
    --window-size=1440,900 --virtual-time-budget=1500 --allow-file-access-from-files \
    --screenshot="$(cygpath -m "$here/png/$n.png")" "file:///$(cygpath -m "$f")" 2>/dev/null
  echo "$here/png/$n.png"
done
