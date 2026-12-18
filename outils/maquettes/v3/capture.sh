#!/usr/bin/env bash
# Captures des maquettes v3 (Edge headless) -> v3/png/
set -e
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$here/png"
for p in 1-clips-par-partie 2-editeur-exporter 3-session-moments; do
  "/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --disable-gpu --hide-scrollbars \
    --window-size=1440,900 --virtual-time-budget=1500 --allow-file-access-from-files \
    --screenshot="$(cygpath -m "$here/png/$p.png")" "file:///$(cygpath -m "$here/$p.html")" 2>/dev/null
  echo "$here/png/$p.png"
done
