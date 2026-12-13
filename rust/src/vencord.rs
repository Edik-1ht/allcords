//! Optional client mod, injected into a profile's Discord when enabled.
//!
//! The mod engine is Nightcord's web build (a GPL-3.0 fork of Equicord, itself
//! built on Vencord), rebuilt by `tools/build_nightcord.py` without its mass-DM,
//! flood, token-import and server-clone plugins. It is bundled inside Allcords, so
//! nothing is downloaded or installed on the side, and injected as a document-start
//! script, patching Discord before the app loads. The core runs locally in the
//! account's own session; only optional plugins the user turns on (cloud sync,
//! AI, uploaders...) talk to outside services.

use std::path::Path;

/// Bundled at build time; shipped inside the executable.
const BROWSER_JS: &str = include_str!("vencord/browser.js");
const BROWSER_CSS: &str = include_str!("vencord/browser.css");
/// The build-free plugin API (`window.Allcords`), loaded after the engine.
const ALLCORDS_API: &str = include_str!("vencord/allcords-api.js");

/// `window.AllcordsPluginsFolder.check()/open()`: asks Allcords (browser.rs) to
/// check/create or open the user plugins folder; resolves with its status.
const PLUGINS_FOLDER_JS: &str = r#"(function(){var w=window.chrome&&window.chrome.webview;if(!w||window.AllcordsPluginsFolder)return;var n=0,p={};w.addEventListener('message',function(e){var d=e.data;if(d&&d.type==='plugins-folder'&&p[d.nonce]){p[d.nonce](d.status);delete p[d.nonce];}});function send(a){return new Promise(function(ok,ko){var k=++n;p[k]=ok;w.postMessage({type:'plugins-folder',action:a,nonce:k});setTimeout(function(){if(p[k]){delete p[k];ko(new Error('Allcords ne répond pas'));}},5000);});}window.AllcordsPluginsFolder={check:function(){return send('check');},open:function(){return send('open');}};})();"#;

/// A document-start script that applies the mod's CSS, then runs its build.
fn build_script(css: &str, js: &str) -> String {
    let css_json = serde_json::to_string(css).unwrap_or_else(|_| "\"\"".into());
    format!(
        "(function(){{try{{\
var c={css_json};\
var add=function(){{\
var s=document.getElementById('allcords-mod-css')||document.createElement('style');\
s.id='allcords-mod-css';s.textContent=c;\
(document.head||document.documentElement).appendChild(s);\
}};\
if(document.documentElement){{add();}}else{{document.addEventListener('DOMContentLoaded',add,{{once:true}});}}\
}}catch(e){{console.error('Allcords: CSS extensions',e);}}}})();\n{js}"
    )
}

/// The injection script for a profile with the extensions enabled.
///
/// The bundled engine runs first, then (only when the user has dropped any)
/// the Allcords plugin API and their own plugins from `plugins_dir`.
pub fn injection(plugins_dir: &Path) -> String {
    let base = format!("{PLUGINS_FOLDER_JS}\n{}", build_script(BROWSER_CSS, BROWSER_JS));
    let plugins = user_plugins(plugins_dir);
    if plugins.is_empty() {
        base
    } else {
        format!("{base}\n{ALLCORDS_API}\n{plugins}")
    }
}

/// Reads every `*.js` in the plugins folder (sorted, by name) and wraps each so
/// one failing plugin cannot stop the others. Returns an empty string when the
/// folder is missing or holds no plugins.
fn user_plugins(dir: &Path) -> String {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return String::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("js")))
        // A "*.disabled.js" file is off until the user renames it to "*.js".
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.to_ascii_lowercase().contains(".disabled."))
        })
        .collect();
    files.sort();
    let mut out = String::new();
    for path in files {
        let Ok(code) = std::fs::read_to_string(&path) else {
            continue;
        };
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("plugin")
            .replace(['\n', '\r', '*', '/'], " ");
        out.push_str(&format!(
            "\n// plugin: {name}\ntry{{\n{code}\n}}catch(e){{console.error('[Allcords plugin {name}]',e);}}\n"
        ));
    }
    out
}

/// Files seeded into the plugins folder on first run: the README, a template,
/// and the Allcords house plugins/themes. Name → contents.
const SEED_FILES: &[(&str, &str)] = &[
    ("README.txt", include_str!("vencord/plugins-readme.txt")),
    ("example.disabled.js", include_str!("vencord/plugin-example.js")),
    (
        "allcords-fin-et-net.js",
        include_str!("vencord/house/allcords-fin-et-net.js"),
    ),
    (
        "allcords-sans-distractions.disabled.js",
        include_str!("vencord/house/allcords-sans-distractions.disabled.js"),
    ),
    (
        "theme-allcords-noir.disabled.js",
        include_str!("vencord/house/theme-allcords-noir.disabled.js"),
    ),
];

