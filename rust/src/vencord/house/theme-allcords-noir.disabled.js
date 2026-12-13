// Thème Allcords « Noir » — DÉSACTIVÉ par défaut.
// Thème monochrome : accents en gris clair, fonds encre, dans l'esprit d'Allcords.
// Pour l'activer : renommez-le en « theme-allcords-noir.js », puis rouvrez le compte.
// (Un thème touche beaucoup de variables Discord ; celles-ci peuvent évoluer.)
Allcords.definePlugin({
  name: "Allcords Noir (thème)",
  description: "Thème monochrome sombre : accents gris, fond encre.",
  start(api) {
    api.css(
      "theme-noir",
      [
        ":root,.theme-dark{",
        "--brand-500:#e8e8e8;--brand-560:#d0d0d0;--brand-600:#bdbdbd;",
        "--button-filled-brand-background:#e8e8e8;--button-filled-brand-background-hover:#ffffff;",
        "--button-filled-brand-text:#0e0e0e;",
        "--text-link:#cfcfcf;--mention-foreground:#f2f2f2;",
        "--background-primary:#121212;--background-secondary:#0e0e0e;",
        "--background-secondary-alt:#161616;--background-tertiary:#0a0a0a;",
        "--background-floating:#0c0c0c;--background-accent:#262626;",
        "}",
      ].join("")
    );
  },
});
