//! Translation requests for the mod's Translate and MessageTranslate plugins.
//!
//! Discord's Content-Security-Policy only lets the page connect to Discord's own
//! servers, so the plugins' calls to translation services are refused in the
//! page. `vencord/translate-bridge.js` hands those GET requests to Allcords, which
//! fetches them here. Only the translation services below are reachable this way,
//! and only with GET: nothing else leaves through the bridge.

use std::io::Read;
use std::time::Duration;

/// Translation services the plugins use, and nothing else.
const HOSTS: [&str; 4] = [
    "clients5.google.com",
    "translate.googleapis.com",
    "translate-pa.googleapis.com",
    "api.mymemory.translated.net",
];
/// Longest URL accepted (the text to translate is in the query string).
const MAX_URL: usize = 16 * 1024;
/// Largest answer passed back to the page.
const MAX_BODY: u64 = 1024 * 1024;

/// The URL when it is an https address of an allowed translation service.
pub fn allowed(url: &str) -> Option<&str> {
    if url.len() > MAX_URL || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    // No user info and no port: the host must be exactly one of the services.
    HOSTS.contains(&authority).then_some(url)
}

/// Fetches an allowed URL and builds the page's reply.
pub fn fetch(nonce: u64, url: &str) -> serde_json::Value {
    let Some(url) = allowed(url) else {
        return serde_json::json!({"type": "translate-fetch", "nonce": nonce, "error": "adresse refusée"});
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent("Allcords")
        .build()
        .into();
    match agent.get(url).call() {
        Ok(response) => {
            let status = response.status().as_u16();
            let kind = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json; charset=utf-8")
                .to_string();
            let mut body = String::new();
            let read = response
                .into_body()
                .into_reader()
                .take(MAX_BODY)
                .read_to_string(&mut body);
            match read {
                Ok(_) => serde_json::json!({
                    "type": "translate-fetch", "nonce": nonce, "status": status,
                    "contentType": kind, "body": body,
                }),
                Err(_) => serde_json::json!({"type": "translate-fetch", "nonce": nonce, "error": "réponse illisible"}),
            }
        }
        Err(_) => serde_json::json!({"type": "translate-fetch", "nonce": nonce, "error": "service injoignable"}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_translation_services_are_allowed() {
        assert!(allowed("https://translate.googleapis.com/translate_a/single?client=gtx&q=hi").is_some());
        assert!(allowed("https://clients5.google.com/translate_a/t?q=hi").is_some());
        assert!(allowed("https://api.mymemory.translated.net/get?q=hi").is_some());
        assert!(allowed("https://translate-pa.googleapis.com/v1/translate?x=1").is_some());
        assert!(allowed("http://translate.googleapis.com/x").is_none());
        assert!(allowed("https://discord.com/api/v9/users/@me").is_none());
        assert!(allowed("https://translate.googleapis.com.evil.example/x").is_none());
        assert!(allowed("https://user@translate.googleapis.com/x").is_none());
        assert!(allowed("https://translate.googleapis.com:8443/x").is_none());
        assert!(allowed("https://evil.example/?h=translate.googleapis.com").is_none());
        assert!(allowed("https://translate.googleapis.com/x y").is_none());
        assert!(allowed(&format!("https://translate.googleapis.com/?q={}", "a".repeat(MAX_URL))).is_none());
    }

    /// Reaches the real services: `cargo test -- --ignored translate`.
    #[test]
    #[ignore]
    fn translate_services_answer() {
        for url in [
            "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=fr&dt=t&dj=1&q=good%20morning",
            "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl=auto&tl=fr&q=good%20morning",
            "https://api.mymemory.translated.net/get?q=good%20morning&langpair=en%7Cfr",
        ] {
            let reply = fetch(1, url);
            assert_eq!(reply["status"], 200, "{url}: {reply}");
            let body = reply["body"].as_str().unwrap().to_lowercase();
            assert!(body.contains("bonjour"), "{url}: {body}");
        }
    }

    #[test]
    fn a_refused_address_gets_an_error_reply() {
        let reply = fetch(7, "https://discord.com/api/v9/users/@me");
        assert_eq!(reply["nonce"], 7);
        assert!(reply["error"].is_string());
    }
}
