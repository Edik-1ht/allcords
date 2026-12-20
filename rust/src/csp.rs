//! Discord's Content-Security-Policy, widened for the bundled plugins.
//!
//! Discord's page may only reach Discord's own servers, so every plugin that talks
//! to an outside service (translation, AI, badges, decorations, Last.fm, themes,
//! fonts, sounds...) was silently blocked. For a profile with the extensions turned
//! on, Allcords adds the services those plugins use to the matching directives of
//! the policy as the document arrives (browser.rs, DevTools `Fetch` domain).
//!
//! Only the hosts below are added, and never to `script-src`: code from other sites
//! still cannot run in Discord. Generic CORS proxies and public paste bins that a
//! script could read back are left out on purpose.

/// Hosts the plugins call with `fetch` (APIs, uploads, JSON lists).
const CONNECT: &[&str] = &[
    // Allcords: joining the Allcords server after the person authorizes the bot
    "https://allcords.com",
    // Translation (Translate, MessageTranslate, Translate+)
    "https://translate.googleapis.com", "https://translate-pa.googleapis.com",
    "https://clients5.google.com", "https://api.mymemory.translated.net",
    "https://aiapi.serversmp.xyz",
    // AI (AllcordsAI, AutoCorrect, AISummarizer, TriviaAI) with the user's own key
    "https://api.groq.com", "https://generativelanguage.googleapis.com", "https://openrouter.ai",
    // Profiles, badges, decorations, reviews
    "https://badges.vencord.dev", "https://badge.equicord.org", "https://badges.equicord.org",
    "https://equicord.org", "https://streaks.equicord.org", "https://api.vencord.dev",
    "https://decor.fieryflames.dev", "https://ugc.decor.fieryflames.dev",
    "https://manti.vendicated.dev", "https://reviewdb.mantikafasi.dev",
    "https://usrbg.is-hardly.online", "https://userpfp.github.io",
    "https://timezone.creations.works", "https://api.github.com",
    "https://raw.githubusercontent.com", "https://cdn.jsdelivr.net",
    // Music (Last.fm, ListenBrainz, MusicBrainz, lyrics)
    "https://ws.audioscrobbler.com", "https://api.listenbrainz.org", "https://musicbrainz.org",
    "https://coverartarchive.org", "https://lrclib.net", "https://spotify-lyrics-api-pi.vercel.app",
    // Themes, fonts, stickers, GIFs, misc commands
    "https://themes.equicord.org", "https://discord-themes.com", "https://fonts.google.com",
    "https://fonts.googleapis.com", "https://api.tenor.com", "https://api.giphy.com",
    "https://st.ayaka.one", "https://store.line.me", "https://sponsor.ajay.app",
    "https://nekos.best", "https://www.reddit.com", "https://api.thecatapi.com",
    "https://api.thedogapi.com",
    // Mod services (cloud sync, status, TOTP backup)
    "https://nightcord.st", "https://api.nightcord.st", "https://cloud.nightcord.st",
    "https://cloud.equicord.org",
    // File hosts (FileUpload, BigFileUpload)
    "https://catbox.moe", "https://litterbox.catbox.moe", "https://api.gofile.io",
    "https://upload.gofile.io", "https://*.gofile.io", "https://api.imgur.com",
    "https://pixeldrain.com", "https://tmpfiles.org", "https://temp.sh",
    "https://buzzheavier.com", "https://w.buzzheavier.com", "https://api.e-z.host",
    "https://nest.rip", "https://pixelvault.co", "https://embeds.video",
    "https://encrypting.host", "https://discord.nfp.is",
];

/// Hosts the plugins show images from (badges, decorations, banners, covers...).
const IMG: &[&str] = &[
    "https://badges.vencord.dev", "https://badge.equicord.org", "https://badges.equicord.org",
    "https://equicord.org", "https://vencord.dev", "https://decor.fieryflames.dev",
    "https://ugc.decor.fieryflames.dev", "https://usrbg.is-hardly.online",
    "https://userpfp.github.io", "https://raw.githubusercontent.com",
    "https://avatars.githubusercontent.com", "https://github.com", "https://cdn.jsdelivr.net",
    "https://coverartarchive.org", "https://*.archive.org", "https://lastfm.freetls.fastly.net",
    "https://st.ayaka.one", "https://stickershop.line-scdn.net", "https://icons.duckduckgo.com",
    "https://dearrow-thumb.ajay.app", "https://placeholder.nin0.dev", "https://placehold.jp",
    "https://twemoji.maxcdn.com", "https://cdn.prod.website-files.com", "https://nightcord.st",
    "https://source.nightcord.st", "https://allcords.com", "https://www.xbox.com",
    "https://store.epicgames.com", "https://i.giphy.com",
];

/// Stylesheets: online themes and Google Fonts.
const STYLE: &[&str] = &[
    "https://fonts.googleapis.com", "https://raw.githubusercontent.com", "https://cdn.jsdelivr.net",
    "https://themes.equicord.org", "https://discord-themes.com", "https://*.github.io",
];

/// Fonts loaded by themes and FontLoader.
const FONT: &[&str] = &[
    "https://fonts.gstatic.com", "https://cdn.jsdelivr.net", "https://raw.githubusercontent.com",
    "https://*.github.io",
];

/// Sounds (KeyboardSounds, Animalese, custom sounds).
const MEDIA: &[&str] = &[
    "https://raw.githubusercontent.com", "https://cdn.jsdelivr.net", "https://github.com",
    "https://objects.githubusercontent.com",
];

