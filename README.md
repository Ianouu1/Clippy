# Clippy

Enregistreur de parties + éditeur de clips pour Windows 10 et 11. Sans pub, sans compte, sans limites.

## Enregistrement

- **Détection automatique** (toutes les 2 s, ~0 coût) : toute fenêtre au premier plan qui couvre son écran
  (plein écran exclusif ou fenêtré sans bordure) et dont l'exe n'est pas en liste noire (navigateurs,
  lecteurs vidéo, Discord…) est considérée comme un jeu. Un jeu en fenêtre (ex. Roblox) est reconnu par la liste
  de jeux que Windows tient lui-même (mode Jeu), ou par son dossier (Steam, Epic, Riot, GOG, Xbox, Roblox) ; les
  clients et lanceurs sont écartés, et seul le contenu de la fenêtre est filmé, sans la barre de titre ni le Bureau autour. Aucune base de
  jeux à mettre à jour. Liste blanche pour un jeu qui échapperait à tout ça (jokers acceptés : `*GTAProcess.exe`).
- **Ou au choix** : la flèche à côté d'« Enregistrer » liste les écrans et les fenêtres ouvertes (même réduites),
  avec un aperçu en direct de chacun.
- **Menu en jeu** (F7, réglable) : s'ouvre par-dessus le jeu, flouté et assombri derrière. Pendant un enregistrement, « Poser un repère »
  et « Arrêter » ; sinon, enregistrer le jeu ou choisir un écran ou une fenêtre. « Capture d'écran » dans les deux cas. F7, Échap ou un clic à côté le ferme et
  rend la main au jeu. Il n'apparaît pas dans les vidéos.
- **Capture** par `ffmpeg` : `ddagrab` pour un écran, `gfxcapture` pour une fenêtre, suivie jusqu'au bout :
  déplacée, cachée par une autre, sur un autre écran, redimensionnée (l'image garde sa taille de départ, avec des
  bandes noires si la forme change) ou réduite (image figée). La fermer arrête l'enregistrement (sous Windows 10,
  Clippy filme une copie hors de l'écran, sans cadre jaune).
- **Tous les PC** : l'encodeur est choisi tout seul au lancement, du meilleur au plus lent :
  AV1 NVIDIA (RTX 40xx) ou AMD (RX 7000+), VP9 sur la puce Intel, H.264 matériel NVIDIA / AMD / Intel
  (GTX 10/16, RTX 20/30, RX 5000/6000…), copie entre deux cartes (portables), et en dernier recours le processeur
  (x264). AV1/VP9 donnent un `.webm`, H.264 un `.mkv`. Mesuré sur GTA en AV1 : ~1,6 % d'un cœur CPU,
  encodeur GPU 2 %, ~10 Mb/s (≈ 4,5 Go/h) en qualité 34, VMAF 88. Réglages → Système → Encodeur permet d'en imposer un,
  parmi ceux que le PC sait faire tourner ; s'il refuse l'écran filmé, Clippy reprend l'ordre automatique.
- **Jeu au-delà de 1080p** (télé 4K) : Clippy capture la fenêtre du jeu et la réduit en 1080p sur la carte graphique,
  ce qui ne ralentit presque pas le jeu. Sous Windows 10, il filme une copie placée hors de l'écran, pour que le cadre
  jaune de Windows ne se voie pas. Si cette capture échoue, il filme l'écran en pleine résolution.
- **Changement d'écran** : si la fenêtre du jeu passe sur un autre écran (ex. écran → télé), la capture bascule
  dessus en ~4 s (nouvelle session à la suite, sans trou). Pareil quand un jeu filmé par sa fenêtre en change
  (écran de lancement, puis jeu).
- **Écran en HDR** : enregistré en SDR avec ffmpeg 9.1. Un ffmpeg trop ancien (6.0) en est incapable : Clippy le dit
  une fois à l'écran, réessaie en silence et démarre dès que l'écran est capturable.
- L'enregistrement s'arrête quand le process du jeu se ferme (Alt+F4 compris). Arrêter à la main met le jeu
  en pause : le bouton devient « Reprendre ».
- **Pistes audio séparées** (WASAPI, Opus) : Tout (PC + micro), Jeu (son du seul process du jeu), Discord, Micro,
  plus une piste par appli qui se met à jouer du son (Chrome, Spotify…, 4 au plus). À l'export, on garde
  celles qu'on veut et on règle le volume de chacune. Le clip garde le mélange (la piste lue par défaut) et chaque piste à part,
  dans tous les formats sauf Discord et GIF. Un changement de sortie ou de micro en pleine partie (casque → télé)
  est suivi en ~1 s, et Discord relancé retrouve sa piste. Micro choisi absent : le bandeau de début le dit et le
  micro par défaut est enregistré.
