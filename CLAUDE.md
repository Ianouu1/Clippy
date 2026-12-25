# Clippy : règles Git (toujours)

L'utilisateur code aussi depuis un autre PC (portable) : le dépôt GitHub `origin/main` fait foi.

- **Avant toute modification**, et avant chaque compilation ou mise à jour : `git pull --rebase --autostash`.
  Le hook de début de session affiche `git status -sb` après un fetch : `[behind N]` = commits à récupérer.
- **Après chaque changement** (chaque idée ou lot, même petit) : commit, puis `git push` sans attendre qu'on le demande.
- **Puis mettre à jour et relancer Clippy, toujours** (l'utilisateur le veut après chaque modif) : lancer dans le
  terminal de l'utilisateur (`run_in_terminal`, hors de l'arbre de process de Claude)
  `~\AppData\Local\Clippy\clippy.exe --update` (`~` = dossier de l'utilisateur, marche sur les deux PC). Le Clippy qui tourne récupère GitHub, recompile,
  s'installe et se relance (fenêtre réduite, ~25 s de compilation). Pendant un enregistrement il refuse et le fera tout seul
  au repos (vérification toutes les 2 min). Si Clippy ne tourne pas, la même commande lance la mise à jour.
- En reprenant le projet, dire à l'utilisateur la date et l'heure du dernier commit de `origin/main`, pour qu'il voie si tout a bien été poussé depuis l'autre PC.
- **Le dépôt est public** : jamais d'e-mail, de clé, de chemin personnel ni de capture d'une vraie session dans un fichier ou un message
  de commit. Les commits portent l'adresse anonyme de GitHub, à régler une fois sur chaque PC, dans ce dossier :
  `git config user.name Ianouu1` et `git config user.email 128500617+Ianouu1@users.noreply.github.com`.
  Les notes de recherche (`reports/`, `research_notes/`) restent sur le PC, hors de Git.
- Si un outil `maj_projet` est disponible, l'appeler à la fin de chaque demande qui a fait avancer Clippy (projet `clippy`).

Le reste (compiler, installer, pièges) est dans `HANDOFF.md`.
