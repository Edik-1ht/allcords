//! Publishing tool for Allcords updates (run by tools\publish.ps1).
//!
//!   allcords-publish init <github:owner/repo | https://base-url>
//!       Creates the signing key (once) and records where releases are published.
//!   allcords-publish release "<notes>"
//!       Signs target\release\allcords.exe and writes release\<version>\
//!       (Allcords.exe + latest.json), ready to upload.
//!
//! The private key stays in %USERPROFILE%\.allcords\update-signing-key.txt: never
//! share it, and keep a backup. Without it, no further update can be published.

#[path = "../signing.rs"]
mod signing;

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn key_path() -> Result<PathBuf> {
    Ok(PathBuf::from(env::var_os("USERPROFILE").context("USERPROFILE introuvable")?)
        .join(".allcords")
        .join("update-signing-key.txt"))
}

fn read_trimmed(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default().trim().to_owned()
}

fn download_url(source: &str, version: &str) -> Result<String> {
    let source = source.trim();
    if let Some(repo) = source.strip_prefix("github:") {
        let repo = repo.trim().trim_matches('/');
        ensure!(repo.split('/').count() == 2, "Format attendu : github:pseudo/depot");
        return Ok(format!("https://github.com/{repo}/releases/download/v{version}/Allcords.exe"));
    }
    ensure!(
        source.starts_with("https://") || source.starts_with("http://127.0.0.1:"),
        "La source doit être github:pseudo/depot ou une adresse https://"
    );
    Ok(format!("{}/{version}/Allcords.exe", source.trim_end_matches('/')))
}

fn init(source: &str) -> Result<()> {
    download_url(source, "0.0.0")?;
    let key_path = key_path()?;
    let private = if key_path.exists() {
        println!("Clé de signature existante conservée : {}", key_path.display());
        signing::unhex(&read_trimmed(&key_path))?
    } else {
        let (private, _) = signing::generate()?;
        fs::create_dir_all(key_path.parent().unwrap())?;
        fs::write(&key_path, signing::hex(&private))?;
        println!("Clé de signature créée : {}", key_path.display());
        println!("  -> Fais-en une copie de sauvegarde et ne la partage jamais.");
        private
    };
    let public = signing::public_from_private(&private)?;
    fs::write(crate_dir().join("update-public-key.txt"), signing::hex(&public))?;
    fs::write(crate_dir().join("update-source.txt"), source.trim())?;
    println!("Source des mises à jour : {}", source.trim());
    println!("Recompile Allcords : les versions suivantes se mettront à jour toutes seules.");
    Ok(())
}

/// `release "<notes>" [--en "<notes in English>"] [<source>]`, split into its three parts.
/// The order of the two free arguments is kept: notes first, source second.
fn parse_release_args(args: &[String]) -> (String, String, Option<String>) {
    let (mut notes_en, mut libres) = (String::new(), Vec::new());
    let mut reste = args.iter();
    while let Some(arg) = reste.next() {
        match arg.as_str() {
            "--en" => notes_en = reste.next().cloned().unwrap_or_default(),
            _ => libres.push(arg.clone()),
        }
    }
    let mut libres = libres.into_iter();
    (libres.next().unwrap_or_default(), notes_en, libres.next())
}

fn release(notes: &str, notes_en: &str, source_override: Option<&str>) -> Result<()> {
    let key_path = key_path()?;
    ensure!(key_path.exists(), "Pas de clé de signature : lance d’abord « init ».");
    let private = signing::unhex(&read_trimmed(&key_path))?;
    let public_hex = signing::hex(&signing::public_from_private(&private)?);
    ensure!(
        read_trimmed(&crate_dir().join("update-public-key.txt")) == public_hex,
        "update-public-key.txt ne correspond pas à ta clé de signature."
    );
    let source = match source_override {
        Some(source) => source.to_owned(),
        None => read_trimmed(&crate_dir().join("update-source.txt")),
    };
    ensure!(!source.is_empty(), "Pas de source : lance d’abord « init ».");

    let exe_path = crate_dir().join("target").join("release").join("allcords.exe");
    let exe = fs::read(&exe_path).with_context(|| format!("{} introuvable", exe_path.display()))?;
    // The published exe must carry the same public key, or its users could never
    // install the next update.
    if !exe.windows(public_hex.len()).any(|w| w == public_hex.as_bytes()) {
        bail!("allcords.exe ne contient pas la clé publique : recompile-le après « init ».");
    }

    let digest = signing::hex(&signing::sha256(&exe)?);
    let signature = signing::sign(&private, &signing::release_message(VERSION, &digest))?;
    signing::verify(
        &signing::public_from_private(&private)?,
        &signing::release_message(VERSION, &digest),
        &signature,
    )?;
    let mut manifest = serde_json::json!({
        "version": VERSION,
        "url": download_url(&source, VERSION)?,
        "sha256": digest,
        "size": exe.len(),
        "notes": notes,
        "signature": signing::hex(&signature),
    });
    // English notes, for whoever announces the release in English (the Telegram channel
    // reads this field). Left out entirely when there are none, rather than written empty.
    if !notes_en.trim().is_empty() {
        manifest["notes_en"] = serde_json::Value::String(notes_en.to_owned());
    }

    let out = crate_dir().parent().unwrap().join("release").join(VERSION);
    fs::create_dir_all(&out)?;
    fs::write(out.join("Allcords.exe"), &exe)?;
    fs::write(out.join("latest.json"), serde_json::to_string_pretty(&manifest)?)?;
    println!("Version {VERSION} signée : {}", out.display());
    Ok(())
}

