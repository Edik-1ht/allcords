// window.AllcordsPluginsFolder: the bridge between the mod's "User Plugins" page
// and Allcords (browser.rs). check/open/reload the plugins folder, list its
// plugins, turn one on or off, and draw that list with its buttons.
(function () {
  var w = window.chrome && window.chrome.webview;
  if (!w || window.AllcordsPluginsFolder) return;
  var n = 0,
    pending = {};
  w.addEventListener("message", function (e) {
    var d = e.data;
    if (d && d.type === "plugins-folder" && pending[d.nonce]) {
      pending[d.nonce](d.files !== undefined ? d : d.status);
      delete pending[d.nonce];
    }
  });
  function send(action, file) {
    return new Promise(function (ok, ko) {
      var k = ++n;
      pending[k] = ok;
      var msg = { type: "plugins-folder", action: action, nonce: k };
      if (file) msg.file = file;
      w.postMessage(msg);
      setTimeout(function () {
        if (pending[k]) {
          delete pending[k];
          ko(new Error("Allcords ne répond pas"));
        }
      }, 5000);
    });
  }
  function inCall() {
    try {
      return !!window.Vencord.Webpack.Common.SelectedChannelStore.getVoiceChannelId();
    } catch (e) {
      return false;
    }
  }
  function reload() {
    if (inCall() && !confirm("Tu es en appel vocal : appliquer le changement rouvre le compte et te déconnecte de l'appel. Continuer ?")) {
      return Promise.resolve("cancelled");
    }
    return send("reload");
  }
  function el(tag, style, text) {
    var e = document.createElement(tag);
    if (style) e.style.cssText = style;
    if (text !== undefined) e.textContent = text;
    return e;
  }
  // Plugins switched since the account was opened, by name without ".disabled":
  // applied together when the user clicks "Redémarrer Discord".
  var changed = {};
  function base(file) {
    return String(file).replace(/\.disabled(?=\.[^.]+$|$)/i, "").toLowerCase();
  }
  function changes() {
    return Object.keys(changed).filter(function (k) { return changed[k]; }).length;
  }
  // Draws the plugins of the folder, each with an On/Off button, into `root`.
  function render(root) {
    root.textContent = "";
    root.appendChild(el("div", "color:var(--text-muted);font-size:13px;padding:8px 0", "Chargement…"));
    send("list").then(
      function (d) {
        root.textContent = "";
        var files = (d && d.files) || [];
        var on = files.filter(function (f) { return f.enabled && !f.error; }).length;
        root.appendChild(
          el(
            "div",
            "font-weight:600;font-size:12px;text-transform:uppercase;letter-spacing:.02em;color:var(--header-secondary);margin:0 0 8px",
            "Plugins Allcords (" + on + " actif" + (on > 1 ? "s" : "") + " sur " + files.length + ")"
          )
        );
        var count = changes();
        if (count) {
          var bar = el(
            "div",
            "display:flex;justify-content:space-between;align-items:center;gap:12px;padding:10px 14px;margin:0 0 10px;border-radius:8px;background:var(--background-tertiary,#1e1f22);border:1px solid var(--brand-500,#5865f2)"
          );
          bar.appendChild(
            el("div", "font-size:13px;color:var(--header-primary)",
              count + (count > 1 ? " changements" : " changement") + " en attente : redémarre Discord pour les appliquer.")
          );
          var restart = el(
            "button",
            "flex:none;cursor:pointer;border:0;border-radius:6px;padding:7px 14px;font-weight:600;font-size:13px;background:var(--brand-500,#5865f2);color:#fff",
            "Redémarrer Discord"
          );
          restart.onclick = function () {
            restart.disabled = true;
            restart.textContent = "Redémarrage…";
            reload().then(function (r) {
              if (r === "cancelled") {
                restart.disabled = false;
                restart.textContent = "Redémarrer Discord";
              }
            }, function () {
              restart.disabled = false;
              restart.textContent = "Erreur, réessaie";
            });
          };
          bar.appendChild(restart);
          root.appendChild(bar);
        }
        if (!files.length) {
          root.appendChild(el("div", "color:var(--text-muted);font-size:13px;padding:4px 0 12px", "Aucun plugin .js, .ts, .tsx ou .jsx dans le dossier."));
          return;
        }
        files.forEach(function (f) {
          var row = el(
            "div",
            "display:flex;justify-content:space-between;align-items:center;gap:12px;padding:10px 14px;margin-bottom:6px;border-radius:8px;background:var(--background-secondary);border:1px solid var(--background-modifier-accent);opacity:" + (f.enabled ? "1" : ".7")
          );
          var info = el("div", "min-width:0");
          info.appendChild(el("div", "font-weight:600;color:var(--header-primary)", f.name || f.file));
          if (f.description) info.appendChild(el("div", "font-size:13px;color:var(--text-muted)", f.description));
          info.appendChild(el("div", "font-size:11px;color:var(--text-muted);opacity:.7;font-family:var(--font-code)", f.file));
          var status = window.AllcordsTypedPluginStatus && window.AllcordsTypedPluginStatus[f.file];
          var error = f.error || (f.enabled && status && status !== "loaded" && status !== "pending" ? status : null);
          if (changed[base(f.file)]) {
            info.appendChild(el("div", "font-size:12px;font-weight:600;color:var(--text-brand,#949cf7)",
              f.enabled ? "Sera activé au redémarrage" : "Sera désactivé au redémarrage"));
          }
          if (error) info.appendChild(el("div", "font-size:12px;color:var(--text-danger,#ed4245);overflow-wrap:anywhere", error));
          else if (f.typed && f.enabled) info.appendChild(el("div", "font-size:12px;color:var(--text-muted)", status === "loaded" ? "Chargé par le moteur" : status === "pending" ? "En attente du moteur" : "Prêt à compiler au rechargement"));
          var btn = el(
            "button",
            "flex:none;cursor:pointer;border:0;border-radius:6px;padding:7px 14px;font-weight:600;font-size:13px;" +
              (f.enabled
                ? "background:var(--button-secondary-background,#4e5058);color:var(--white-500,#fff)"
                : "background:var(--brand-500,#5865f2);color:#fff"),
            f.enabled ? "Désactiver" : "Activer"
          );
          if (f.error && !f.enabled) btn.disabled = true;
          btn.onclick = function () {
            btn.disabled = true;
            btn.textContent = "…";
            send("toggle", f.file).then(function (status) {
              if (status !== "ok") {
                btn.disabled = false;
                btn.textContent = "Erreur";
                return;
              }
              // Applied with the others when the user restarts Discord.
              changed[base(f.file)] = !changed[base(f.file)];
              render(root);
            }, function () {
              btn.disabled = false;
              btn.textContent = "Erreur";
            });
          };
          row.appendChild(info);
          row.appendChild(btn);
          root.appendChild(row);
        });
      },
      function () {
        root.textContent = "";
        root.appendChild(el("div", "color:var(--text-muted);font-size:13px", "Liste des plugins indisponible."));
      }
    );
  }
  window.AllcordsPluginsFolder = {
    check: function () { return send("check"); },
    open: function () { return send("open"); },
    reload: reload,
    list: function () { return send("list"); },
    toggle: function (file) { return send("toggle", file); },
    render: render,
  };
})();
