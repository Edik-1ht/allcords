//! The AI service the Allcords AutoCorrect plugin calls, fetched by Allcords.
//!
//! Discord's Content-Security-Policy refuses `api.groq.com` from the page — the
//! widened policy does not reach the request, so the plugin's `fetch` dies with
//! "Failed to fetch". The plugin hands the call here instead, exactly like the
//! translation bridge. Only Groq, only POST, only with the key the user typed in
//! the mod's own settings: nothing else leaves through this bridge, and neither
//! the key nor the message ever reaches a log.

use std::io::Read;
use std::time::Duration;

/// The only service reachable this way.
const HOST: &str = "api.groq.com";
/// Longest address accepted (the request itself travels in the body).
const MAX_URL: usize = 512;
/// Longest key accepted.
const MAX_KEY: usize = 400;
/// Largest request passed on to the service.
const MAX_SEND: usize = 64 * 1024;
/// Largest answer passed back to the page.
const MAX_BODY: u64 = 1024 * 1024;

/// The URL when it is an https address of the allowed service.
pub fn allowed(url: &str) -> Option<&str> {
    if url.len() > MAX_URL || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    // No user info and no port: the host must be exactly the service.
    (authority == HOST).then_some(url)
}

/// Posts the plugin's request to the service and builds the page's reply.
pub fn fetch(nonce: u64, url: &str, key: &str, body: &str) -> serde_json::Value {
    let failed = |text: &str| serde_json::json!({"type": "ai-fetch", "nonce": nonce, "error": text});
    let Some(url) = allowed(url) else {
        return failed("adresse refusée");
    };
    if key.is_empty() || key.len() > MAX_KEY || key.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return failed("clé refusée");
    }
    if body.len() > MAX_SEND {
        return failed("requête trop grande");
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent("Allcords")
        .build()
        .into();
    let sent = agent
        .post(url)
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {key}"))
        .send(body);
    match sent {
        Ok(response) => {
            let status = response.status().as_u16();
            let mut text = String::new();
            match response.into_body().into_reader().take(MAX_BODY).read_to_string(&mut text) {
                Ok(_) => serde_json::json!({
                    "type": "ai-fetch", "nonce": nonce, "status": status, "body": text,
                }),
                Err(_) => failed("réponse illisible"),
            }
        }
        Err(_) => failed("service injoignable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_ai_service_is_allowed() {
        assert!(allowed("https://api.groq.com/openai/v1/chat/completions").is_some());
        assert!(allowed("http://api.groq.com/openai/v1/chat/completions").is_none());
        assert!(allowed("https://api.groq.com.evil.example/x").is_none());
        assert!(allowed("https://user@api.groq.com/x").is_none());
        assert!(allowed("https://api.groq.com:8443/x").is_none());
        assert!(allowed("https://discord.com/api/v9/users/@me").is_none());
        assert!(allowed("https://evil.example/?h=api.groq.com").is_none());
        assert!(allowed("https://api.groq.com/x y").is_none());
        assert!(allowed(&format!("https://api.groq.com/{}", "a".repeat(MAX_URL))).is_none());
    }

    #[test]
    fn a_refused_request_gets_an_error_reply() {
        let url = "https://api.groq.com/openai/v1/chat/completions";
        assert!(fetch(7, "https://discord.com/x", "gsk_test", "{}")["error"].is_string());
        assert_eq!(fetch(7, "https://discord.com/x", "gsk_test", "{}")["nonce"], 7);
        // No key, a key with a line break, and an oversized request are all refused
        // before anything leaves the machine.
        assert!(fetch(1, url, "", "{}")["error"].is_string());
        assert!(fetch(1, url, "gsk_a\nb", "{}")["error"].is_string());
        assert!(fetch(1, url, "gsk_test", &"a".repeat(MAX_SEND + 1))["error"].is_string());
    }
}
