// Exemple de plugin Allcords — désactivé.
// Renommez ce fichier en « example.js » pour l'activer, puis rouvrez le compte.
//
// Ce plugin ne modifie rien de visible : il écrit seulement une ligne dans la
// console (F12) une fois Discord prêt. Servez-vous-en comme point de départ.
Allcords.definePlugin({
  name: "Exemple",
  description: "Point de départ : écrit un message dans la console.",
  start(api) {
    api.log("Le plugin d'exemple est chargé.");
    // Décommentez pour un petit style de démonstration :
    // api.css("exemple", ".app-2CXKsg, [class*='app-'] { scroll-behavior: smooth; }");
  },
});
