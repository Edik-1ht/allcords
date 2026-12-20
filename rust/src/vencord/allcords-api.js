// Allcords plugin API — a tiny, build-free way to write mods for Allcords.
//
// Runs at document-start, right after the bundled mod engine, inside each
// account's Discord. It exposes `window.Allcords` so a plugin file in
// %LOCALAPPDATA%\Allcords\plugins can register itself without any tooling:
//
//   Allcords.definePlugin({
//     name: "Hello",
//     description: "Says hi once Discord is ready.",
//     start(api) { api.log("hello from", location.href); }
//   });
//
// Everything stays local to the account's own session; nothing is sent anywhere.
(function () {
  if (window.Allcords && window.Allcords.__ready) return;

  var plugins = [];

  function injectStyle(id, text) {
    function add() {
      var el = document.getElementById(id) || document.createElement("style");
      el.id = id;
      el.textContent = text;
      (document.head || document.documentElement).appendChild(el);
    }
    if (document.documentElement) add();
    else document.addEventListener("DOMContentLoaded", add, { once: true });
  }

  var api = {
    __ready: true,
    version: 1,
    // Every plugin that called definePlugin, enabled or not.
    plugins: plugins,
    // The underlying mod engine, for advanced use (patches, Discord internals).
    get Vencord() {
      return window.Vencord;
    },
    // Add (or replace) a stylesheet; `id` keeps it unique and updatable.
    css: function (id, text) {
      injectStyle("allcords-plugin-" + id, String(text || ""));
    },
    // Run `cb` once Discord's app shell has mounted (not just the blank page).
    onApp: function (cb) {
      var tries = 0;
      (function wait() {
        if (document.getElementById("app-mount") || document.querySelector('[class*="app-"]')) {
          try {
            cb();
          } catch (e) {
            console.error("[Allcords plugin]", e);
            api.log("erreur dans onApp :", (e && e.message) || e);
          }
          return;
        }
        if (tries++ > 600) return; // give up after ~60s
        setTimeout(wait, 100);
      })();
    },
    // A monochrome, branded console line, also kept in
    // %LOCALAPPDATA%\Allcords\plugin.log: Allcords runs without DevTools, so
    // that file is the only way to read what a plugin said.
    log: function () {
      try {
        var w = window.chrome && window.chrome.webview;
        if (w) {
          w.postMessage({
            type: "plugin-log",
            text: [].map.call(arguments, function (a) {
              try {
                return typeof a === "string" ? a : JSON.stringify(a);
              } catch (e) {
                return String(a);
              }
            }).join(" "),
          });
        }
      } catch (e) {}
      try {
        console.log.apply(
          console,
          ["%c Allcords ", "background:#f2f2f2;color:#0e0e0e;border-radius:3px;font-weight:600"].concat(
            [].slice.call(arguments)
          )
        );
      } catch (e) {}
    },
    // Register a plugin. `start(api)` runs once Discord is ready, unless
    // `enabled` is false, or `waitForApp` is false (runs at DOMContentLoaded).
    definePlugin: function (def) {
      def = def || {};
      if (def.enabled === undefined) def.enabled = true;
      plugins.push(def);
      if (!def.enabled) return def;
      var run = function () {
        try {
          if (typeof def.start === "function") def.start(api);
        } catch (e) {
          console.error("[Allcords plugin " + (def.name || "?") + "]", e);
          api.log("plugin " + (def.name || "?") + " a plante au demarrage :", (e && e.message) || e);
        }
      };
      if (def.waitForApp === false) {
        if (document.documentElement) run();
        else document.addEventListener("DOMContentLoaded", run, { once: true });
      } else {
        api.onApp(run);
      }
      return def;
    },
  };

  window.Allcords = api;
})();
