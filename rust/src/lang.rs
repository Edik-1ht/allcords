//! Interface language: French (the texts in the code) or English.
//!
//! Every text the native interface draws goes through `tr`, which returns the
//! English text when English is chosen. The choice is kept in the file
//! `language` of the Allcords folder; without it, Windows' display language
//! decides (French for French, English otherwise).

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

static ENGLISH: AtomicBool = AtomicBool::new(false);
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Read the saved choice from `directory`, or follow Windows' language.
pub fn load(directory: &Path) {
    let file = directory.join("language");
    let english = match std::fs::read_to_string(&file).ok().as_deref().map(str::trim) {
        Some("en") => true,
        Some("fr") => false,
        _ => !windows_is_french(),
    };
    ENGLISH.store(english, Ordering::Release);
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Acquire)
}

/// Switch language and remember it.
pub fn set(english: bool) {
    ENGLISH.store(english, Ordering::Release);
    if let Some(file) = FILE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = std::fs::write(file, if english { "en" } else { "fr" });
    }
}

fn windows_is_french() -> bool {
    // LANG_FRENCH is 0x0C in the low ten bits of a language id.
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    id & 0x3ff == 0x0c
}

/// `fr` in the chosen language: itself in French, its translation in English.
pub fn tr(fr: &str) -> &str {
    if !english() {
        return fr;
    }
    english_for(fr).unwrap_or(fr)
}

/// One text in either language, for texts built with values.
pub fn pick<T>(fr: T, en: T) -> T {
    if english() { en } else { fr }
}

