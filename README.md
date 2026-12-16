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
- **Changement d'écran** : si la fenêtre du jeu passe sur un autre écran (ex. écran → télé), la capture bascule
  dessus en ~4 s (nouvelle session à la suite, sans trou).
- L'enregistrement s'arrête quand le process du jeu se ferme (Alt+F4 compris : la capture ne dépend pas du jeu).
- **Pistes audio séparées** : Tout (PC + micro), Jeu (son du seul process du jeu), Discord, Micro.
  À l'export on garde celles qu'on veut.
- **F8 : repère.** Pose juste une marque ; dans l'éditeur on va de repère en repère (N / P) et on coupe soi-même.
- **Alt+F8 : clip instantané**, mode « dernières secondes » (30 s avant, 5 s après) ou « début/fin »
  (1er appui = début avec 10 s de pré-roll, 2e = fin, ou deux touches séparées ex. Alt+Num1 / Alt+Num2 ;
  un clip jamais fermé l'est en fin de partie).
  Le clip est prêt quelques secondes après, découpé dans un tampon circulaire de segments de 4 s.
- **Alt+F9** : démarre/arrête un enregistrement manuel. Chaque raccourci est modifiable ou désactivable.
- **Solidité** : Matroska reste lisible même coupé net ; repères sauvegardés au fil de l'eau ; au démarrage,
  les sessions interrompues (crash, PC éteint) sont réparées ; si ffmpeg meurt en pleine partie, une nouvelle
  session repart toute seule.
- **Interface** (Tauri/WebView2) : clips, sessions, éditeur (repères, segments multiples exportés à part ou fusionnés,
  touches J/K/L, I/O, N/P/M, choix des pistes, découpe, recadrage 16:9 / 9:16 / 1:1 / 4:5,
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

Copies prêtes à l'emploi dans `dist/` (`Clippy.exe` portable + installeur), mises à jour à chaque build commité.
