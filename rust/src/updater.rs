//! One-click updates, like Discord: Allcords checks for a newer version in the
//! background, the header shows an update button, and a click downloads the new
//! Allcords.exe, checks its SHA-256 and its signature, swaps it in and restarts.
//!
//! Accounts, sessions and settings live in %LOCALAPPDATA%\Allcords, apart from the
//! exe, so an update never touches them. Allcords closes the normal way first, so
//! every account saves what it has open.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use tao::event_loop::EventLoopProxy;

use crate::{Event, signing};

/// Where releases are published: `github:owner/repo`, or an https base URL that
/// holds latest.json. Empty: updates are off. Written by the publish tool.
const SOURCE: &str = include_str!("../update-source.txt");
/// Public half of the signing key, in hex. Empty: updates are off.
const PUBLIC_KEY: &str = include_str!("../update-public-key.txt");
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const FIRST_CHECK: Duration = Duration::from_secs(20);
const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
const MAX_SIZE: u64 = 400 * 1024 * 1024;
pub const OLD_EXE: &str = "Allcords.old.exe";

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub notes: String,
    pub signature: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Available,
    Downloading(u8),
    Ready,
    Failed,
}

pub fn manifest_url(source: &str) -> Option<String> {
    let source = source.trim();
    if let Some(repo) = source.strip_prefix("github:") {
        let repo = repo.trim().trim_matches('/');
        return (repo.split('/').count() == 2)
            .then(|| format!("https://github.com/{repo}/releases/latest/download/latest.json"));
    }
    source
        .starts_with("https://")
        .then(|| format!("{}/latest.json", source.trim_end_matches('/')))
}

fn public_key() -> Option<Vec<u8>> {
    signing::unhex(PUBLIC_KEY).ok().filter(|key| !key.is_empty())
}

/// Local test server (http://127.0.0.1:PORT), for checking an update end to end
/// before publishing it. The signature is still required.
fn local_test_source() -> Option<String> {
    std::env::var("ALLCORDS_UPDATE_SOURCE")
        .ok()
        .filter(|url| url.starts_with("http://127.0.0.1:"))
        .map(|url| url.trim_end_matches('/').to_owned())
}

fn source() -> Option<String> {
    local_test_source()
        .map(|base| format!("{base}/latest.json"))
        .or_else(|| manifest_url(SOURCE))
}

fn allowed_download(url: &str) -> bool {
    url.starts_with("https://") || local_test_source().is_some_and(|base| url.starts_with(&base))
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse().ok();
    Some((next()?, next()?, next().unwrap_or(0)))
}

/// `1.2` or `1.2.3`, each part 1 to 6 digits.
fn plain_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    (2..=3).contains(&parts.len())
        && parts.iter().all(|p| (1..=6).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20 * 60)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .user_agent(format!("Allcords/{CURRENT}"))
        .build()
        .into()
}

fn fetch(url: &str) -> Result<Option<Release>> {
    let text = agent()
        .get(url)
        .call()?
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_string()?;
    let release: Release = serde_json::from_str(&text)?;
    // The version also names the downloaded file: digits and dots only.
    ensure!(plain_version(&release.version), "Numéro de version invalide.");
    if !is_newer(&release.version, CURRENT) {
        return Ok(None);
    }
    ensure!(allowed_download(&release.url), "Adresse de téléchargement non sécurisée.");
    ensure!(release.size > 0 && release.size <= MAX_SIZE, "Taille de mise à jour invalide.");
    Ok(Some(release))
}

/// Checks soon after start, then every 30 minutes, for the whole session.
pub fn spawn_checker(proxy: EventLoopProxy<Event>) {
    let Some(url) = source() else { return };
    if public_key().is_none() {
        return;
    }
    std::thread::Builder::new()
        .name("allcords-update-check".into())
        .spawn(move || {
            std::thread::sleep(FIRST_CHECK);
            let mut seen = String::new();
            loop {
                if let Ok(Some(release)) = fetch(&url)
                    && release.version != seen
                {
                    seen = release.version.clone();
                    if proxy.send_event(Event::UpdateAvailable(release)).is_err() {
                        return;
                    }
                }
                std::thread::sleep(CHECK_EVERY);
            }
        })
        .ok();
}

/// Downloads and checks the new exe in the background.
pub fn spawn_download(release: Release, folder: PathBuf, proxy: EventLoopProxy<Event>) {
    std::thread::Builder::new()
        .name("allcords-update-download".into())
        .spawn(move || {
            let result = download(&release, &folder, &proxy).map_err(|e| format!("{e:#}"));
            let _ = proxy.send_event(Event::UpdateDownloaded(release.version, result));
        })
        .ok();
}

fn download(release: &Release, folder: &Path, proxy: &EventLoopProxy<Event>) -> Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let target = folder.join(format!("Allcords-{}.exe", release.version));
    let partial = target.with_extension("part");
    let mut response = agent().get(&release.url).call()?;
    let mut reader = response.body_mut().with_config().limit(MAX_SIZE).reader();
    let mut bytes = Vec::with_capacity(release.size as usize);
    let mut buffer = vec![0u8; 256 * 1024];
    let mut last = 0u8;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read]);
        ensure!(bytes.len() as u64 <= release.size, "Le fichier téléchargé est trop grand.");
        let percent = (bytes.len() as u64 * 100 / release.size) as u8;
        if percent != last {
            last = percent;
            let _ = proxy.send_event(Event::UpdateProgress(release.version.clone(), percent));
        }
    }
    check(release, &bytes, &public_key().context("Mises à jour désactivées.")?)?;
    let mut file = std::fs::File::create(&partial)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&partial, &target)?;
    Ok(target)
}

