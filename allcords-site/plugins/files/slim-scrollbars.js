// Slim Scrollbars — official Allcords plugin.
// Install: drop this file in the Allcords plugins folder, then reopen the account.
Allcords.definePlugin({
  name: "Allcords — Fin & net",
  description: "Barres de défilement fines et monochromes.",
  start(api) {
    api.css(
      "fin-et-net",
      [
        "*::-webkit-scrollbar{width:9px;height:9px;}",
        "*::-webkit-scrollbar-thumb{background:#3a3a3a;border-radius:9px;border:2px solid transparent;background-clip:padding-box;min-height:28px;}",
        "*::-webkit-scrollbar-thumb:hover{background:#505050;border:2px solid transparent;background-clip:padding-box;}",
        "*::-webkit-scrollbar-track,*::-webkit-scrollbar-corner{background:transparent;}",
      ].join("")
    );
  },
});
