// Translation bridge for the mod's Translate and MessageTranslate plugins.
// Discord's Content-Security-Policy (connect-src) blocks the page from reaching
// translation services, so a GET to one of them is handed to Allcords
// (browser.rs -> translate.rs), which fetches it and sends the answer back.
// Any other request goes through the normal fetch, under Discord's CSP.
(function () {
  var w = window.chrome && window.chrome.webview;
  if (!w || window.__allcordsTranslateBridge || location.origin !== "https://discord.com" || window !== window.top) return;
  window.__allcordsTranslateBridge = true;
  var HOSTS = {
    "clients5.google.com": 1,
    "translate.googleapis.com": 1,
    "translate-pa.googleapis.com": 1,
    "api.mymemory.translated.net": 1
  };
  var original = window.fetch.bind(window);
  var n = 0,
    pending = {};
  w.addEventListener("message", function (e) {
    var d = e.data;
    if (d && d.type === "translate-fetch" && pending[d.nonce]) {
      pending[d.nonce](d);
      delete pending[d.nonce];
    }
  });
  function target(input, init) {
    try {
      if (init && init.method && String(init.method).toUpperCase() !== "GET") return null;
      if (typeof Request !== "undefined" && input instanceof Request && input.method !== "GET") return null;
      var url = new URL(typeof input === "string" ? input : input.url || String(input), location.href);
      return url.protocol === "https:" && HOSTS[url.hostname] ? url.href : null;
    } catch (e) {
      return null;
    }
  }
  window.fetch = function (input, init) {
    var url = target(input, init);
    if (!url) return original(input, init);
    return new Promise(function (ok, ko) {
      var k = ++n;
      pending[k] = function (d) {
        if (d.error) return ko(new TypeError("Allcords: " + d.error));
        ok(new Response(d.body || "", {
          status: d.status || 200,
          headers: { "Content-Type": d.contentType || "application/json; charset=utf-8" }
        }));
      };
      w.postMessage({ type: "translate-fetch", nonce: k, url: url });
      setTimeout(function () {
        if (pending[k]) {
          delete pending[k];
          ko(new TypeError("Allcords: la traduction ne répond pas"));
        }
      }, 15000);
    });
  };
})();
