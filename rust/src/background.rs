//! Custom Discord background from a local image.
//!
//! A web page (discord.com, https) cannot load a `file://` image, and Discord's
//! CSP blocks external image URLs (`img-src`). The only source that works is an
//! **embedded** image, so Allcords reads a local file, shrinks it, and injects it
//! as a `data:` URI — then makes Discord's surfaces translucent so it shows.
//!
//! Drop an image in `%LOCALAPPDATA%\Allcords\background` and reopen the account.

use std::io::Cursor;
use std::path::{Path, PathBuf};

/// Longest edge of the embedded image; keeps the init script small and fast.
const MAX_EDGE: u32 = 1920;
/// Safety cap on the embedded data (post-encode), so the init script stays sane.
const MAX_BYTES: usize = 9 * 1024 * 1024;

/// The injection script that paints the background, or empty when no image is set.
pub fn injection(dir: &Path) -> String {
    let Some(path) = find_image(dir) else {
        return String::new();
    };
    let Some(data_uri) = data_uri(&path) else {
        return String::new();
    };
    let css = css(&data_uri);
    let css_json = serde_json::to_string(&css).unwrap_or_else(|_| "\"\"".into());
    // Attach the style to <html> (not <head>, which Discord's React rebuilds and
    // wipes) and re-add it with a MutationObserver if anything removes it.
    format!(
        "(function(){{try{{\
var c={css_json};\
var ensure=function(){{\
var s=document.getElementById('allcords-background');\
if(!s){{s=document.createElement('style');s.id='allcords-background';}}\
if(s.textContent!==c){{s.textContent=c;}}\
if(s.parentNode!==document.documentElement){{document.documentElement.appendChild(s);}}\
}};\
ensure();\
try{{new MutationObserver(ensure).observe(document.documentElement,{{childList:true}});}}catch(e){{}}\
document.addEventListener('DOMContentLoaded',ensure);\
}}catch(e){{console.error('Allcords: background',e);}}}})();"
    )
}

/// First supported image in the folder, by name. Returns None if the folder is
/// missing or holds none.
fn find_image(dir: &Path) -> Option<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.to_ascii_lowercase())
                .is_some_and(|ext| matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
        })
        .collect();
    files.sort();
    files.into_iter().next()
}

/// Encodes the image as a `data:` URI. GIFs are embedded as-is (to keep any
/// animation); other formats are decoded, shrunk and re-encoded as JPEG.
fn data_uri(path: &Path) -> Option<String> {
    let is_gif = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"));

    let (mime, bytes) = if is_gif {
        let raw = std::fs::read(path).ok()?;
        ("image/gif", raw)
    } else {
        let image = image::open(path).ok()?;
        let image = if image.width() > MAX_EDGE || image.height() > MAX_EDGE {
            image.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Triangle)
        } else {
            image
        };
        let mut buffer = Cursor::new(Vec::new());
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buffer, 82);
        image.to_rgb8().write_with_encoder(encoder).ok()?;
        ("image/jpeg", buffer.into_inner())
    };

    if bytes.len() > MAX_BYTES {
        return None;
    }
    Some(format!("data:{mime};base64,{}", base64(&bytes)))
}