- **Bandeau en jeu** (5 s, en haut à droite, invisible dans la vidéo) au début et à la fin d'un enregistrement,
  d'un clip ou d'un repère. Sons de confirmation réglables et désactivables (Réglages → Son), faits avec une basse qui
  « parle » d'une petite voix aiguë. Quand un clip instantané est écrit, le bandeau
  « Clip prêt » reste 8 s avec **Ouvrir** (dans l'éditeur), **Copier pour Discord** et **Supprimer** (vers Supprimés
  récemment) ; pendant ces 8 s il prend les clics de la souris à son emplacement.
- **Solidité** : Matroska reste lisible même coupé net ; repères sauvegardés au fil de l'eau ; au démarrage,
  les sessions interrompues (crash, PC éteint) sont réparées ; si ffmpeg meurt en pleine partie, une nouvelle
  session repart toute seule en quelques secondes. Sous 1 Go libre, l'enregistrement s'arrête proprement (il en faut 3
  pour démarrer tout seul) et le bandeau le dit une fois. Fiches et réglages sont écrits d'un bloc : une coupure de courant ne
  les abîme pas.

## Raccourcis (modifiables ou désactivables)

- **F8 : repère.** Pose juste une marque ; dans l'éditeur on va de repère en repère (N / P) et on coupe soi-même.
- **Alt+F8 : clip instantané**, mode « dernières secondes » (30 s avant, 5 s après) ou « début/fin »
  (1er appui = début avec 10 s ajoutées avant, 2e = fin, ou deux touches séparées ; un clip jamais fermé
  l'est en fin de partie). Le clip est prêt quelques secondes après, découpé dans un tampon de segments de 4 s.
- **Alt+F9** : démarre / arrête un enregistrement.
- **Alt+F7 : capture d'écran** PNG dans `Captures`, copiée dans le presse-papiers, même sans enregistrement. Un jeu en fenêtre est capturé seul.
- **Clip automatique sur les kills** (Réglages → Clips et raccourcis, activé par défaut) : League of Legends, Counter-Strike 2 et Valorant. De 15 s avant le
  premier kill à 10 s après le dernier ; ceux qui s'enchaînent font un seul clip. Clippy ne lit jamais la
  mémoire des jeux : LoL et CS2 annoncent leurs kills sur le PC ; pour Valorant, il regarde la liste des kills en haut à droite de l'écran. Pour CS2, il pose `gamestate_integration_clippy.cfg` dans le dossier du jeu (enlevé si on
  désactive cette option et la suivante), lu au lancement suivant de CS2. Rien en match à mort sur CS2. Sur Valorant,
  les kills des coéquipiers que tu regardes une fois mort ne comptent pas.
- **Kills, morts et assistances sur la frise** (mêmes jeux, réglage à part, activé par défaut) : K, D et A en haut de la frise de l'éditeur. Un clic y va.
  Ce ne sont pas des repères : ni compteur, ni liste, ni touches N / P, ni alerte avant suppression. Pas d'assistances sur Valorant.
  GTA 6 (`vodka.exe` ou `tequila.exe`, en français) : les morts seulement, cherchées dans la vidéo une fois la partie finie. Valorant au-delà de 1080p : rien n'est suivi.
- Raccourci déjà pris par un autre logiciel : signalé par le bandeau et entouré de rouge dans les Réglages.

## Interface

- **Navigation** : Sessions, Clips et Réglages dans une colonne à gauche, avec l'état de l'enregistrement en bas ; au-dessus des listes, une jaquette par jeu, la dernière partie d'abord (un clic filtre), et Favoris.
- **Jaquettes** : celle d'un jeu Steam est copiée depuis la bibliothèque Steam du PC, sans rien télécharger ; sinon, l'icône du programme, prise au début d'un enregistrement (logo Windows pour un écran), ou la dernière image. Pour mettre la sienne : `<nom du jeu>.jpg` (ou `.png`, `.webp`) dans `Videos\Clippy\Jaquettes`.
- **Clips et Sessions** : favoris, renommage, sélection multiple (Ctrl/Maj+clic, Ctrl+A, clic sur une date des sessions =
  toute la journée) et suppression groupée.
- **Éditeur** (un clic sur un clip ou une session l'ouvre directement) : frise avec forme d'onde, **zoomable à la molette** (Maj+molette pour défiler, Ctrl+0 ou « Tout voir » pour revenir, la frise suit la lecture), temps affiché sous la souris, vidéo qui montre l'image de la coupe pendant qu'on tire une poignée, lecture mise en pause quand une autre fenêtre passe devant Clippy ou qu'on le réduit (elle continue s'il reste visible, ex. sur l'autre écran), annuler / refaire (Ctrl+Z / Ctrl+Y), « Réinitialiser » la sélection, sélection qu'on déplace d'un bloc en la faisant glisser, repères posés (touche en jeu ou + Repère, qui devient − Repère pour supprimer celui où l'on est),
  barre de lecture au survol de la vidéo (repères cliquables dessus), « Garder les 15 s / 30 s / 1 min », sélection en boucle (R),
  segments multiples exportés à part ou fusionnés, pistes audio dépliables sous la frise (forme d'onde grise ; dépliée, une ligne et une couleur par piste, volume réglé en glissant sur son en-tête, pastille pour la couper, « Sans bruit » pour enlever le souffle du micro, à l'écoute et à l'export ; d'office avec Réglages → Son → Micro sans bruit, désactivé par défaut), recadrage
  16:9 / 9:16 / 1:1 / 4:5, capture PNG sans perte (S), raccourcis J/K/L, ← / → (1 s), Maj+← / → (1 image), I/O, N/P/M, F2, F.
