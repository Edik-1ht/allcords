// Plugin maison Allcords — DÉSACTIVÉ par défaut.
// Masque les promotions Nitro, la boutique et les bannières publicitaires.
// Pour l'activer : renommez-le en « allcords-sans-distractions.js », puis rouvrez le compte.
// (Les sélecteurs sont au mieux : Discord change parfois ses noms de classes.)
Allcords.definePlugin({
  name: "Allcords — Sans distractions",
  description: "Masque Nitro, la boutique et les bannières.",
  start(api) {
    api.css(
      "sans-distractions",
      [
        '[class*="billboard"],[class*="upsell"],[class*="premiumPromo"],',
        '[class*="nitroStore"],[class*="appLauncher"],',
        '[aria-label="Nitro"],[aria-label="Boutique"],[aria-label="Shop"]',
        "{display:none !important;}",
      ].join("")
    );
  },
});
