// The underlying engine starts dynamic plugins only after its modules are ready.
var statuses = window.AllcordsTypedPluginStatus = Object.create(null);
plugins.forEach(function(p) { statuses[p.name] = p.error || "pending"; });
Promise.resolve(window.Vencord.Webpack.onceReady).then(function() {
  var loader = window.Vencord.Api.UserPlugins;
  plugins.forEach(function(p) {
    if (p.error) return;
    try {
      statuses[p.name] = loader.loadAndRegisterPlugin(p) ? "loaded" : "Le moteur a refusé le plugin. Consultez la console.";
    } catch (e) {
      statuses[p.name] = String(e.message || e);
    }
  });
}).catch(function(e) { console.error("[Allcords TSX]", e); });
