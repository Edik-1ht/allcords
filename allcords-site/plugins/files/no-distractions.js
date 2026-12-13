// No Distractions — official Allcords plugin.
// Install: drop this file in the Allcords plugins folder, then reopen the account.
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
