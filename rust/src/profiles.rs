use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
use url::Url;
use uuid::Uuid;

pub const LIMIT: usize = 30;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_account_name: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stereo: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_capture: Option<bool>,
    /// Camera keeps its resolution when the connection weakens (fewer frames instead).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharp_camera: Option<bool>,
    /// Loads the Vencord client mod into this profile's Discord when true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vencord: Option<bool>,
}

impl Profile {
    pub fn browser_name(&self) -> String {
        format!("acct-{}", self.id)
    }

    pub fn start_url(&self) -> &'static str {
        if self.needs_account_name {
            "https://discord.com/login"
        } else {
            "https://discord.com/app"
        }
    }
}

pub struct Profiles {
    path: PathBuf,
    pub entries: Vec<Profile>,
}

pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.encode_utf16().count() <= 40
        && !name.chars().any(char::is_control)
}

fn discord_username(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value.strip_prefix('@').unwrap_or(value);
    ((2..=32).contains(&value.len())
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'.')
        })
        && !value.contains(".."))
    .then(|| value.to_owned())
}

fn avatar_url(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("cdn.discordapp.com" | "media.discordapp.net")
        )
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }

    let parts: Vec<_> = url.path_segments()?.collect();
    let path = match parts.as_slice() {
        ["avatars", user, file]
            if user.len() <= 20
                && !user.is_empty()
                && user.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            let (hash, _) = file.rsplit_once('.')?;
            let digest = hash.strip_prefix("a_").unwrap_or(hash);
            if digest.len() != 32 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            format!("/avatars/{user}/{hash}.webp?size=64")
        }
        ["embed", "avatars", file] => {
            let index = file.strip_suffix(".png")?.parse::<u8>().ok()?;
            if index > 5 {
                return None;
            }
            format!("/embed/avatars/{index}.png")
        }
        _ => return None,
    };
    Some(format!("https://cdn.discordapp.com{path}"))
}

