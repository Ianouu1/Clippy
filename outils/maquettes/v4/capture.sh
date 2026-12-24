#!/usr/bin/env bash
# Captures des maquettes v4 -> v4/png/. png/ et img/ restent hors de Git (vraies sessions, dont le Bureau).
here="$(cd "$(dirname "$0")" && pwd)"; mkdir -p "$here/png"
for f in "$here"/*.html; do p="$(basename "$f" .html)"
  "/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --disable-gpu --hide-scrollbars --user-data-dir="$(cygpath -m "$(mktemp -d)")" --window-size=1440,900 --virtual-time-budget=1500 --allow-file-access-from-files --screenshot="$(cygpath -m "$here/png/$p.png")" "file:///$(cygpath -m "$f")" 2>/dev/null &
done; wait; ls "$here/png"
