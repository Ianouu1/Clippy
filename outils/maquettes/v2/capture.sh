#!/usr/bin/env bash
# Captures des maquettes v2 (Edge headless) -> v2/png/. Ligne : page  ancre  largeur  hauteur  nom
set -e
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$here/png"
while read -r page hash w h name; do
  [ -z "$page" ] && continue
  "/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --disable-gpu --hide-scrollbars \
    --window-size="$w,$h" --virtual-time-budget=1500 --allow-file-access-from-files \
    --screenshot="$(cygpath -m "$here/png/$name.png")" "file:///$(cygpath -m "$here/$page")#${hash#-}" 2>/dev/null
  echo "$here/png/$name.png"
done <<'EOF'
sessions.html - 1440 900 1-sessions
sessions.html replie 1440 900 2-sessions-volet-replie
sessions.html - 1100 800 3-sessions-fenetre-moyenne
sessions.html - 820 760 4-sessions-petite-fenetre
sessions.html ouvert 820 760 5-sessions-petite-fenetre-volet
clips.html - 1440 900 6-clips
clips.html sel 1440 900 7-clips-selection
editeur.html - 1440 900 8-editeur
reglages.html - 1440 900 9-reglages
reglages.html audio 1440 900 10-reglages-audio
EOF