impl Profiles {
    pub fn open(directory: &Path) -> Result<Self> {
        fs::create_dir_all(directory).context("Impossible de créer le dossier Allcords.")?;
        let path = directory.join("profiles.json");
        let mut entries: Vec<Profile> = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
                .context("Le fichier des profils est illisible.")?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error).context("Impossible de lire les profils."),
        };
        let mut ids = HashSet::new();
        ensure!(
            entries.len() <= LIMIT,
            "Le fichier contient trop de profils."
        );
        for profile in &mut entries {
            ensure!(
                profile.id.len() == 32
                    && profile.id.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && ids.insert(profile.id.to_ascii_lowercase())
                    && valid_name(&profile.name),
                "Le fichier contient un profil invalide."
            );
            profile.avatar = profile.avatar.as_deref().and_then(avatar_url);
            profile.username = profile.username.as_deref().and_then(discord_username);
            // Standard sharing is an explicit fallback for this running session.
            // Do not carry a previous fallback into the next launch.
            profile.native_capture = None;
        }
        Ok(Self { path, entries })
    }

    pub fn get(&self, id: &str) -> Result<&Profile> {
        self.entries
            .iter()
            .find(|profile| profile.id == id)
            .context("Ce profil n’existe plus.")
    }

    pub fn add(&mut self) -> Result<String> {
        ensure!(self.entries.len() < LIMIT, "La limite est de 30 profils.");
        let name = (1..=LIMIT)
            .map(|index| format!("Compte {index}"))
            .find(|name| {
                !self
                    .entries
                    .iter()
                    .any(|entry| entry.name.eq_ignore_ascii_case(name))
            })
            .expect("fewer profiles than placeholder names");
        let id = Uuid::new_v4().simple().to_string();
        let mut next = self.entries.clone();
        next.push(Profile {
            id: id.clone(),
            name,
            username: None,
            avatar: None,
            needs_account_name: true,
            stereo: Some(false),
            native_capture: None,
            sharp_camera: None,
            vencord: Some(false),
        });
        self.save(next)?;
        Ok(id)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        ensure!(valid_name(name), "Choisissez un nom de 1 à 40 caractères.");
        let mut next = self.entries.clone();
        let profile = next
            .iter_mut()
            .find(|entry| entry.id == id)
            .context("Ce profil n’existe plus.")?;
        profile.name = name.to_owned();
        profile.needs_account_name = false;
        self.save(next)
    }

    pub fn update_account(
        &mut self,
        id: &str,
        name: Option<&str>,
        avatar: Option<&str>,
        username: Option<&str>,
    ) -> Result<bool> {
        let profile = self.get(id)?;
        let username = username.and_then(discord_username);
        let name = name
            .or(username.as_deref())
            .filter(|name| profile.needs_account_name && valid_name(name))
            .map(str::to_owned);
        let username = username.filter(|value| profile.username.as_ref() != Some(value));
        let avatar = avatar
            .and_then(avatar_url)
            .filter(|url| profile.avatar.as_ref() != Some(url));
        if name.is_none() && avatar.is_none() && username.is_none() {
            return Ok(false);
        }

        let mut next = self.entries.clone();
        let profile = next
            .iter_mut()
            .find(|entry| entry.id == id)
            .expect("existing profile");
        if let Some(name) = name {
            profile.name = name;
            profile.needs_account_name = false;
        }
        if let Some(avatar) = avatar {
            profile.avatar = Some(avatar);
        }
        if let Some(username) = username {
            profile.username = Some(username);
        }
        self.save(next)?;
        Ok(true)
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        self.get(id)?;
        let mut next = self.entries.clone();
        next.retain(|entry| entry.id != id);
        self.save(next)
    }

    pub fn set_stereo(&mut self, id: &str, enabled: bool) -> Result<()> {
        if self.get(id)?.stereo == Some(enabled) {
            return Ok(());
        }
        let mut next = self.entries.clone();
        let profile = next
            .iter_mut()
            .find(|entry| entry.id == id)
            .context("Ce profil n'existe plus.")?;
        profile.stereo = Some(enabled);
        self.save(next)
    }

    pub fn set_vencord(&mut self, id: &str, enabled: bool) -> Result<()> {
        if self.get(id)?.vencord == Some(enabled) {
            return Ok(());
        }
        let mut next = self.entries.clone();
        let profile = next
            .iter_mut()
            .find(|entry| entry.id == id)
            .context("Ce profil n'existe plus.")?;
        profile.vencord = Some(enabled);
        self.save(next)
    }

    pub fn set_native_capture(&mut self, id: &str, enabled: bool) -> Result<()> {
        if self.get(id)?.native_capture == Some(enabled) {
            return Ok(());
        }
        let mut next = self.entries.clone();
        let profile = next
            .iter_mut()
            .find(|entry| entry.id == id)
            .context("Ce profil n'existe plus.")?;
        profile.native_capture = Some(enabled);
        self.save(next)
    }

    pub fn set_sharp_camera(&mut self, id: &str, enabled: bool) -> Result<()> {
        if self.get(id)?.sharp_camera == Some(enabled) {
            return Ok(());
        }
        let mut next = self.entries.clone();
        let profile = next
            .iter_mut()
            .find(|entry| entry.id == id)
            .context("Ce profil n'existe plus.")?;
        profile.sharp_camera = Some(enabled);
        self.save(next)
    }

    fn save(&mut self, next: Vec<Profile>) -> Result<()> {
        let temporary = self.path.with_extension("json.tmp");
        let mut file = File::create(&temporary).context("Impossible d’enregistrer les profils.")?;
        file.write_all(&serde_json::to_vec(&next)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, &self.path)
            .context("Impossible de remplacer le fichier des profils.")?;
        self.entries = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_profiles_and_new_names_keep_their_browser_identity() -> Result<()> {
        let directory = std::env::temp_dir().join(Uuid::new_v4().simple().to_string());
        fs::create_dir(&directory)?;
        let id = "3a0c767ff7cf46119ea4644f17758792";
        fs::write(
            directory.join("profiles.json"),
            format!(r#"[{{"Id":"{id}","Name":"Éloïse"}}]"#),
        )?;
        let mut profiles = Profiles::open(&directory)?;
        assert_eq!(profiles.entries[0].browser_name(), format!("acct-{id}"));
        assert_eq!(profiles.entries[0].avatar, None);
        assert!(!profiles.entries[0].needs_account_name);
        assert_eq!(profiles.entries[0].stereo, None);
        let new_id = profiles.add()?;
        profiles.set_stereo(&new_id, true)?;
        assert_eq!(
            profiles.get(&new_id)?.start_url(),
            "https://discord.com/login"
        );
        profiles.set_vencord(&new_id, true)?;
        profiles.rename(&new_id, "Ari")?;
        let mut profiles = Profiles::open(&directory)?;
        assert_eq!(profiles.get(&new_id)?.name, "Ari");
        assert_eq!(profiles.get(&new_id)?.stereo, Some(true));
        assert_eq!(profiles.get(&new_id)?.vencord, Some(true));
        assert_eq!(profiles.get(id)?.vencord, None);
        assert_eq!(profiles.get(id)?.stereo, None);
        assert_eq!(
            profiles.get(&new_id)?.browser_name(),
            format!("acct-{new_id}")
        );
        assert_eq!(
            profiles.get(&new_id)?.start_url(),
            "https://discord.com/app"
        );
        for _ in 2..LIMIT {
            profiles.add()?;
        }
        assert!(profiles.add().is_err());
        profiles.remove(id)?;
        assert_eq!(Profiles::open(&directory)?.entries.len(), LIMIT - 1);
        fs::remove_dir_all(&directory)?;
        Ok(())
    }

    #[test]
    fn standard_capture_is_only_a_session_preference() -> Result<()> {
        let directory = std::env::temp_dir().join(Uuid::new_v4().simple().to_string());
        let mut profiles = Profiles::open(&directory)?;
        let id = profiles.add()?;
        profiles.set_native_capture(&id, false)?;
        assert_eq!(profiles.get(&id)?.native_capture, Some(false));
        let reopened = Profiles::open(&directory)?;
        assert!(reopened.get(&id)?.native_capture.unwrap_or(true));
        assert_eq!(
            reopened.get(&id)?.browser_name(),
            profiles.get(&id)?.browser_name()
        );
        fs::remove_dir_all(&directory)?;
        Ok(())
    }

    #[test]
    fn account_avatar_is_persisted_without_overwriting_a_manual_name() -> Result<()> {
        let directory = std::env::temp_dir().join(Uuid::new_v4().simple().to_string());
        let mut profiles = Profiles::open(&directory)?;
        let id = profiles.add()?;
        let default = "https://cdn.discordapp.com/embed/avatars/2.png";
        assert!(profiles.update_account(&id, Some("Ari"), Some(default), Some("@ari.1"))?);
        assert_eq!(profiles.get(&id)?.avatar.as_deref(), Some(default));
        assert_eq!(profiles.get(&id)?.name, "Ari");
        assert_eq!(profiles.get(&id)?.username.as_deref(), Some("ari.1"));
        assert!(!profiles.update_account(
            &id,
            None,
            Some("https://example.com/avatars/2.png"),
            Some("invalid handle")
        )?);

        profiles.rename(&id, "Perso")?;
        let custom = "https://media.discordapp.net/avatars/123456789/a_0123456789abcdef0123456789abcdef.gif?size=512";
        assert!(profiles.update_account(&id, Some("Ari"), Some(custom), Some("other_ari"))?);
        assert!(!profiles.update_account(&id, Some("Ari"), Some(custom), Some("other_ari"))?);
        let reopened = Profiles::open(&directory)?;
        assert_eq!(reopened.get(&id)?.name, "Perso");
        assert_eq!(reopened.get(&id)?.username.as_deref(), Some("other_ari"));
        assert_eq!(
            reopened.get(&id)?.avatar.as_deref(),
            Some(
                "https://cdn.discordapp.com/avatars/123456789/a_0123456789abcdef0123456789abcdef.webp?size=64"
            )
        );
        fs::remove_dir_all(&directory)?;
        Ok(())
    }
}
