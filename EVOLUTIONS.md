# Évolutions possibles de l'éditeur

Les grosses features (clips auto, profils par jeu, push-to-talk…) sont dans `HANDOFF.md`, section « Reste à faire ».

Cocher au fur et à mesure.

## Découpe

| | Évolution | Comment | Où dans Clippy | Effort |
|---|---|---|---|---|
| [x] | La vidéo suit la poignée de début/fin pendant qu'on la tire | l'image affichée est celle de la coupe ; glisser toute la sélection suit le point saisi (pas fait) | `tlMove`, cas `in` / `out` / `move` | facile |
| [ ] | Champs Début / Fin modifiables au clavier | ↑/↓ ±1 s, Maj ±10 s, Alt ±10 ms, Échap annule, Entrée valide ; la vidéo saute au point modifié | `#in-t`, `#out-t` (texte seul aujourd'hui) | facile |
| [ ] | Bande réservée à la tête de lecture | bande de 32 px en bas de la frise : clic ou glissé y déplace seulement la lecture ; repères et sélection sur d'autres bandes | `#tl`, `tl` `pointerdown` | moyen |
| [ ] | Zoom auto de la frise sur la sélection | sélection = 80 % de la largeur, défilement doux ; zoom et défilement d'avant rendus ensuite | `setZoom`, `jumpMarker` | facile |
| [ ] | Règle graduée qui suit le zoom | trait toutes les 1 s / 5 s / 10 s / 20 s / 1 min selon la place | nouvelle bande au-dessus de `#tl` | facile |
| [ ] | Repère = plage au survol | survol : plage avant/après mise en évidence (15 s / 5 s par défaut) ; clic : la sélectionne | `drawMarks`, `.mk` | facile |
| [ ] | Supercut | un clic : tous les repères deviennent des segments [t − avant, t + après] fusionnés en un clip | `addSeg`, `#merge`, réglages `clipBefore` / `clipAfter` | facile |

## Lecteur

| | Évolution | Comment | Où dans Clippy | Effort |
|---|---|---|---|---|
| [ ] | Double-clic sur la vidéo = plein écran | le clic simple reste lecture/pause | `V` `click`, `toggleFull` | facile |
| [ ] | Zoom dans l'image | Ctrl+molette autour du curseur jusqu'à ×10, glisser pour se déplacer ; un glissé ne met pas en pause | `stage`, `V` | moyen |
| [ ] | Vitesse et volume mémorisés | rendus à la prochaine ouverture ; démuter rend l'ancien volume | `#speed`, `#vol`, `lastVol` (en mémoire seulement) | facile |
| [ ] | Bascule vitesse choisie ↔ 1× | bouton « 1,5× » dans la barre + une touche (S est déjà prise par la capture) | `#speed` | facile |
| [ ] | Son grave au ralenti | correction de hauteur seulement à partir de 1× | `#speed` `change`, pistes `E.aud` | facile |
| [ ] | Saut ←/→ adapté à la longueur | plus la vidéo est longue, plus le saut est grand ; Alt = 1 image à la cadence réelle | `keydown` éditeur (1 s fixe aujourd'hui) | facile |
| [ ] | Bouton de saut maintenu = défilement continu | se répète tant qu'on appuie | `[data-skip]` | facile |
| [ ] | Clip suivant lu à la fin | option « lecture auto » | `V` `ended` | facile |