/// The stylesheet: a fixed background layer behind Discord's main screen.
///
/// Only the main screen (`baseLayer`) is made translucent. Profiles, popouts,
/// menus, modals and settings live outside it, so they keep Discord's own
/// opaque colors. The command and mention suggestions above the message box are
/// inside it, so they are made opaque again. The image sits on its own GPU layer (no `background-attachment:
/// fixed`, which forces repaints while scrolling).
fn css(data_uri: &str) -> String {
    const SURFACES: &str = "\
--background-base-lowest:rgba(6,6,6,.38) !important;\
--background-base-lower:rgba(8,8,8,.40) !important;\
--background-base-low:rgba(10,10,10,.44) !important;\
--background-base-high:rgba(14,14,14,.50) !important;\
--background-base-higher:rgba(16,16,16,.54) !important;\
--background-base-highest:rgba(18,18,18,.58) !important;\
--background-surface-high:rgba(16,16,16,.54) !important;\
--background-surface-higher:rgba(18,18,18,.58) !important;\
--background-surface-highest:rgba(20,20,20,.62) !important;\
--background-primary:rgba(10,10,10,.42) !important;\
--background-secondary:rgba(10,10,10,.50) !important;\
--background-secondary-alt:rgba(10,10,10,.46) !important;\
--background-tertiary:rgba(8,8,8,.54) !important;\
--channeltextarea-background:rgba(10,10,10,.42) !important;\
--background-modifier-accent:rgba(255,255,255,.06) !important;\
--bg-base-primary:rgba(10,10,10,.42) !important;\
--bg-base-secondary:rgba(10,10,10,.50) !important;\
--bg-base-tertiary:rgba(8,8,8,.54) !important;\
--bg-base-lower:rgba(8,8,8,.54) !important;\
--bg-surface-raised:rgba(10,10,10,.48) !important;\
--bg-overlay-3:rgba(10,10,10,.42) !important;\
--bg-overlay-app-frame:transparent !important;\
--bg-overlay-chat:transparent !important;";
    format!(
        "[class*=\"baseLayer_\"],\
[class*=\"baseLayer_\"] :is(.theme-dark,.theme-darker,.theme-light,.theme-midnight){{{SURFACES}}}\
html,body,#app-mount,[class*=\"appMount\"],[class*=\"appAsidePanelWrapper\"],[class*=\"notAppAsidePanel\"],[class*=\"app_\"],[class*=\"layers_\"],[class*=\"baseLayer_\"],\
[class*=\"app_\"]>[class^=\"bg_\"],[class*=\"app_\"]>[class*=\" bg_\"]{{background-color:transparent !important;}}\
[class*=\"baseLayer_\"] :is([class*=\"autocomplete_\"],[class*=\"autocompleteAttached_\"]){{background-color:#111 !important;}}\
#app-mount::before{{\
content:\"\" !important;position:fixed !important;inset:0 !important;z-index:-1 !important;pointer-events:none !important;\
background:linear-gradient(rgba(0,0,0,.12),rgba(0,0,0,.24)),url(\"{data_uri}\") center/cover no-repeat !important;\
transform:translateZ(0) !important;will-change:transform !important;contain:strict !important;\
}}"
    )
}

/// Minimal standard base64 (no dependency).
pub(crate) fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32);
        out.push(T[(n >> 18 & 63) as usize] as char);
        out.push(T[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6 & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// True when the folder already holds a usable background image.
pub fn has_image(dir: &Path) -> bool {
    find_image(dir).is_some()
}

/// Removes any background image from the folder (keeps the README).
pub fn clear(dir: &Path) -> std::io::Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_image = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .is_some_and(|ext| matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"));
        if is_image {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}

/// Copies a chosen image into the folder as the single background, replacing any
/// previous one.
pub fn set_image(dir: &Path, src: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    clear(dir)?;
    let ext = src
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .filter(|ext| matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
        .unwrap_or_else(|| "png".into());
    std::fs::copy(src, dir.join(format!("background.{ext}")))?;
    Ok(())
}

/// Opens the Windows "open file" dialog filtered to images; None if cancelled.
pub fn pick_image_file() -> Option<PathBuf> {
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows::core::{PCWSTR, PWSTR};

    let filter: Vec<u16> = "Images\0*.png;*.jpg;*.jpeg;*.webp;*.gif\0Tous les fichiers\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "Choisir une image de fond\0".encode_utf16().collect();
    let mut file = vec![0u16; 1024];

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER,
        ..Default::default()
    };

    let picked = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if !picked {
        return None;
    }
    let len = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    let path = String::from_utf16_lossy(&file[..len]);
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// Creates the background folder and a README the first time. Never overwrites.
pub fn prepare_dir(dir: &Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let readme = dir.join("README.txt");
    if !readme.exists() {
        let _ = std::fs::write(readme, include_str!("background-readme.txt"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Allcords"), "QWxsY29yZHM=");
    }

    #[test]
    fn no_image_means_no_injection() {
        let dir = std::env::temp_dir().join(format!("allcords-bg-empty-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        assert!(injection(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_image_is_embedded_as_a_data_uri() {
        let dir = std::env::temp_dir().join(format!("allcords-bg-img-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // A tiny 2x2 PNG written via the image crate.
        let img = image::RgbImage::from_pixel(2, 2, image::Rgb([20, 20, 20]));
        img.save(dir.join("wall.png")).unwrap();
        let script = injection(&dir);
        assert!(script.contains("data:image/jpeg;base64,"), "image embarquée en JPEG");
        assert!(script.contains("allcords-background"));
        assert!(script.contains("#app-mount::before"));
        assert!(script.contains("autocomplete_"), "suggestions de commandes opaques");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
