Allcords — dossier de plugins
==============================

Déposez ici vos propres plugins Allcords : chaque fichier « .js » de ce dossier
est chargé dans Discord pour les comptes où les Extensions (Allcords) sont
activées. Tout reste en local, dans la session du compte — rien n'est envoyé.

Comment écrire un plugin
------------------------
Un plugin est un simple fichier .js qui utilise l'API « Allcords » :

    Allcords.definePlugin({
      name: "Bonjour",
      description: "Affiche un message quand Discord est prêt.",
      start(api) {
        api.log("Bonjour depuis mon plugin !");
        // Exemple de style : api.css("mon-id", ".app { ... }");
      }
    });

API disponible (window.Allcords)
--------------------------------
- definePlugin({ name, description, enabled, waitForApp, start(api) })
      enabled    : false pour désactiver sans supprimer le fichier (défaut: true)
      waitForApp : false pour démarrer dès le chargement, sans attendre l'app
- css(id, texte)   : ajoute/remplace une feuille de style identifiée par « id »
- onApp(callback)  : exécute « callback » quand l'interface Discord est montée
- log(...args)     : écrit une ligne « Allcords » dans la console
- Vencord          : le moteur de mods sous-jacent, pour les usages avancés

Activer / désactiver
--------------------
- Pour activer un fichier : qu'il se termine par « .js ».
- Pour le désactiver sans le supprimer : renommez-le (ex. « .disabled.js »)
  ou mettez « enabled: false » dans definePlugin.
- Après une modification, fermez puis rouvrez le compte concerné pour recharger.

Fichiers fournis par Allcords
-----------------------------
- allcords-fin-et-net.js ............. ACTIVÉ  — barres de défilement fines et
                                               monochromes.
- allcords-sans-distractions.disabled.js  désactivé — masque Nitro, la boutique
                                               et les bannières (opt-in).
- theme-allcords-noir.disabled.js ... désactivé — thème monochrome sombre.
- example.disabled.js ................ désactivé — modèle de départ.

Un fichier « .disabled.js » n'est pas chargé : renommez-le en « .js » pour
l'activer (p. ex. « example.disabled.js » → « example.js »). À l'inverse,
ajoutez « .disabled » avant « .js » pour désactiver sans supprimer.
Allcords ne réécrit jamais un fichier existant : vos modifications sont gardées.
