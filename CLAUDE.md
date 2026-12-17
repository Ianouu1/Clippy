# Clippy : règles Git (toujours)

L'utilisateur code aussi depuis un autre PC (portable) : le dépôt GitHub `origin/main` fait foi.

- **Avant toute modification**, et avant chaque compilation ou mise à jour : `git pull --rebase --autostash`.
  Le hook de début de session affiche `git status -sb` après un fetch : `[behind N]` = commits à récupérer.
- **Après chaque changement** (chaque idée ou lot, même petit) : commit, puis `git push` sans attendre qu'on le demande.
- En reprenant le projet, dire à l'utilisateur la date et l'heure du dernier commit de `origin/main`, pour qu'il voie si tout a bien été poussé depuis l'autre PC.

Le reste (compiler, installer, pièges) est dans `HANDOFF.md`.
