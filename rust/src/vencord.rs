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

/// `window.AllcordsPluginsFolder`: check/open/reload the user plugins folder, list
/// its plugins and turn one on or off, through Allcords (browser.rs).
const PLUGINS_FOLDER_JS: &str = include_str!("vencord/plugins-folder.js");

/// Hands the translation plugins' requests to Allcords (translate.rs): Discord's
/// CSP refuses them in the page.
const TRANSLATE_BRIDGE_JS: &str = include_str!("vencord/translate-bridge.js");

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
    let base = format!(
        "{PLUGINS_FOLDER_JS}\n{TRANSLATE_BRIDGE_JS}\n{}",
        build_script(BROWSER_CSS, BROWSER_JS)
    );
    let plugins = user_plugins(plugins_dir);
    if plugins.is_empty() {
        base
    } else {
        format!("{base}\n{ALLCORDS_API}\n{plugins}")
    }
}

/// A plugin's entry point and whether it uses the native TS/JSX compiler.
fn plugin_entry(path: &Path) -> Option<(std::path::PathBuf, bool)> {
    let kind = std::fs::symlink_metadata(path).ok()?.file_type();
    let name = path.file_name()?.to_str()?;
    if kind.is_dir() {
        return crate::tsx::folder_entry(path).map(|entry| (entry, true));
    }
    if !kind.is_file() { return None; }
    if crate::tsx::is_source(name) { return Some((path.to_path_buf(), true)); }
    if name.to_ascii_lowercase().ends_with(".js") { return Some((path.to_path_buf(), false)); }
    None
}

fn is_disabled(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".disabled") || lower.contains(".disabled.")
}

fn plugin_paths(dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path())
        .filter(|path| plugin_entry(path).is_some()).collect();
    paths.sort_by_key(|path| path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase());
    paths
}

/// Fingerprint of the folder: every file with its size and date. Compiling a
/// TypeScript plugin costs real time, and a profile is opened again and again.
fn folder_stamp(dir: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut walk = vec![dir.to_path_buf()];
    while let Some(current) = walk.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                walk.push(entry.path());
                continue;
            }
            let time = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis());
            parts.push(format!("{}|{}|{time}", entry.path().display(), meta.len()));
        }
    }
    parts.sort();
    parts.join("\n")
}

/// The user plugins, built once and kept until a file in the folder changes.
fn user_plugins(dir: &Path) -> String {
    static CACHE: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);
    let stamp = folder_stamp(dir);
    if let Ok(cache) = CACHE.lock()
        && let Some((seen, script)) = cache.as_ref()
        && *seen == stamp
    {
        return script.clone();
    }
    let script = build_user_plugins(dir);
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((stamp, script.clone()));
    }
    script
}

/// Load existing JavaScript plugins and compile TypeScript/JSX entries locally.
fn build_user_plugins(dir: &Path) -> String {
    let mut out = String::new();
    let mut compiled = Vec::new();
    for path in plugin_paths(dir) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("plugin");
        if is_disabled(name) { continue; }
        let Some((entry, typed)) = plugin_entry(&path) else { continue };
        if typed {
            compiled.push(crate::tsx::compile_plugin(&path));
        } else if let Ok(code) = std::fs::read_to_string(entry) {
            // The file name only goes in a line comment and in a JSON string, so a name
            // with quotes or line breaks cannot break the script for every plugin.
            let comment = name.replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ");
            let label = serde_json::to_string(&format!("[Allcords plugin {name}]")).unwrap_or_else(|_| "\"[Allcords plugin]\"".into());
            out.push_str(&format!("\n// plugin: {comment}\ntry{{\n{code}\n}}catch(e){{console.error({label},e);}}\n"));
        }
    }
    if !compiled.is_empty() {
        let data = serde_json::to_string(&compiled).unwrap_or_else(|_| "[]".into());
        out.push_str(&format!("\n;(function(){{var plugins={data};\n{}}})();\n", include_str!("vencord/typed-plugins.js")));
    }
    out
}