fn english_for(fr: &str) -> Option<&'static str> {
    Some(match fr {
        // Home.
        "ALLCORDS  ·  GESTIONNAIRE MULTI-COMPTES" => "ALLCORDS  ·  MULTI-ACCOUNT MANAGER",
        "Vos comptes Discord" => "Your Discord accounts",
        "Toutes vos sessions au même endroit. Changez de compte en un clic." => {
            "All your sessions in one place. Switch accounts in one click."
        }
        "Ajouter un profil" => "Add a profile",
        "Ajouter" => "Add",
        "Changer" => "Switch",
        "Changer de compte" => "Switch account",
        "Profils enregistrés" => "Saved profiles",
        "Sessions en mémoire" => "Sessions in memory",
        "Changement rapide" => "Quick switch",
        "Maj" => "Shift",
        "Ctrl+Maj+K" => "Ctrl+Shift+K",
        "Tous les profils" => "All profiles",
        "Rechercher un profil" => "Search a profile",
        "Nouveaux messages" => "New messages",
        "Session ouverte" => "Session open",
        "Connexion à terminer" => "Sign-in to finish",
        "En veille" => "Asleep",
        "Aucun profil pour le moment. Ajoutez votre premier compte Discord." => {
            "No profiles yet. Add your first Discord account."
        }
        "Aucun profil ne correspond à cette recherche." => "No profile matches this search.",
        "3 caractères" => "3 characters",
        "4 caractères" => "4 characters",
        "5 caractères" => "5 characters",
        "Autres" => "Others",
        "À synchroniser" => "To sync",
        "À sync." => "To sync",
        "Langue" => "Language",
        // Rail, header and tooltips.
        "Accueil" => "Home",
        "Limite de 30 profils atteinte" => "Limit of 30 profiles reached",
        "EN DIRECT" => "LIVE",
        "Profil actuel" => "Current profile",
        "Entrée" => "Enter",
        "Aucun profil trouvé." => "No profile found.",
        "Redémarrage…" => "Restarting…",
        "Réessayer la mise à jour" => "Retry the update",
        // Picker and dialogs.
        "↑ ↓ pour naviguer  ·  Entrée pour ouvrir  ·  Échap pour fermer" => {
            "↑ ↓ to move  ·  Enter to open  ·  Esc to close"
        }
        "Rechercher un @pseudo ou un nom" => "Search a @username or a name",
        "Annuler" => "Cancel",
        "Ouvrir" => "Open",
        "Renommer le profil" => "Rename the profile",
        "Ce nom est uniquement visible dans Allcords." => "Only you see this name, in Allcords.",
        "NOM DU PROFIL" => "PROFILE NAME",
        // Proxy shared by every account.
        "Proxy des comptes" => "Proxy for the accounts",
        "La même adresse pour les 30 comptes : ils partagent un seul moteur." => {
            "The same address for all 30 accounts: they share a single engine."
        }
        "ADRESSE" => "ADDRESS",
        "Nom du profil" => "Profile name",
        "Enregistrer" => "Save",
        "Supprimer le profil" => "Delete the profile",
        "Les cookies et données de connexion locales de ce profil seront effacés. Votre compte Discord n'est pas supprimé." => {
            "This profile's cookies and local sign-in data will be erased. Your Discord account is not deleted."
        }
        "Supprimer" => "Delete",
        "Fermer" => "Close",
        // Profile menu.
        "Audio stéréo" => "Stereo audio",
        "Partage natif (bêta)" => "Native sharing (beta)",
        "Extensions (Allcords)" => "Extensions (Allcords)",
        "Changer le fond d’écran" => "Change the wallpaper",
        "Retirer le fond d’écran" => "Remove the wallpaper",
        "Fond d’écran…" => "Wallpaper…",
        "Arrêter le partage" => "Stop sharing",
        "Micro : à vérifier en vocal" => "Mic: check it in a voice call",
        "Fermer le profil" => "Close the profile",
        "Supprimer le profil…" => "Delete the profile…",
        // Camera and microphone access.
        "Accès à la caméra" => "Camera access",
        "Accès au microphone" => "Microphone access",
        "Mémoriser ce choix pour ce profil" => "Remember this choice for this profile",
        "Refuser" => "Deny",
        "Autoriser" => "Allow",
        // Screen sharing.
        "Équilibré" => "Balanced",
        "Fluidité" => "Smooth",
        "Texte" => "Text",
        "Qualité max" => "Max quality",
        "Caméra nette" => "Sharp camera",
        "Personnalisé" => "Custom",
        "Partager l'écran" => "Share your screen",
        "Qualité du partage. Discord applique ses propres limites." => {
            "Sharing quality. Discord applies its own limits."
        }
        "Clique sur ce que tu veux partager." => "Click what you want to share.",
        "Partager" => "Share",
        "Aucune source disponible" => "No source available",
        "Retour aux sources" => "Back to sources",
        "Avec audio" => "With audio",
        "Changer de stream" => "Change the stream",
        "Clique sur la nouvelle source." => "Click the new source.",
        "Écran" => "Screen",
        "Application" => "App",
        "Mode de streaming" => "Streaming mode",
        "Résolution maximale" => "Maximum resolution",
        "Fréquence maximale" => "Maximum frame rate",
        // Loading.
        "Discord ne s'est pas ouvert" => "Discord did not open",
        "Suppression du profil" => "Deleting the profile",
        "Ouverture de Discord…" => "Opening Discord…",
        "Connexion à discord.com" => "Connecting to discord.com",
        "Réessayer" => "Retry",
        "Vérifie ta connexion Internet, puis réessaie." => "Check your Internet connection, then retry.",
        "Effacement des données locales de ce profil…" => "Erasing this profile's local data…",
        // Notices.
        "Discord a demandé le sélecteur standard. Actualise le profil et réessaie le partage natif." => {
            "Discord asked for the standard picker. Reload the profile and retry native sharing."
        }
        "Partage standard activé. Relance le partage dans Discord." => {
            "Standard sharing is on. Start sharing again in Discord."
        }
        "Audio activé" => "Audio on",
        "Extensions basées sur" => "Extensions based on",
        "Audio coupé" => "Audio off",
        "Fond d’écran appliqué. Rouvre les autres comptes pour l’y voir." => {
            "Wallpaper applied. Reopen the other accounts to see it there."
        }
        "Fond d’écran retiré." => "Wallpaper removed.",
        // Tray.
        "Ouvrir Allcords" => "Open Allcords",
        "Quitter Allcords" => "Quit Allcords",
        "Allcords tourne en arrière-plan" => "Allcords keeps running in the background",
        "Clique sur l'icône pour le rouvrir. Clic droit › Quitter pour le fermer." => {
            "Click the icon to reopen it. Right-click › Quit to close it."
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test: the language is global, and tests run in parallel.
    #[test]
    fn english_replaces_known_texts_and_the_choice_is_kept() {
        set(true);
        assert_eq!(tr("Accueil"), "Home");
        assert_eq!(tr("milka"), "milka");
        assert_eq!(pick("fr", "en"), "en");
        set(false);
        assert_eq!(tr("Accueil"), "Accueil");
        assert_eq!(pick("fr", "en"), "fr");

        let dir = std::env::temp_dir().join(format!("allcords-lang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        load(&dir);
        set(true);
        ENGLISH.store(false, Ordering::Release);
        load(&dir);
        assert!(english());
        set(false);
        load(&dir);
        assert!(!english());
        *FILE.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
