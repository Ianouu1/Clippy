# Clippy

Enregistreur de parties + éditeur de clips pour Windows. Sans pub, sans compte, sans limites.

## Fonctionnement

- **Détection automatique** (toutes les 2 s, ~0 coût) : toute fenêtre au premier plan qui couvre son écran
  (plein écran exclusif ou fenêtré sans bordure) et dont l'exe n'est pas en liste noire (navigateurs,
  lecteurs vidéo, Discord…) est considérée comme un jeu. Aucune base de jeux à mettre à jour : un nouveau
  jeu ou un launcher privé (ex. GTA RP) est pris directement. Liste blanche pour les jeux fenêtrés.
- **Enregistrement** : `ffmpeg` capture l'écran du jeu (DXGI Desktop Duplication) et l'encode en **AV1 NVENC** :
  l'image ne quitte jamais le GPU. Son du PC via WASAPI loopback (+ micro optionnel), Opus 160 kb/s.
  Fichier `.webm` lu directement par l'interface. Mesuré sur GTA : ~1,6 % d'un cœur CPU, encodeur GPU 2 %,
  ~10 Mb/s (≈ 4,5 Go/h) en CQ 34, VMAF 88.
- L'enregistrement s'arrête quand le process du jeu se ferme.
- **F8** : marque un moment. À la fin de la partie, un clip `[moment − 30 s, moment + 5 s]` est découpé sans réencodage.
- **F9** : démarre/arrête un enregistrement manuel (secours si un jeu n'est pas détecté).
- **Interface** (Tauri/WebView2) : clips, sessions, éditeur (découpe, recadrage 16:9 / 9:16 / 1:1 / 4:5,
  export rapide, H.264 compatible ou AV1 léger), réglages. Fermer la fenêtre la **détruit** : Clippy
  retombe à ~27 Mo dans la zone de notification.
- Quota : au-delà de la limite (150 Go par défaut), les plus vieilles sessions sont supprimées. Jamais les clips.

Vidéos : `%USERPROFILE%\Videos\Clippy\{Sessions,Clips}`. Réglages : `%APPDATA%\Clippy\config.json`.

## Prérequis

- GPU NVIDIA (RTX 40xx pour l'AV1) ; autre GPU : changer `encoder` dans les réglages avancés.
- `ffmpeg` ≥ 6.0 dans le PATH (ou chemin dans les réglages avancés).

## Compiler

```powershell
cd src-tauri
cargo tauri build
```

Installeur : `src-tauri/target/release/bundle/nsis/Clippy_0.1.0_x64-setup.exe`.