/// Checks what users really get: downloads latest.json and the exe from the site,
/// then verifies size, SHA-256 and signature with the app's public key.
fn check(expected: Option<&str>) -> Result<()> {
    let source = read_trimmed(&crate_dir().join("update-source.txt"));
    ensure!(source.starts_with("https://"), "Source https:// attendue dans update-source.txt.");
    let base = source.trim_end_matches('/');
    let public = signing::unhex(&read_trimmed(&crate_dir().join("update-public-key.txt")))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(300)))
        // The site leaves this check out of its download statistics.
        .user_agent("Allcords-publish-check")
        .build()
        .into();
    // Cache-busting query: a CDN copy must not hide what is really published.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
    let text = agent
        .get(&format!("{base}/latest.json?check={stamp}"))
        .call()?
        .body_mut()
        .read_to_string()?;
    let manifest: serde_json::Value = serde_json::from_str(&text)?;
    let field = |name: &str| -> Result<String> {
        Ok(manifest[name].as_str().with_context(|| format!("champ {name} manquant"))?.to_owned())
    };
    let version = field("version")?;
    if let Some(expected) = expected {
        ensure!(version == expected, "Le site annonce {version}, attendu {expected}.");
    }
    let url = field("url")?;
    let exe = agent
        .get(&url)
        .call()?
        .body_mut()
        .with_config()
        .limit(400 * 1024 * 1024)
        .read_to_vec()?;
    ensure!(
        exe.len() as u64 == manifest["size"].as_u64().unwrap_or(0),
        "Taille différente de latest.json."
    );
    let digest = signing::hex(&signing::sha256(&exe)?);
    ensure!(digest == field("sha256")?, "SHA-256 différent de latest.json.");
    signing::verify(
        &public,
        &signing::release_message(&version, &digest),
        &signing::unhex(&field("signature")?)?,
    )?;
    println!("OK : {version} en ligne, téléchargement complet, signature valide ({url}).");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("init") if args.len() == 2 => init(&args[1]),
        Some("release") => {
            let (notes, notes_en, source) = parse_release_args(&args[1..]);
            release(&notes, &notes_en, source.as_deref())
        }
        Some("check") => check(args.get(1).map(String::as_str)),
        Some("version") => {
            println!("{VERSION}");
            Ok(())
        }
        _ => bail!(
            "Usage : allcords-publish init <github:pseudo/depot> | release \"<notes>\" [--en \"<notes en anglais>\"]"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_release_args;

    fn mots(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn english_notes_are_read_without_disturbing_the_others() {
        let (notes, en, source) = parse_release_args(&mots(&["Ce qui change", "--en", "What changed"]));
        assert_eq!((notes.as_str(), en.as_str(), source), ("Ce qui change", "What changed", None));

        // The source stays the second free argument, wherever --en sits.
        let (notes, en, source) = parse_release_args(&mots(&["FR", "--en", "EN", "github:a/b"]));
        assert_eq!((notes.as_str(), en.as_str()), ("FR", "EN"));
        assert_eq!(source.as_deref(), Some("github:a/b"));

        let (notes, en, source) = parse_release_args(&mots(&["--en", "EN", "FR", "github:a/b"]));
        assert_eq!((notes.as_str(), en.as_str()), ("FR", "EN"));
        assert_eq!(source.as_deref(), Some("github:a/b"));

        // No --en at all, and --en with nothing after it: no English notes, nothing lost.
        let (notes, en, _) = parse_release_args(&mots(&["FR"]));
        assert_eq!((notes.as_str(), en.as_str()), ("FR", ""));
        let (notes, en, _) = parse_release_args(&mots(&["FR", "--en"]));
        assert_eq!((notes.as_str(), en.as_str()), ("FR", ""));
        let (notes, en, source) = parse_release_args(&[]);
        assert_eq!((notes.as_str(), en.as_str(), source), ("", "", None));
    }
}
