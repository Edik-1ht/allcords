// No Distractions — official Allcords plugin.
// Install: drop this file in the Allcords plugins folder, then reopen the account.
Allcords.definePlugin({
  name: "No Distractions",
  description: "Hides Nitro promotions, the shop and promo banners.",
  start(api) {
    api.css(
      "no-distractions",
      [
        '[class*="billboard"],[class*="upsell"],[class*="premiumPromo"],',
        '[class*="nitroStore"],[class*="appLauncher"],',
        '[aria-label="Nitro"],[aria-label="Boutique"],[aria-label="Shop"]',
        "{display:none !important;}",
      ].join("")
    );
  },
});