/// The exe must be exactly the published one, signed with the Allcords key.
pub fn check(release: &Release, bytes: &[u8], public: &[u8]) -> Result<()> {
    ensure!(bytes.len() as u64 == release.size, "Téléchargement incomplet.");
    let digest = signing::hex(&signing::sha256(bytes)?);
    ensure!(
        digest.eq_ignore_ascii_case(release.sha256.trim()),
        "Le fichier téléchargé est corrompu."
    );
    ensure!(bytes.starts_with(b"MZ"), "Le fichier téléchargé n’est pas un programme Windows.");
    let message = signing::release_message(&release.version, &digest);
    signing::verify(public, &message, &signing::unhex(&release.signature)?)
}

/// Puts the new exe in place of the running one (Windows lets a running exe be
/// renamed, not overwritten) and starts it; it waits for this process to end.
pub fn install(downloaded: &Path) -> Result<()> {
    let current = std::env::current_exe()?;
    let old = current.with_file_name(OLD_EXE);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&current, &old).context("Impossible de remplacer Allcords.exe.")?;
    if let Err(error) = std::fs::copy(downloaded, &current) {
        let _ = std::fs::rename(&old, &current);
        bail!("Impossible d’installer la mise à jour : {error}");
    }
    let started = std::process::Command::new(&current)
        .arg("--after-update")
        .arg(std::process::id().to_string())
        .spawn();
    if let Err(error) = started {
        let _ = std::fs::remove_file(&current);
        let _ = std::fs::rename(&old, &current);
        bail!("Impossible de relancer Allcords : {error}");
    }
    let _ = std::fs::remove_file(downloaded);
    Ok(())
}

/// Started by an update: wait for the previous Allcords to finish closing, then
/// remove its old exe. Returns true when this start follows an update.
pub fn after_update() -> bool {
    let mut args = std::env::args().skip(1);
    let pid = match (args.next().as_deref(), args.next()) {
        (Some("--after-update"), Some(pid)) => pid.parse::<u32>().ok(),
        _ => return cleanup_old(),
    };
    if let Some(pid) = pid {
        use windows::Win32::{
            Foundation::CloseHandle,
            System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        };
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(process, 60_000);
                let _ = CloseHandle(process);
            }
        }
    }
    cleanup_old();
    true
}

fn cleanup_old() -> bool {
    if let Ok(current) = std::env::current_exe() {
        let old = current.with_file_name(OLD_EXE);
        for _ in 0..20 {
            if !old.exists() || std::fs::remove_file(&old).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("3.10.1", "3.10.0"));
        assert!(is_newer("3.11.0", "3.9.9"));
        assert!(is_newer("v4.0", "3.99.99"));
        assert!(!is_newer("3.10.0", "3.10.0"));
        assert!(!is_newer("3.9.10", "3.10.0"));
        assert!(!is_newer("abc", "3.10.0"));
    }

    #[test]
    fn only_plain_versions_name_the_download() {
        for ok in ["3.12.9", "4.0", "10.200.3000"] {
            assert!(plain_version(ok), "{ok}");
        }
        for bad in ["", "3", "v3.12.9", "3.12.9.1", "9.0.\\..\\x", "3..1", "3.12.9 ", "1234567.0"] {
            assert!(!plain_version(bad), "{bad}");
        }
        assert!(plain_version(CURRENT), "la version d'Allcords elle-même");
    }

    #[test]
    fn manifest_urls() {
        assert_eq!(
            manifest_url("github:solo/allcords").as_deref(),
            Some("https://github.com/solo/allcords/releases/latest/download/latest.json")
        );
        assert_eq!(
            manifest_url("https://example.com/allcords/\n").as_deref(),
            Some("https://example.com/allcords/latest.json")
        );
        assert_eq!(manifest_url(""), None);
        assert_eq!(manifest_url("http://insecure.example"), None);
    }

    #[test]
    fn only_the_signed_exe_is_accepted() {
        let (private, public) = signing::generate().unwrap();
        let exe = b"MZ fake allcords".to_vec();
        let digest = signing::hex(&signing::sha256(&exe).unwrap());
        let sign = |version: &str| {
            signing::hex(&signing::sign(&private, &signing::release_message(version, &digest)).unwrap())
        };
        let release = Release {
            version: "9.0.0".into(),
            url: "https://example.com/Allcords.exe".into(),
            sha256: digest.clone(),
            size: exe.len() as u64,
            notes: String::new(),
            signature: sign("9.0.0"),
        };
        check(&release, &exe, &public).unwrap();
        // Altered file, wrong version in the signature, other key: all refused.
        let mut altered = exe.clone();
        altered[3] ^= 1;
        assert!(check(&release, &altered, &public).is_err());
        assert!(check(&Release { signature: sign("8.0.0"), ..release.clone() }, &exe, &public).is_err());
        let (_, stranger) = signing::generate().unwrap();
        assert!(check(&release, &exe, &stranger).is_err());
    }
}