/// One string field (`name: "..."`) of a plugin's definition, for the plugins list.
fn plugin_field(code: &str, key: &str) -> Option<String> {
    let mut rest = code;
    while let Some(i) = rest.find(key) {
        let before = rest[..i].chars().next_back();
        let after = rest[i + key.len()..].trim_start();
        rest = &rest[i + key.len()..];
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let Some(after) = after.strip_prefix(':') else { continue };
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|c| matches!(c, '"' | '\'' | '`')) else { continue };
        let body = &after[1..];
        if let Some(end) = body.find(quote) {
            let value: String = body[..end].chars().take(200).collect();
            if !value.trim().is_empty() {
                return Some(value);
            }
        }
    }
    None
}

/// Every supported plugin file or folder, including disabled and invalid sources.
pub fn list_plugins(dir: &Path) -> Vec<serde_json::Value> {
    plugin_paths(dir).into_iter().filter_map(|path| {
        let file = path.file_name()?.to_str()?;
        let (entry, typed) = plugin_entry(&path)?;
        let code = std::fs::read_to_string(&entry).unwrap_or_default();
        let error = if typed { crate::tsx::compile_plugin(&path).error } else { None };
        Some(serde_json::json!({
            "file": file,
            "enabled": !is_disabled(file),
            "typed": typed,
            "name": plugin_field(&code, "name"),
            "description": plugin_field(&code, "description"),
            "error": error,
        }))
    }).collect()
}

/// What a plugin's own `api.log(...)` wrote, kept next to the plugins folder.
///
/// Allcords runs without DevTools, so a plugin author has no console: this file
/// is the only place their plugin can say what it did. It is capped, and a line
/// can neither be split nor run away with the file.
pub fn append_plugin_log(plugins_dir: &Path, line: &str) {
    let Some(dir) = plugins_dir.parent() else { return };
    let path = dir.join("plugin.log");
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let clean: String = line
        .chars()
        .filter(|c| !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        .take(2000)
        .collect();
    if clean.trim().is_empty() {
        return;
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "[{seconds}] {clean}");
    }
}

