# Passation — Clippy (17/12/2026)

Note pour la prochaine session Claude. À lire avant toute modification. Le fonctionnement général est décrit dans `README.md`.

## Le projet en 30 secondes

- Enregistreur de parties pour Windows avec éditeur de clips. Il sert à une seule personne, sur deux PC (fixe et portable). Dépôt `Ianouu1/Clippy`, **public** (voir `CLAUDE.md`) : pull avant de toucher au code, commit et push sur `main` après chaque changement.
- Tauri 2 : le backend Rust est dans `src-tauri/src/` et l'interface en HTML/CSS/JS sans framework dans `ui/` (fichiers `index.html`, `style.css`, `app.js`).
- La capture passe par `ffmpeg` ≥ 8.1 : `ddagrab` pour un écran, `gfxcapture` (Windows Graphics Capture) pour une fenêtre. L'encodeur est choisi tout seul (`encoder_candidates` dans `recorder.rs`) : AV1/VP9 en `.webm`, H.264 en `.mkv`.
- **Commits :** pull avant, puis commit **et push** après chaque lot de changements (voir `CLAUDE.md`).
- **Compiler, installer, relancer :** `outils/maj.ps1` fait tout (pull GitHub, `cargo tauri build --no-bundle` ~25 s grâce au LTO léger, exe copié dans `dist/` hors git et par-dessus l'installé ; installeur `/S` seulement s'il n'est pas encore installé ; relance de `%LOCALAPPDATA%\Clippy\clippy.exe`, la copie qui tourne au quotidien). Bouton « Mettre à jour » dans Réglages → Système ; Clippy le lance aussi tout seul toutes les 2 min s'il est au repos et que le code local ou GitHub est plus récent que lui (`auto_update` dans `main.rs`, une tentative par version, notée dans `%APPDATA%\Clippy\maj-tentee.txt`). Sur le PC de jeu, le lancer depuis l'app Claude a installé au bon endroit ; sur le portable, passer par `run_in_terminal` (voir ligne suivante).
- **Après chaque changement : réinstaller ET relancer Clippy**, l'utilisateur le veut systématiquement : `clippy.exe --update` (voir `CLAUDE.md`). Depuis l'app Claude, lancer l'installeur dans le terminal de l'utilisateur (`run_in_terminal`) : un process lancé par Claude voit un `%LOCALAPPDATA%` virtualisé, et l'installation atterrirait dans le dossier privé de l'app Claude au lieu du vrai `%LOCALAPPDATA%\Clippy`.

## Choix de l'encodeur (01/01/2027)

- `Config.encoder` : « auto » ou un nom de `config::ENCODERS` (toute autre valeur redevient « auto »). `encoder_candidates` met le choix en tête et garde les autres en secours ; les exports suivent le même côté (`media::same_side`).
- La liste des Réglages cache ce que le PC ne sait pas faire (`media::encoders`, essais en parallèle, ~0,5 s). Essai réel : `cargo test encoder_real -- --ignored --nocapture`, fait sur une carte NVIDIA seulement ; AMD et Intel **pas testés** ici.

## Lien public d'un clip (01/01/2027)

- `link.rs` : `share` (copie → envoi → `Meta.link` → presse-papiers) et `unshare`, par le `curl.exe` de Windows vers [l'API de Catbox](https://catbox.moe/tools.php). La clé (`Config.catbox_key`) passe par l'entrée standard de curl, jamais en argument.
- Avancement : barre `-#` de curl lue sur sa sortie d'erreur (`link::percent`), événement `link-progress`, gardé dans `UP` (`app.js`) pour survivre à une liste redessinée. Aperçu : modes `envoi` et `lien`.
- `media::public_copy` : MP4 sans réencodage, image et piste 0 seulement, métadonnées enlevées. Les pistes Micro et Discord ne doivent jamais partir.
- Retrait : réussi si Catbox répond « success » ou si l'adresse rend 404 ; sinon le lien est gardé et l'erreur affichée.
- Sites écartés : YouTube (vidéos d'une appli non validée bloquées en privé), Streamable (réencode, pas d'API d'envoi officielle), Snipp (50 Mo par clip), Cloudflare R2 (plus long à régler).
- Test : `cargo test link_roundtrip -- --ignored` (faux serveur local, rien ne part en ligne). **Pas testé** : un envoi et un retrait sur le vrai Catbox, la lecture du lien dans Discord.

## Jaquettes (27/12/2026)

- Idée reprise de [Gammich](https://github.com/klNuno/gammich) (une bibliothèque web, elle n'enregistre rien). `covers.rs` : le nom d'exe retrouve son chemin dans la liste de jeux de Windows (`win::windows_games`) ou dans les bibliothèques Steam (`steam_exe`), le dossier donne le numéro Steam, et l'image vient de `appcache\librarycache` de Steam. Copiée une fois dans `Videos\Clippy\Jaquettes`, où un fichier posé à la main passe avant.
- Interface : `renderTools` (`#games`), jeux dans l'ordre des dernières parties ; sans jaquette, l'icône du programme (`win::exe_icon`, gardée en `.ico` par `keep_icon` au début d'un enregistrement), le logo Windows pour « Écran N », sinon la dernière vignette.
- Noms plus lisibles que ceux des exe (Roblox, Godot…) : `nice_name`. Les fichiers déjà enregistrés gardent le leur.
- Pas de recherche sur Internet, contrairement à Gammich : Roblox, Valorant ou Vodka n'ont pas de jaquette sur Steam. Aucune image de jeu dans Git (droits) : celle de Vodka est à poser sur chaque PC.
- Essai sur la vraie bibliothèque : `cargo test real_covers -- --ignored --nocapture` ; il prend aussi l'icône des programmes ouverts, pour les vidéos d'avant.
- **Discord** : la limite gratuite est passée de 10 à 20 Mo en août 2026 ([page d'aide](https://support.discord.com/hc/en-us/articles/25444343291031-File-Attachments-FAQ)), `DISCORD_BYTES` suit. Un clip de 35 s garde maintenant sa définition au lieu de descendre en 720p.

## Clips automatiques, capture d'écran, bruit du micro (27/12/2026)

- `auto.rs`. LoL : `curl.exe` de Windows lit `https://127.0.0.1:2999/liveclientdata/` toutes les 3 s, seulement pendant un enregistrement de LoL ; l'heure du kill vient du jeu. CS2 : Game State Integration, serveur local sur le port 37591, clé au hasard dans `%APPDATA%\Clippy\cs2-cle.txt`.
- `add_kill` allonge le clip en cours ; `cut` attend 15 s de plus avant de couper, pour que deux clips ne se chevauchent jamais. Une série plus longue que le tampon est coupée en fin de session. Ni son ni « Clip prêt » : ses boutons prendraient les clics du jeu.
- **Pas testé** : une vraie partie de LoL ou de CS2. Testés : le format de la documentation de Riot, des messages CS2 imités, et la découpe pendant un vrai enregistrement (`cargo test auto_clip -- --ignored --nocapture`).
- Valorant (`valorant.rs`) : aucun accès officiel aux kills en direct, et Riot bloque la lecture de sa mémoire. Un second ffmpeg lit 4 images par seconde du coin haut droit (620 × 340 px en 1080p). Une ligne du joueur a un liseré jaune partant de son portrait : à gauche s'il tue, à droite s'il meurt. Après sa mort, les kills en jaune sont ceux du coéquipier regardé : ignorés jusqu'à `OnRoundEnded` dans `ShooterGame.log`, ou 150 s.
- Valorant, essai sur dix clips d'Outplayed de 2023-2024 : 23 kills sur 23, 3 morts sur 3, aucune fausse alerte (`CLIPPY_VALO=<dossier> cargo test real_valorant -- --ignored --nocapture`). **Pas testé** : le jeu en direct, l'interface d'aujourd'hui, les couleurs pour daltoniens, le suivi d'un coéquipier après la mort.
- Outplayed s'appuie sur Overwolf (Game Events Provider), dont la documentation liste les évènements sans dire comment ils sont lus. Pas réutilisable sans installer Overwolf.
- `Meta.events` (kill, death, assist) : à part de `markers`, remplis par `recorder::game_events`, dessinés par `drawMarks` (`.ev`). Assistances de Valorant absentes : aucune des vidéos d'essai n'en montre une du joueur.
- GTA 6 (`gta.rs`) : après la partie, `deaths` relit les images clés (une toutes les 2 s) et cherche « MORT » / « MORTE » en blanc au centre d'un écran rouge. Pas en direct : un `ddagrab` de plus coûte trop en 4K (voir plus bas). 5 s pour 25 min. Essayé sur les trois morts filmées, en décalant les clips (`CLIPPY_GTA=<dossier>`, images clés toutes les 2 s) ; aucune fausse alerte sur 4 h 15 d'autres vidéos. **Pas testé** : une vraie session, une autre langue, « ARRÊTÉ ».
- Kills dans GTA 6 : rien à l'écran ne les annonce dans les vidéos disponibles. Pas fait.
- Valorant : pas suivi au-delà de 1080p, pour la même raison de coût.
- Réglage `cleanMic` (Son) : état de départ du bouton « Sans bruit » de l'éditeur.
- Capture : `media::grab`. La première image de `ddagrab` est toujours noire, elle est sautée. 0,5 s.
- Bruit : `DENOISE` (`afftdn`), même filtre à l'écoute (`clean_track`, fichier `.nr.webm`) et à l'export.

## Ce que font les autres (27/12/2026)

Lu dans leurs README, pas essayé. Rien n'a été copié : Segra, Vice, EchoClip et Gravxd/clippy sont sous GPL.

- **Refusé par l'utilisateur, à ne pas reproposer** : plusieurs touches de clip, clips rapprochés réunis (à la main), réglages par jeu, coller plusieurs clips, texte et flou, sous-titres, manette, lien de partage, webcam, thèmes.
- **En attente de sa réponse** : corriger le jeu d'un clip (Vice), place prise par jeu (Gravxd/clippy).
- **Clip à la voix** (Vice, EchoClip) : pas fait, mesuré avec la reconnaissance vocale de Windows (français, une phrase fixe). 0,5 s de processeur pour 5 min de micro, une centaine de Mo avec PowerShell. Mais une voix de synthèse disant « Clippy, garde ça » est reconnue à 0,68 puis 0,39 de confiance, et 5 min de vraie partie donnent un faux déclenchement à 0,29 : la marge est mince. À essayer avec la voix de l'utilisateur avant de l'ajouter.

## Saisie des raccourcis (26/12/2026)

- Lettres : `keyCode`, pas `e.code`, qui donnait la touche QWERTY alors que `RegisterHotKey` attend celle de la disposition du clavier.
- Souris (`Souris3` molette, `Souris4` / `Souris5` latéraux) : `RegisterHotKey` ne les connaît pas. `win::mouse_loop` lit les boutons toutes les 10 ms, seulement si l'un d'eux est assigné, et envoie le même `WM_HOTKEY`. Le bouton garde son effet dans le jeu ou le navigateur. Pas de hook : il passerait sur chaque mouvement de souris.

## Menu en jeu (26/12/2026)

- `menu.rs` + `ui/menu.*` : fenêtre créée cachée au lancement, ouverte par `menuHotkey` (F7). Elle prend le focus, sinon le jeu garde la souris ; `close` le rend au jeu avant de se cacher, et `menu_action` attend 200 ms pour que `toggle` et `record_source` visent le jeu et pas Clippy.
- Invisible dans les vidéos : `overlay::hide_from_capture`, commun avec le bandeau. Vérifié avec `ddagrab` sur la vraie fenêtre, avec et sans l'exclusion. Cachée puis remontrée, la fenêtre exclue devenait un rectangle noir dans la vidéo dès la deuxième ouverture (Windows 10, vu dans une vraie session en 1080p) : `open` remet l'exclusion à zéro avant de la montrer. Test : `cargo test menu_over_game -- --ignored --nocapture` (mire en plein écran, trois ouvertures).
- Fond (choix de l'utilisateur parmi neuf rendus : flou 4 px, noir 35 %, `#back` dans `menu.css`) : une image de l'écran prise juste avant l'ouverture (`BACKDROP`), donc figée. La fenêtre du menu couvre tout l'écran ; un clic hors du cadre ferme. Mesuré : menu en 0,15 s, fond en 0,27 s (version debug).
- `CLIPPY_NOFOCUS=1` (debug) l'ouvre sur le dernier écran sans prendre le focus.
- Fermeture : toujours par `act()` dans `menu.js`, qui efface cadre et fond ensemble (0,14 s) avant de cacher la fenêtre. L'animation de fenêtre de Windows est coupée (`DWMWA_TRANSITIONS_FORCEDISABLED`) : les deux à la suite faisaient un effet bizarre, refusé par l'utilisateur.
- Les clics sur un bouton des 350 premières millisecondes sont ignorés (à côté du cadre, ils ferment tout de suite) : en jeu, le curseur est souvent au milieu de l'écran, donc sur le menu.
- Vérifié par-dessus Roblox en fenêtre agrandie (ouvrir, repère, Échap, arrêter). **Pas testé** : par-dessus un jeu en plein écran. En plein écran exclusif, perdre le focus peut réduire le jeu ; `close` le rouvre.
- Pour essayer sans toucher au Clippy installé : exe compilé avec un autre `identifier` (`TAURI_CONFIG`), autres `APPDATA` / `LOCALAPPDATA`, faux `reg.exe` à côté.

## Jeux en fenêtre (26/12/2026)

- Roblox en fenêtre agrandie n'était jamais enregistré : seul le plein écran comptait. `win::known_game` lit maintenant `HKCU\System\GameConfigStore\Children` (`MatchedExeFullPath`, la liste de jeux de Windows), puis regarde le dossier (`in_game_folder`). `not_a_game` écarte clients, lanceurs et outils ; les fenêtres Java classiques (`SunAwt…`) aussi, car Windows compte le `java.exe` de Minecraft comme un jeu.
- `start` filme la fenêtre seule quand le jeu n'est pas en plein écran (au-delà de 1080p, `game_window` le fait déjà). Passage en plein écran : nouvelle session à la suite (`went_full` dans `tick`), pas essayé avec un vrai jeu.
- Limites : une fenêtre seulement agrandie garde la taille du départ ; un jeu inconnu de Windows et installé ailleurs doit être en plein écran ou en liste blanche.
- Tests : `games_and_tools` ; `cargo test open_windows -- --ignored --nocapture` dit ce que la détection pense de chaque fenêtre ouverte ; `follow_window` passe par le chemin d'un jeu en fenêtre.

## Identifiant `fr.ianouu.clippy` (25/12/2026)

- Il a changé : `config::keep_window_data` renomme au démarrage l'ancien dossier `%LOCALAPPDATA%\fr.*.clippy` (données WebView2 : format d'export, pistes dépliées). Réglages et vidéos n'en dépendent pas.

## Sons (25/12/2026)

- Les bips synthétisés faisaient « trop IA ». `outils/sons/sons.py` fabrique les quatre sons (`outils/sons/bebe/`) à partir de prises Zenology : une basse slappée qui parle d'une petite voix, choix de l'utilisateur le 26/12/2026. Écoute : `outils/sons/ecoute bebe.wav` (début, repère, fin, erreur). Volume : réglage `soundVolume`, 50 = fichiers tels quels, appliqué par `at_volume`.
- Déjà refusés, supprimés (dans Git jusqu'à `e58a88c`) : `gosier`, la même voix en grave et sans fondu, qui faisait peur ; ses versions trop adoucies et des notes de bois ou de harpe, « pas assez démarquant ».
- Pas de samples tirés de morceaux existants : le dépôt est sur GitHub. `prises/` et les écoutes restent hors de Git, Zenology les refait.

## Douze risques corrigés (25/12/2026)

- **Fiches** (`.json`) : toute modification passe par `media::edit_meta` (une à la fois) et `config::write_atomic`. Ne pas refaire `read_meta` + `write_meta` à la main.
- **Durées** : `Meta.probed` dit si la durée a été lue dans la vidéo ; `fix_durations` relit les autres au démarrage. `ffprobe_path` ne change que le nom du fichier (le dossier s'appelle souvent `ffmpeg-…`).
- **Restauration** : `Meta.restored` sert de date au ménage et au quota. Seules les vidéos restaurées depuis cette version l'ont.
- **Verrou de `rec`** : gardé pendant tout le démarrage (`toggle`, `record_source`), sinon la détection lançait un second enregistrement que plus rien n'arrêtait. Rien de ce qui tourne sous ce verrou ne doit attendre le fil principal : `overlay::show` et le menu de la zone de notification passent par un fil à part.
- **Fin de session** : `finish_later`, compté par `Shared.finishing` (attendu avant de quitter ou de se mettre à jour). La partie suivante démarre sans attendre.
- **Son** : `capture` compare chaque seconde le périphérique voulu et celui ouvert ; Discord est suivi par `watch_apps`.
- **Noms de jeu** : `game_name` retire `%` et remplace l'apostrophe droite, que ffmpeg refusait dans le nom des segments.
- **Vérifié** avec un faux jeu (`Baldur's 100% Test.exe`) dans un Clippy à part (autre `identifier`, autres `APPDATA` / `LOCALAPPDATA`, faux `reg.exe` à côté de l'exe pour ne pas toucher au démarrage automatique) : ffmpeg tué puis reprise en ~3 s, micro absent, raccourcis pris, changement de fenêtre (mode 4K forcé). Tests : `exports_together`, `follows_output`, `restored_session_is_kept`. **Pas testé** : Discord relancé pour de vrai, vrai jeu en 4K, vraie coupure de courant.

## Navigation et éditeur (24/12/2026)

- Choix de l'utilisateur parmi `outils/maquettes/v4/` : la 3 (éditeur) et la 4 (colonne à gauche, mur de clips). Les 1, 2 et 5 (bandes d'images par session) n'ont pas été retenues.
- Le volet gauche et Ctrl+B n'existent plus. Jeux, Favoris, jauge du disque (Sessions seulement) et Supprimés récemment sont dans la barre d'outils des listes : `renderTools()`. Le filtre de jeu est remis à zéro en changeant de liste.
- Éditeur : `.side` prend la hauteur de la vidéo et défile seul (bouton Créer toujours visible) ; découpe et frise en pleine largeur (`.pbas`) ; `#tl-dim` assombrit ce qui est hors sélection. Vérifié de 900×600 à 1920×1040.
- Pause automatique : `win::covered` (fenêtre réduite, ou recouverte par la fenêtre active), interrogé par `app.js` toutes les 300 ms pendant la lecture, si Clippy n'a pas le focus.
- **Son haché d'une appli rouverte** (corrigé le 24/12/2026) : une appli fermée puis relancée gardait l'ancienne capture, qui intercalait du silence dans la même file (10 ms sur 20). Une file par process désormais, additionnées (`mix`), et la capture d'un process fermé s'arrête. Les sessions d'avant gardent le défaut sur la piste de l'appli ; la piste « Tout » est intacte. Test : `cargo test reopened_app -- --ignored`.
- Réglages : un onglet à la fois (`showSec`). Une qualité hors des quatre choix (ex. 32) s'affiche sur le plus proche et reste intacte tant qu'on n'en choisit pas un autre (`setQual`).
- `outils/maquettes/v4/img/` et `png/` restent hors de Git (vraies sessions, dont le Bureau).

## Fluidité de la frise (24/12/2026)

- **Tout saut vidéo passe par `seek()`** et toute lecture de la position par `pos()` (`app.js`, objet `sk`) ; ne pas écrire `V.currentTime` ailleurs. Un seul saut à la fois : un saut par mouvement de souris annulait le précédent et aucune image n'arrivait avant le lâcher.
- **Aucun saut avant `loadeddata`** (vidéo et pistes audio) : l'index n'est pas encore lu, WebView2 relit alors le fichier depuis le début, 1 Mo à la fois, et reste bloqué. C'était le cas à l'ouverture d'une session avec repères.
- Pendant un glissé sur une session, on affiche l'image clé d'avant (toutes les 2 s, lié à `-g`) ; le lâcher fait le saut exact. En pause, les pistes audio ne bougent pas, « play » les recale.
- Bande d'images : seulement les cases visibles et un écran de chaque côté, et jamais pendant un saut du lecteur.
- Mesuré dans un WebView2 à part, sur une session de 3 h 31 (9,6 Go) : 0 image/s pendant le glissé avant, 4 à 7 après ; arrivée après le lâcher de 0,2 à plus de 8 s avant, 0,1 à 0,3 s après.
- **Poignées** : `tlMove` passe par `seek(…, true)`, la lecture reste en pause sur la coupe (sauf « Revoir »). **Temps au survol** : `hover()`, `#tl-hov`.
- **Export** : `run_progress` (`media.rs`) lit `-progress pipe:1` et tue ffmpeg quand `CANCEL` (`cancel_export`) est levé ; le clip partiel et ceux déjà finis du même lot sont effacés. Événement `export-progress` (0 à 99), bouton dans `drawExp`. En GIF, l'avancement peut rester à 0 % : la palette lit d'abord toute la sélection. Test : `cargo test export_progress -- --ignored`.
- Commandes Tauri `#[tauri::command(async)]` pour celles qui touchent au disque ou au verrou de `rec` : une commande synchrone simple tourne sur le fil de la fenêtre et la gèle.

## Disque plein (25/12/2026)

- Même symptôme que l'écran HDR : ffmpeg mourait, la détection relançait, début / fin toutes les 6 s avec bandeau et son. `tick` ne démarre rien sous `FREE_START` (3 Go) et arrête proprement sous `FREE_STOP` (1 Go), où `start` refuse aussi à la main ; raté annoncé une seule fois par `start_failed`. Trouvé en relisant le code, pas essayé avec un vrai disque plein.
- `repair` écrit une copie entière : sans la place d'une copie plus `FREE_STOP`, il ne touche à rien et la fiche reste `complete: false`, donc `repair_all` recommence au prochain démarrage. La carte affiche « À réparer » à la place de la durée (`no_room`). Une copie `*.repair` n'est effacée que si l'originale est là.
- Vidéo ouverte ailleurs : `remove` n'efface rien, et `enforce_quota` la compte comme partie pour ne pas effacer une session plus récente à sa place.
- Clip demandé en jeu dont la coupe rate à la fin de la partie : `clip_failed` le remplace par un repère, sinon le passage restait marqué « clippé » sans clip.

## Écran HDR et journal (20/12/2026)

- **Télé en HDR** : le Bureau y sort en `rgbaf16`, que `ddagrab` en 8 bits refuse (« Requested output format unavailable ») ; ffmpeg mourait aussitôt et Clippy annonçait début / fin toutes les 6 s. `start` sonde maintenant l'écran (`check_screen`) avant d'annoncer quoi que ce soit ; un raté prévient une seule fois (`start_failed`) et les essais continuent en silence.
- **Solution : ffmpeg 9.1**. Il obtient de Windows une image SDR 8 bits d'un écran HDR, sans filtre : 4K60 en AV1, 600 images sur 10 s, couleurs normales (vérifié sur le Bureau, **pas encore avec GTA**). Le 6.0 échoue sur le même écran, et ses conversions plafonnent à ~25 i/s. Versions entre les deux non testées.
- **PC fixe** : le PATH donne toujours ffmpeg 6.0 ; Clippy utilise `C:\Path_Programs\ffmpeg-9.1-full_build\bin\ffmpeg.exe` par le champ `ffmpeg` de `config.json`. `winget` n'existe pas sur ce PC.
- **Mémoire de ffmpeg** : `-shortest` gardait 10 s d'images brutes (3,2 Go de mémoire privée en 4K60), ramené à 0,5 s par `-shortest_buf_duration` (moins de 1 Go). Ne pas retirer `-shortest` : c'est lui qui termine le fichier quand Clippy ferme stdin.
- **Perte de FPS en 4K HDR** (mesuré avec GTA lancé, RTX 4070, VRAM presque pleine) : la seule capture `ddagrab` de la télé, sans encodage, fait passer le jeu de ~32 % à ~11 % du moteur 3D ; 30 i/s ou HDR brut n'y changent rien. Enregistrer en 1080p ne réglerait donc pas ça, et `scale_d3d11` échoue (« Could not create the texture »). Les FPS eux-mêmes n'ont pas été mesurés.
- **Solution : capture de la fenêtre du jeu** (`gfxcapture=hwnd=…:width=…:height=1080`, dans `start`) pour un jeu au-delà de 1080p. Mesuré deux fois : le jeu garde ~30 % du moteur 3D (30 % sans capture, ~12 % avec `ddagrab` 4K), 60 i/s, encodeur 13 %. La même sans réduction (4K) retombe à 17 %. Non testé : jeu réduit (la fenêtre n'envoie plus d'images). Un module injecté dans le jeu éviterait le cadre ; pas fait ici.
- **Cadre jaune de Windows 10** : imposé autour de toute fenêtre capturée. `win::Mirror` recopie donc le jeu (miniature DWM) dans une fenêtre à nous, dont un seul pixel est sur l'écran (coin bas droit), et ffmpeg filme celle-là. Trouvé en essayant : style « outil » ou « sans activation » refusé par la capture (0x80070057), fenêtre entièrement hors écran aussi ; un propriétaire caché évite le bouton de la barre des tâches. Vérifié avec une mire (60 i/s, aucun cadre) ; **coût en jeu et couleurs HDR à confirmer avec GTA**.
- **Vidéo en retard** : en p5 / hq l'encodeur saturait en 4K (40 s de vidéo en 62 s). Au-dessus de 1080p, NVENC passe en p1 / ll (`big`), encodeur à ~38 % au lieu de ~72 %.
- **Arrêt bloqué** : quand ffmpeg ne lisait plus le son, `Audio::stop` attendait sans fin ; il tourne maintenant à part et le délai de 20 s de `finish` joue. La pompe rattrape 1 s à la fois (Clippy était monté à 3,6 Go).
- **Journal** : `%APPDATA%\Clippy\clippy.log` garde débuts, fins (jeu fermé, arrêt à la main, erreur ffmpeg) et démarrages ratés. `ffmpeg.log` ne contient que la dernière capture.
- Test manuel : `cargo test screen_probe -- --ignored --nocapture`.

## Éditeur v3 (18/12/2026, maquette `outils/maquettes/v3/2-editeur-exporter.html`)

- **En-tête** : étoile favori, Renommer, Ouvrir le dossier, poubelle (Suppr), « ? ». Double-clic / F2 renomme toujours.
- **Clic droit** sur une carte : Renommer, Ouvrir le dossier, Supprimer.
- **Sous la vidéo** : champs Début / Fin au clavier (`m:ss.d`, `h:mm:ss.d` ou secondes ; Entrée ou Tab valide, Échap annule, tout est sélectionné au focus), boutons I / O (début posé après la fin : la fin va au bout de la vidéo ; fin posée avant le début : le début revient à 0), « = durée », ↻ Revoir, + Repère, Capture, Réinitialiser (icône, seulement si besoin).
- **Frise dans la colonne de la vidéo** : bande d'images (`drawFilm`, canvas `#tl-film`, second `<video>` via `grabber()` ; une vignette déjà prise dont le temps tombe dans la case resert, cases visibles d'abord, redessin 120 ms après un zoom ou un défilement), puis l'onde du mélange. Repères numérotés sur la frise, mêmes numéros que la liste dessous. Le grabber est fermé dans `closeEditor` (`closeFilm`).
- **Multi-audio** : bouton « N pistes ▾ » à gauche de l'onde ; déplié, une ligne par source remplace l'onde du mélange, la vidéo rapetisse d'autant (`--n` sur `#editor`).
- **Pistes dans les clips** (27/12/2026) : `export` met le mélange en piste 0 puis chaque piste gardée (`media::stems`), avec son volume et son filtre déjà appliqués ; une piste coupée n'y est pas. Le micro nettoyé s'appelle « Micro sans bruit » pour que l'éditeur ne lui repasse pas le filtre. Clip MP4 : pistes AAC converties en Opus pour l'écoute (`prepare_audio`). Clips faits en jeu : `recorder::cut` écrit les noms, absents du tampon. Discord : le mélange seul, pour la place. Essai : `cargo test clip_keeps_tracks -- --ignored`. Les clips MP4 d'avant n'ont que le mélange.
- **Son des sessions sans relire la vidéo** : pendant la partie, la pompe audio mesure le niveau de chaque piste par dixième de seconde (`Audio.levels`, écrit en fin de partie par `media::save_levels` dans `.wave2` et `.tracks`) et le tee écrit chaque piste seule (`.clippy/<session>.a{i}.webm`). Les vidéos plus anciennes passent par `prepare_audio` : une copie des pistes en une lecture, puis une piste décodée par cœur (le décodage Opus coûte ~40 s par piste pour 3 h ; 3 h à 6 pistes : 2 min 15 au lieu de plus de 10 min). Les repères automatiques (pics de son) ont été retirés le 18/12/2026 : peu fiables.
- **Panneau de droite** : Nom, Format en cartes (Qualité d'origine = `copy`, Compatible = `h264`, Léger = `av1`, GIF ; mémorisé dans `localStorage.mode`). Taille estimée seulement pour `copy` et `av1` (débit de la source × durée) ; H.264 en cq 21 dépasse la source d'un facteur inconnu. Cadre en un sélecteur (Aucun / Libre / 16:9 / 9:16 / 1:1 / 4:5), Segments, « Créer le clip · durée », « Découper ce clip sur place ». Plus de mode `discord` dans l'éditeur (le bouton Discord des cartes reste, le backend garde le mode).
- Classes nouvelles préfixées `ed-` (`.ed-fmt`, `.ed-cut`, `.ed-tc`…) pour éviter les collisions avec la liste.
- **Vérifié** dans Edge headless avec une vraie vidéo (`outils/apercu/reel.mjs`, modes `editor`, `pistes`, `pistes2` du mock) : mise en page à 1280, 1440 et 1920 px, saisie Début / Fin, menu, formats, cadre, segments, zoom (8 → 48 vignettes), fermeture du grabber. **Pas testé dans l'appli** (WebView2) ni sur une session de plusieurs heures (vitesse des vignettes).

## Refonte v3 (18/12/2026) : maquettes `outils/maquettes/v3/` validées et codées

- **Clips** : Discord / favori / « ⋯ » au survol, aperçu vidéo au survol (`stopPreview()` libère le fichier), filtre Favoris.
- **Éditeur** : formats en cartes (plus de Discord ici, il reste sur les cartes), Début/Fin au clavier, bande d'images sur la frise (`grabber()`, fermé dans `closeEditor()`), pistes dépliées qui remplacent l'onde du mélange.
- **Sessions** : un clic ouvre directement l'éditeur (`openSession()`), le retour montre la grille. La vue « moments » (une carte par repère) a été retirée le 19/12/2026 : sans repères automatiques elle était presque toujours vide. L'éditeur en a repris les heures de la partie, « effacée dans N j » (`#ed-left`, l'étoile = garder) et les passages déjà clippés (`.tl-cl`, trait en bas de la frise).
- Outils communs en haut de `app.js` : `menu()` (menu « ⋯ ») et `grabber()` (images d'une vidéo par un second `<video>` caché).
- Aperçu de l'éditeur avec une vraie vidéo : `node outils/apercu/reel.mjs` (voir son en-tête).
- **Non testé dans l'appli** : vignettes tirées des vidéos (WebView2), vitesse sur une session de plusieurs heures, aperçu au survol.

## Supprimés récemment (17/12/2026, soir)

- Toute suppression depuis Clippy déplace la vidéo et ses fichiers `.clippy/` dans `Videos\Clippy\Supprimés\{Sessions,Clips}` (`media::trash`), date notée dans `Meta.deleted`. La corbeille Windows n'est plus utilisée.
- Vue « Supprimés récemment » (bouton en haut des listes) : Restaurer (`restore_media`, renomme « nom (2) » si le nom est repris), Supprimer définitivement et Tout supprimer (`purge_media`, refusé hors de `Supprimés`), avec confirmation qui dit que c'est irréversible.
- `media::cleanup` efface ce qui est supprimé depuis 30 jours ; le quota compte les sessions supprimées et les efface en premier. Test `media::trash_roundtrip`. Aperçu : modes `trash` et `purge`.

## Bandeau « Clip prêt » (17/12/2026, soir)

- `instant_clip` (`recorder.rs`) appelle `overlay::clip_ready` quand le clip est écrit : bandeau 8 s avec Ouvrir (`open_clip` → fenêtre + `take_open` lu par `app.js`), Copier pour Discord (`share_discord`) et Supprimer (`delete_media`), résultat affiché par `overlay_note`.
- Pendant ces 8 s le bandeau ne laisse plus passer la souris (`overlay::clickable`, qui remet `WS_EX_NOACTIVATE` et l'exclusion de la capture après chaque bascule de Tauri). **Non testé en jeu** : vérifier qu'un clic ne sort pas le jeu du premier plan et que le bandeau reste absent de la vidéo. Les clips coupés en fin de session n'ont pas de bandeau.

## Session du 17/12/2026 (portable : RTX 3050 Laptop + Intel UHD, Windows 10)

- Rust, tauri-cli et ffmpeg 9.1 installés sur le portable (`winget`).
- **Choix de la source** : flèche à côté de « Enregistrer » → écrans + fenêtres ouvertes (réduites comprises, rouvertes au clic). `win::screens`, `win::windows`, `recorder::record_source`. Vérifié dans l'appli : la liste s'affiche.
- **Encodeur automatique** (avec la session « Performance optimization multi-PC ») : sur ce portable l'écran passe par la puce Intel, NVENC direct échoue ; c'est VP9 QSV qui est retenu.
- **Aperçu en direct** dans la fenêtre de choix : vignette de chaque écran et fenêtre (même cachée), rafraîchie chaque seconde (`win::thumbnail`, GDI `PrintWindow`, BMP renvoyé brut à l'interface ; la CSP autorise `blob:`). Vérifié dans l'appli.
- **Deux bugs qui coupaient tout enregistrement avec ffmpeg 9.1**, corrigés et vérifiés dans l'appli (10 s d'écran en VP9 + 8 pistes) : `-thread_queue_size` refusé en option d'entrée, et `-global_quality` appliqué aussi à l'encodeur audio (d'où `-global_quality:v`).
- **L'installeur installe ffmpeg** par winget s'il manque (`src-tauri/installer-hooks.nsh`). Non testé sur un PC sans ffmpeg.
- **Fenêtre choisie sous Windows 10** : `win::Mirror` avec `whole` (contenu entier, sans barre de titre : `win::content_bounds`, taille revue toutes les 50 ms par `fit_mirror`), filmée par `gfxcapture`. Avant, l'écran était recadré sur la position de départ, donc un déplacement perdait la fenêtre ; ce recadrage ne reste qu'en secours si la copie échoue (raison dans `clippy.log`). Fenêtre fermée = fin de l'enregistrement (`window_gone`). Test : `cargo test follow_window -- --ignored --nocapture`. Windows 11 garde `gfxcapture` direct, qui ne prend déjà que le contenu (`capture_border` à 0 par défaut).
- **Couleurs violettes à la lecture** : le VP9 QSV se déclarait RVB (`gbr`) ; `vpp_qsv` déclare maintenant BT.709. Les deux sessions déjà enregistrées ont été réétiquetées sans réencodage.
- **Barre de lecture au survol de la vidéo** dans l'éditeur : progression cliquable, temps, ±5/±10 s, lecture, son, plein écran (touche F). Boutons vérifiés présents ; l'affichage au survol n'a pas pu être vu par Claude.
- **Éditeur plus confortable** : la rangée −10/−5/lecture/+5/+10 sous la vidéo est supprimée (doublon de la barre au survol). À la place : « Garder les 15 s / 30 s / 1 min » (sélection avant la tête de lecture puis lecture en boucle), « Revoir la sélection » en boucle (touche R), durée affichée au-dessus de la sélection sur la frise, sélection visible sur la barre au survol.
- **Renommer depuis l'éditeur** : crayon à côté du titre, double-clic sur le titre ou F2 (la vidéo est lâchée avant, Windows refusant de renommer un fichier ouvert). Les cartes avaient déjà « Renommer ».
- **ffmpeg retrouvé tout seul** (`config::find_ffmpeg`) même si le PATH de Clippy date d'avant son installation ; message clair s'il manque.

## Session du 16/12/2026

| Sujet | Où | État |
|---|---|---|
| Sélection multiple : Ctrl/Maj+clic, bouton « Sélectionner », Ctrl+A, Suppr, Échap, clic sur une date = toute la journée, suppression groupée avec une seule confirmation | `ui/app.js` (bloc `selection`) | Fonctionne, l'utilisateur ne s'en est pas plaint |
| Arrêter un jeu le met « en pause » et le bouton devient « Reprendre » (champ `paused` du `Status`) | `recorder.rs` (`toggle`, `Shared.ignored`) | Compilé, non testé en jeu |
| « Enregistrer » cliqué depuis la fenêtre Clippy ne faisait rien, car `win::foreground()` exclut Clippy. La cible devient le dernier jeu vu (`Shared.last`), sinon la dernière fenêtre, et une erreur s'affiche si rien n'est trouvé. `toggle` renvoie maintenant `Result` | `recorder.rs`, `main.rs` | Compilé, **non testé avec GTA** |
| Réglages enregistrés automatiquement à chaque changement (plus de bouton) | `ui/app.js` `saveCfg` | Fonctionne |
| Badge « N repères » : collision avec la classe `.mk` de la timeline, renommé `.badge.marks` | `ui/` | Corrigé |
| Boutons −10 s / −5 s / +5 s / +10 s dans l'éditeur (les touches J / ← / → / L existaient déjà) | `ui/index.html` `.ctrls`, `app.js` `[data-skip]` | **Code écrit mais pas compilé ni installé** |
| Icône du dossier projet (`clippy.ico` + `desktop.ini`) | racine | Fait |
| Outil d'aperçu headless | `outils/apercu/` | Voir ci-dessous |

## Outil d'aperçu (contrôle visuel sans lancer l'appli)

```bash
bash outils/apercu/apercu.sh rec idle sel settings   # PNG dans outils/apercu/out/
```

- **Fonctionnement :** le script copie `ui/` avec `mock.js`, qui remplace `window.__TAURI__` par de fausses données, puis fait une capture avec Edge en headless.
- **Modes :**
  - `rec` : un enregistrement en cours ;
  - `idle` : en veille ;
  - `sel` : deux clips sélectionnés ;
  - `settings` : la page des réglages.
- **Vignettes :** les `t*.jpg` se mettent dans `out/`. Elles ne sont pas versionnées et se régénèrent avec la commande ffmpeg indiquée dans le script.
- **Éditeur :** `--virtual-time-budget` fige le décodage vidéo (lecteur noir, pas de bande d'images). Pour le voir, `node outils/apercu/reel.mjs <url de out/index.html#editor> <png> 8000` capture en temps réel ; le mock pointe alors la vidéo vers `Videos/Clippy/Sessions/TEST.webm`. Modes `pistes` / `pistes2` : session à 4 sources, repliée / dépliée.

## Points de vigilance dans le code

- Les polices doivent être locales (celles de Windows ou des `.woff2` dans `ui/`) : la CSP bloque les ressources externes.
- Verrous de `recorder.rs` : toujours prendre `rec` avant `ignored` / `last`. Dans `tick`, `sh.status()` ne doit pas être appelé tant que le verrou de `rec` est tenu (sinon blocage).
- Les classes CSS sont partagées entre la liste et l'éditeur (`.sel` désignait déjà la barre début/fin de l'éditeur, `.mk` le repère de la timeline). Vérifier ces collisions à chaque refonte.
- `owned()` dans `main.rs` limite toutes les commandes de fichiers au dossier vidéos. À garder.
- « Ouvrir le dossier » (`reveal`) : `explorer /select,"chemin"` se lance avec `raw_arg`. Avec `arg`, tout est mis entre guillemets dès qu'il y a un espace et l'Explorateur ouvre Documents.

## Reste à faire

Petites évolutions de l'éditeur (vidéo qui suit la poignée, champs Début/Fin au clavier, zoom dans l'image…) : voir [EVOLUTIONS.md](EVOLUTIONS.md).

**Relier Clippy à Montage** (idée du 25/12/2026, mise de côté par l'utilisateur, à lui rappeler quand il demande ce qu'il reste à faire).
Montage est son logiciel de montage (`../Montage`, FilmCraft modifié). Les deux restent séparés : 94 Mo contre 6, compilation bien plus longue, effets BananaV sous GPL.
1. Bouton « Monter » sur un clip ou une sélection : lance `Montage.exe` avec le fichier en argument (il accepte un projet ou des vidéos). À vérifier : ce qui se passe si Montage est déjà ouvert.
2. Envoyer l'extrait choisi, jamais la session entière : une session de 10 Go prend 32 s à importer et 20 s pour une image, une vidéo de 29 Mo 1 s. Le `.webm` AV1 s'ouvre avec ses pistes de son séparées.
3. Garder les repères : les poser en marqueurs dans Montage.

La suite côté montage (assistance de Claude, retours de l'utilisateur) est dans `../Montage/HANDOFF.md`.

Anciens points :
1. Tester « Enregistrer » depuis la fenêtre Clippy avec GTA ouvert (Alt+Tab depuis le jeu, puis clic).
2. Tester un enregistrement d'écran et de fenêtre sur le PC fixe (deux écrans) et avec un jeu en plein écran exclusif.
3. Vérifier que l'éditeur lit les `.mkv` H.264 (PC sans AV1 ni VP9 matériel) ; sinon remux en `.mp4` à la fin de la session.
4. Écran branché sur une autre carte graphique (certains portables) : absent de la liste, car `ddagrab` ne voit que l'adaptateur 0. Passer par `gfxcapture=hmonitor=`.
5. ~~Nouveau logo~~ fait : le C avec le point (n° 2 des pistes de `outils/maquettes/logos/`). Sources SVG dans `src-tauri/icons/` : `app.svg` (régénérer avec `cargo tauri icon`), `app-rec.svg` (64 px), `tray-veille.svg` et `tray-rec.svg` (32 px). `set_icons` (main.rs) change l'icône à chaque `status`. Le processus a son propre AppUserModelID, différent de celui des raccourcis : sans ça, la barre des tâches affiche l'icône du raccourci et jamais le rouge.

Features à ajouter :

| # | Feature | Comment | Effort |
|---|---|---|---|
| 7 | Exclure Clippy de la vidéo | `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` sur le bandeau et la fenêtre | facile |
| 9 | Repère → clip en un clic | bouton sur chaque repère : extrait [t − avant, t + après] | facile |
| 10 | Capture d'une région de l'écran | fenêtre de sélection, `gfxcapture crop_*` ou `ddagrab offset/video_size` | facile |
| 11 | Copier n'importe quel clip pour Discord | presse-papiers `CF_HDROP` (aujourd'hui seulement l'export Discord) | facile |
| 14 | Push-to-talk micro | hook clavier + gain 0/1 sur la piste micro | moyen |
| 16 | Clips automatiques Dota 2 | Game State Integration, comme CS2 dans `auto.rs` | facile |

Hors périmètre (demandent un serveur) : liens de partage, synchro entre appareils, fil social.
