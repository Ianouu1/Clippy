#!/usr/bin/env bash
# Capture l'interface sans lancer Tauri : ui/ + fausses données (mock.js) dans Edge headless.
# Usage (Git Bash) : outils/apercu/apercu.sh [rec|idle|sel|settings]...   -> PNG dans outils/apercu/out/
# Vignettes : mets des t2.jpg t10.jpg t20.jpg t30.jpg t40.jpg t50.jpg dans out/ (ex. ffmpeg -ss 10 -i session.webm -frames:v 1 -vf scale=480:-2 out/t10.jpg).
set -e
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/out"
mkdir -p "$out"
cp "$here/../../ui/"{index.html,style.css,app.js} "$here/mock.js" "$out/"
sed -i 's|<script src="app.js" defer></script>|<script src="mock.js"></script><script src="app.js" defer></script>|' "$out/index.html"
win="$(cygpath -m "$out")"
# Mode : nom[+replie|+ouvert][@LxH], ex. sessions+replie@1440x900
for arg in "${@:-rec}"; do
  m="${arg%@*}"; size="1280x800"; [ "$arg" != "$m" ] && size="${arg#*@}"
  name="$(echo "$arg" | tr '+@' '--')"
  "/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --disable-gpu --hide-scrollbars \
    --window-size="${size/x/,}" --virtual-time-budget=2000 --allow-file-access-from-files \
    --screenshot="$win/shot-$name.png" "file:///$win/index.html#$m" 2>/dev/null
  echo "$out/shot-$name.png"
done