/// Creates the user plugins folder and, the first time, seeds the README, a
/// template and the Allcords house plugins. Never overwrites existing files, so
/// a plugin the user edited, renamed or deleted stays as they left it.
pub fn prepare_plugins_dir(dir: &Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    for (name, contents) in SEED_FILES {
        let path = dir.join(name);
        if !path.exists() {
            let _ = std::fs::write(path, contents);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_injects_css_then_runs_the_build() {
        let script = build_script(".vc{color:red}", "window.Vencord=1;");
        // CSS goes in before the build, as a JSON string so odd characters are safe.
        assert!(script.contains(r#"var c=".vc{color:red}""#));
        assert!(script.trim_end().ends_with("window.Vencord=1;"));
        assert!(script.find("allcords-mod-css") < script.find("window.Vencord"));
    }

    #[test]
    fn the_build_is_bundled_and_initializes_itself() {
        assert!(BROWSER_JS.len() > 100_000, "le build doit être embarqué");
        assert!(BROWSER_CSS.contains("vc-"));
        // The browser build is a self-running IIFE, no separate loader needed.
        let missing = Path::new("does-not-exist-allcords-test");
        assert!(injection(missing).contains("var Vencord="));
        // With no user plugins, the Allcords API is not injected.
        assert!(!injection(missing).contains("window.Allcords = api"));
    }

    #[test]
    fn abusive_plugins_are_not_shipped() {
        for name in ["MassDM", "TokenImporter", "ServerCloner", "DMBomb", "FloodPanel"] {
            assert!(
                !BROWSER_JS.contains(&format!("k({{name:\"{name}\"")),
                "{name} ne doit pas être embarqué"
            );
        }
        assert!(!BROWSER_JS.contains("Paste your Discord tokens here"));
        assert!(!BROWSER_JS.contains("Multi-Account Rotation"));
        assert!(BROWSER_JS.contains("Allcords Settings"));
        // The plugins page talks to Allcords for its folder buttons.
        assert!(BROWSER_JS.contains("\"Vérifier\""));
        assert!(BROWSER_JS.contains("window.AllcordsPluginsFolder.open()"));
        // About section: no Contribute button; the DEV Team is Solo (@y04i).
        assert!(!BROWSER_JS.contains("text:\"Contribute\""));
        assert!(BROWSER_JS.contains("name:\"Solo\",username:\"@y04i\""));
        // About section links: Source Code -> GitHub, Website -> allcords.com.
        assert!(BROWSER_JS.contains("openExternal(\"https://github.com/Edik-1ht/allcords\")"));
        assert!(BROWSER_JS.contains("openExternal(\"https://allcords.com\")"));
        assert!(!BROWSER_JS.contains("openExternal(\"https://nightcord.st\")"));
        assert!(!BROWSER_JS.contains("name:\"QxChat\""));
        assert!(!BROWSER_JS.contains("qxchat-context-menu"));
        assert!(BROWSER_JS.contains("name:\"goy\",username:\"@g8yq\""));
        // First run on an account: every plugin off except Saved Messages, then the
        // local welcome message from the Allcords app.
        assert!(BROWSER_JS.contains("__allcords_defaults_v1__"));
        assert!(BROWSER_JS.contains("AllcordsOfficial:({"));
        assert!(BROWSER_JS.contains("allcords_official_opened_v1"));
        // Credits live only in the terms of use, not in the Allcords message.
        assert!(BROWSER_JS.contains("\"Made by **Solo** (@y04i).\""));
        assert!(!BROWSER_JS.contains("Plugin engine based on Nightcord"));
        // Discord stream limits (Nitro quality, bitrate cap) stay as Discord sets them.
        assert!(!BROWSER_JS.contains("getGoliveMaxQuality"));
        assert!(!BROWSER_JS.contains("x-google-max-bitrate=80000"));
        assert!(!BROWSER_JS.contains("name:\"WebScreenShare\""));
        assert!(!BROWSER_JS.contains("name:\"LimitlessScreenshare\""));
        assert!(!BROWSER_JS.contains("name:\"FakeNitro\""));
        assert!(!BROWSER_JS.contains("{{png:"), "images intégrées");
        assert!(injection(Path::new("does-not-exist-allcords-test")).starts_with(PLUGINS_FOLDER_JS));
    }

    #[test]
    fn user_plugins_are_wrapped_and_appended_after_the_api() {
        let dir = std::env::temp_dir().join(format!("allcords-plugins-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("b.js"), "window.__b=1;").unwrap();
        std::fs::write(dir.join("a.js"), "window.__a=1;").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        std::fs::write(dir.join("c.disabled.js"), "window.__c=1;").unwrap();
        let script = injection(&dir);
        assert!(!script.contains("window.__c=1;"), "les *.disabled.js ne sont pas chargés");
        assert!(script.contains("window.Allcords = api"), "API injectée quand il y a des plugins");
        // Sorted by name: a before b; each wrapped in try/catch.
        assert!(script.find("window.__a=1;") < script.find("window.__b=1;"));
        assert!(script.contains("[Allcords plugin a.js]"));
        assert!(!script.contains("plugin: notes.txt"), "les non-.js sont ignorés");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