- **Export** (avancement sur le bouton, un clic l'annule) : Rapide (sans réencodage), Compatible (H.264), Léger (AV1), **Discord** (H.264 sous 20 Mo,
  copié dans le presse-papiers : Ctrl+V dans Discord, sans ajouter de clip à la liste ; aussi en un clic sur
  n'importe quel clip, qui est envoyé tel quel s'il passe déjà) et **GIF** (copié aussi). Sur un clip, « Découper »
  remplace le clip par la sélection (même nom, favori et repères gardés ; l'original va dans Supprimés récemment).
- **Lien** (sur chaque clip) : met le clip en ligne sur [catbox.moe](https://catbox.moe) et copie son adresse. L'image n'est pas réencodée ; seul le
  mélange audio part, sans les pistes à part ni le nom du clip. 200 Mo au maximum. L'avancement s'affiche sur la vignette, puis la carte du clip passe sur fond vert. Toute personne qui a le lien peut voir le clip. « ⋯ » →
  Retirer d'Internet l'efface de Catbox ; supprimer le clip dans Clippy ne le retire pas. Il faut un compte Catbox (gratuit) et
  son « userhash » dans Réglages → Système → Clé Catbox, gardé en clair dans `config.json`.
- **Supprimés récemment** (en haut des listes) : ce qu'on supprime dans Clippy y reste 30 jours
  (dossier `Supprimés`, pas la corbeille Windows), avec Restaurer et Supprimer définitivement (confirmé).
- **Ménage** : sessions effacées après 14 jours et au-delà de 150 Go (d'abord les sessions de Supprimés récemment,
  puis les plus vieilles) ; clips envoyés dans Supprimés récemment après N jours (désactivé par défaut).
  Les favoris ne sont jamais touchés. Une vidéo restaurée repart pour la durée complète.
- Poids de chaque vidéo en grand sous sa vignette, avec une barre comparée à la plus lourde de la liste.
- Réglages en six onglets (Enregistrement, Son, Clips et raccourcis, Jeux, Stockage, Système), enregistrés à chaque changement. Raccourcis au clavier (lettres selon sa disposition, AZERTY compris) ou à la souris (molette, boutons latéraux), avec retour à la touche d'origine. Qualité : Max, Haute, Équilibrée ou Légère (22, 28, 34, 40 pour l'encodeur). Fermer la fenêtre la **détruit** : Clippy retombe à ~27 Mo dans la
  zone de notification.
- **Icône** blanche en veille, rouge pendant l'enregistrement (zone de notification, barre des tâches et logo de la fenêtre).

Vidéos : `%USERPROFILE%\Videos\Clippy\{Sessions,Clips,Captures,Supprimés,Jaquettes}`. Réglages : `%APPDATA%\Clippy\config.json`.

## Prérequis

- Windows 10 ou 11, n'importe quelle carte graphique (voir plus haut).
- `ffmpeg` ≥ 8.1 : installé par l'installeur via winget s'il manque, retrouvé tout seul même hors du PATH
  (sinon, chemin dans les réglages).

## Compiler et mettre à jour

```powershell
powershell -ExecutionPolicy Bypass -File outils\maj.ps1
```

Le script récupère GitHub (`git pull`), compile sans installeur (`cargo tauri build --no-bundle`, ~25 s après la 1re fois), copie `clippy.exe`
dans `dist/` (hors git) et par-dessus `%LOCALAPPDATA%\Clippy\clippy.exe`, puis relance. S'il n'est pas encore
installé, le script fait l'installeur complet et l'installe sans question.
C'est aussi ce que fait le bouton **Réglages → Système → Mettre à jour**, et Clippy le lance tout seul
(toutes les 2 min) quand le code local ou GitHub est plus récent que lui, s'il est au repos : aucun
enregistrement, aucun jeu en pause, fenêtre fermée.
`clippy.exe --update` demande la même chose au Clippy qui tourne, tout de suite (sauf pendant un enregistrement).

Il faut Rust et `tauri-cli` (`cargo install tauri-cli`). L'installeur seul :
`src-tauri/target/release/bundle/nsis/Clippy_0.1.0_x64-setup.exe`.