/// The sources added to one directive, or none.
fn extra(directive: &str) -> &'static [&'static str] {
    match directive {
        "connect-src" => CONNECT,
        "img-src" => IMG,
        "style-src" => STYLE,
        "font-src" => FONT,
        "media-src" => MEDIA,
        _ => &[],
    }
}

/// The policy with the plugins' hosts added to the directives it already has.
pub fn widen(policy: &str) -> String {
    policy
        .split(';')
        .map(|part| {
            let trimmed = part.trim();
            let name = trimmed.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
            let hosts = extra(&name);
            // `'none'` stays as it is: adding sources to it would change its meaning.
            if hosts.is_empty() || trimmed.split_whitespace().any(|s| s == "'none'") {
                return trimmed.to_string();
            }
            let mut sources: Vec<&str> = trimmed.split_whitespace().collect();
            for host in hosts {
                if !sources.contains(host) {
                    sources.push(host);
                }
            }
            sources.join(" ")
        })
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Headers that stop describing the body once the page is handed back decoded:
/// Allcords sends the document itself, so the original encoding and length lie.
const DROPPED: [&str; 3] = ["content-encoding", "content-length", "transfer-encoding"];

/// DevTools `responseHeaders` with every Content-Security-Policy widened, or `None`
/// when there is none to change.
pub fn widen_headers(headers: &serde_json::Value) -> Option<serde_json::Value> {
    let list = headers.as_array()?;
    let mut changed = false;
    let mut widened = Vec::with_capacity(list.len());
    for header in list {
        let name = header.get("name").and_then(|n| n.as_str()).unwrap_or("");
        if DROPPED.iter().any(|dropped| name.eq_ignore_ascii_case(dropped)) {
            continue;
        }
        match header.get("value").and_then(|v| v.as_str()) {
            Some(value) if name.eq_ignore_ascii_case("content-security-policy") => {
                changed = true;
                widened.push(serde_json::json!({"name": name, "value": widen(value)}));
            }
            _ => widened.push(header.clone()),
        }
    }
    changed.then(|| serde_json::Value::Array(widened))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISCORD: &str = "default-src 'self'; script-src 'self' 'unsafe-eval' https://static.discord.com; \
connect-src 'self' https://discord.com wss://*.discord.gg; img-src 'self' data: https://*.discordapp.com; \
style-src 'self' 'unsafe-inline'; font-src 'self' https://fonts.gstatic.com; media-src 'self' blob:; \
frame-src https://www.youtube.com/embed/; report-to csp-sentry";

    fn directive<'a>(policy: &'a str, name: &str) -> &'a str {
        policy.split("; ").find(|d| d.starts_with(name)).unwrap()
    }

    #[test]
    fn plugin_hosts_are_added_but_never_to_scripts() {
        let widened = widen(DISCORD);
        let connect = directive(&widened, "connect-src");
        assert!(connect.starts_with("connect-src 'self' https://discord.com wss://*.discord.gg "));
        assert!(connect.contains("https://translate.googleapis.com"));
        assert!(connect.contains("https://api.groq.com"));
        assert!(directive(&widened, "img-src").contains("https://badges.vencord.dev"));
        assert!(directive(&widened, "style-src").contains("https://fonts.googleapis.com"));
        assert_eq!(directive(&widened, "script-src"), directive(DISCORD, "script-src"));
        assert_eq!(directive(&widened, "frame-src"), directive(DISCORD, "frame-src"));
        assert_eq!(directive(&widened, "default-src"), "default-src 'self'");
        assert!(widened.ends_with("report-to csp-sentry"));
        // No duplicate when a host is already allowed.
        assert_eq!(directive(&widened, "font-src").matches("https://fonts.gstatic.com").count(), 1);
    }

    #[test]
    fn open_proxies_and_readable_bins_stay_blocked() {
        let all = widen(DISCORD);
        assert!(!all.contains("cors.keiran0.workers.dev"));
        assert!(!all.contains("filebin.net"));
        // No source that would allow any site.
        for source in all.split([' ', ';']) {
            assert!(!matches!(source, "*" | "https:" | "http:" | "https://*" | "data:https:"), "{source}");
        }
    }

    #[test]
    fn none_is_left_alone() {
        assert_eq!(widen("connect-src 'none'"), "connect-src 'none'");
    }

    #[test]
    fn only_csp_headers_change() {
        let headers = serde_json::json!([
            {"name": "Content-Type", "value": "text/html"},
            {"name": "content-security-policy", "value": "connect-src 'self'"},
            {"name": "Content-Security-Policy-Report-Only", "value": "connect-src 'self'"},
        ]);
        let widened = widen_headers(&headers).unwrap();
        assert_eq!(widened[0], headers[0]);
        assert!(widened[1]["value"].as_str().unwrap().contains("https://api.groq.com"));
        assert_eq!(widened[2], headers[2]);
        assert!(widen_headers(&serde_json::json!([{"name": "A", "value": "b"}])).is_none());
    }

    /// The page is handed back decoded, so headers describing the original bytes go.
    #[test]
    fn encoding_headers_are_dropped() {
        let headers = serde_json::json!([
            {"name": "Content-Encoding", "value": "gzip"},
            {"name": "content-length", "value": "1234"},
            {"name": "Transfer-Encoding", "value": "chunked"},
            {"name": "content-security-policy", "value": "connect-src 'self'"},
        ]);
        let widened = widen_headers(&headers).unwrap();
        let names: Vec<&str> = widened
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["content-security-policy"]);
    }
}
