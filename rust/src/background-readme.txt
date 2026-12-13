Allcords — fond d'écran Discord
===============================

Déposez UNE image dans ce dossier pour l'afficher en fond de Discord. Allcords
l'embarque automatiquement (aucun fichier n'est envoyé ailleurs) et rend les
panneaux de Discord translucides pour qu'elle apparaisse.

Pourquoi un dossier, et pas un chemin dans un thème ?
-----------------------------------------------------
Discord est une page web : elle ne peut pas lire une image « fichier local »
(file://), et sa sécurité (CSP) bloque les images venant d'une URL externe.
La seule méthode fiable est d'EMBARQUER l'image — c'est ce que fait Allcords ici.

Utilisation
-----------
1. Placez une image nommée comme vous voulez (png, jpg, jpeg, webp ou gif).
   S'il y en a plusieurs, la première par ordre alphabétique est utilisée.
2. Fermez puis rouvrez le compte concerné (le fond s'applique à l'ouverture).

Notes
-----
- L'image est réduite à 1920 px max et recompressée pour rester légère ;
  les GIF animés sont gardés tels quels.
- Pour retirer le fond : enlevez l'image du dossier et rouvrez le compte.
- Le fond s'applique à tous les comptes. (Un fond par compte pourra venir plus tard.)
- Un léger voile sombre est ajouté par-dessus pour garder le texte lisible.