/// Toggle a file or folder without changing its source content.
pub fn toggle_plugin(dir: &Path, file: &str) -> &'static str {
    if file.is_empty() || file.len() > 200 || file.contains(['/', '\\', ':']) || file.starts_with('.') {
        return "error";
    }
    let from = dir.join(file);
    if plugin_entry(&from).is_none() { return "error"; }
    let lower = file.to_ascii_lowercase();
    let new_name = if from.is_dir() {
        if lower.ends_with(".disabled") { file[..file.len()-9].to_string() }
        else { format!("{file}.disabled") }
    } else {
        let Some((stem, ext)) = file.rsplit_once('.') else { return "error" };
        if stem.to_ascii_lowercase().ends_with(".disabled") {
            format!("{}.{ext}", &stem[..stem.len()-9])
        } else { format!("{stem}.disabled.{ext}") }
    };
    let to = dir.join(new_name);
    if to.exists() { return "error"; }
    if std::fs::rename(from, to).is_ok() { "ok" } else { "error" }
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
        "allcords-autocorrect.js",
        include_str!("vencord/house/allcords-autocorrect.js"),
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
        // Reload Plugins reopens the account; the list shows the Allcords plugins.
        assert!(BROWSER_JS.contains("window.AllcordsPluginsFolder.reload()"));
        assert!(BROWSER_JS.contains("window.AllcordsPluginsFolder.render(e)"));
        assert!(PLUGINS_FOLDER_JS.contains("send(\"toggle\", f.file)"));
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
        // The translation plugins reach their services through Allcords (translate.rs).
        assert!(injection(Path::new("does-not-exist-allcords-test")).contains(TRANSLATE_BRIDGE_JS));
        assert!(BROWSER_JS.contains("translate.googleapis.com/translate_a/single"));
        // BigFileUpload works without the desktop app helpers.
        assert!(BROWSER_JS.contains("HK=VencordNative.pluginHelpers.BigFileUpload||"));
        assert!(BROWSER_JS.contains("upload.gofile.io/uploadfile"));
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

    #[test]
    fn the_cache_follows_a_changed_plugin() {
        let dir = std::env::temp_dir().join(format!("allcords-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.js"), "window.__v=1;").unwrap();
        assert!(user_plugins(&dir).contains("window.__v=1;"));
        // The same folder, untouched: the same script, without compiling again.
        assert!(user_plugins(&dir).contains("window.__v=1;"));
        // Same length, new content: the date alone has to invalidate the cache.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("a.js"), "window.__v=2;").unwrap();
        let script = user_plugins(&dir);
        assert!(script.contains("window.__v=2;"), "{script}");
        assert!(!script.contains("window.__v=1;"), "ancienne version encore servie");
        // A new file is picked up too.
        std::fs::write(dir.join("b.js"), "window.__w=1;").unwrap();
        assert!(user_plugins(&dir).contains("window.__w=1;"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_quote_in_a_plugin_file_name_does_not_break_the_script() {
        let dir = std::env::temp_dir().join(format!("allcords-plugins-quote-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("it's.js"), "window.__q=1;").unwrap();
        let script = user_plugins(&dir);
        assert!(script.contains(r#"console.error("[Allcords plugin it's.js]",e)"#), "{script}");
        assert!(!script.contains("'[Allcords plugin"), "plus de chaîne entre apostrophes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugins_are_listed_and_switched_on_and_off() {
        let dir = std::env::temp_dir().join(format!("allcords-toggle-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.js"), "Allcords.definePlugin({ name: 'Alpha', description: \"First\" });").unwrap();
        std::fs::write(dir.join("b.disabled.js"), "Allcords.definePlugin({ username: 'x', name: `Beta` });").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let list = list_plugins(&dir);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["name"], "Alpha");
        assert_eq!(list[0]["description"], "First");
        assert_eq!(list[0]["enabled"], true);
        assert_eq!(list[1]["name"], "Beta");
        assert_eq!(list[1]["enabled"], false);
        assert_eq!(toggle_plugin(&dir, "a.js"), "ok");
        assert!(dir.join("a.disabled.js").is_file());
        assert_eq!(toggle_plugin(&dir, "b.disabled.js"), "ok");
        assert!(dir.join("b.js").is_file());
        for bad in ["../a.js", "notes.txt", "missing.js", "..\\x.js", ""] {
            assert_eq!(toggle_plugin(&dir, bad), "error", "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn typed_files_and_folders_are_discovered_and_loaded() {
        let dir = std::env::temp_dir().join(format!("allcords-typed-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Card")).unwrap();
        std::fs::write(dir.join("Alpha.tsx"), r#"import definePlugin from '@utils/types'; const text: string = "alpha"; export default definePlugin({ name: "Alpha", start(){ return <div>{text}</div>; } });"#).unwrap();
        std::fs::write(dir.join("Card/index.tsx"), r#"export default { name: "Card", start(){ return <span>Card</span>; } };"#).unwrap();
        std::fs::write(dir.join("Bad.tsx"), "export default <").unwrap();
        std::fs::write(dir.join("Off.disabled.tsx"), r#"export default { name: "Off" };"#).unwrap();
        std::fs::write(dir.join("types.d.ts"), "interface Props {}" ).unwrap();
        let list = list_plugins(&dir);
        assert_eq!(list.len(), 4);
        assert_eq!(list[0]["name"], "Alpha");
        assert_eq!(list[0]["error"], serde_json::Value::Null);
        assert!(list[1]["error"].is_string());
        assert_eq!(list[3]["enabled"], false);
        let script = user_plugins(&dir);
        assert!(script.contains("React.createElement"));
        assert!(script.contains("loadAndRegisterPlugin"));
        assert!(!script.contains("Off.disabled.tsx"));
        assert_eq!(toggle_plugin(&dir, "Alpha.tsx"), "ok");
        assert!(dir.join("Alpha.disabled.tsx").is_file());
        assert_eq!(toggle_plugin(&dir, "Card"), "ok");
        assert!(dir.join("Card.disabled/index.tsx").is_file());
        assert_eq!(toggle_plugin(&dir, "Card.disabled"), "ok");
        let _ = std::fs::remove_dir_all(&dir);
    }

}
