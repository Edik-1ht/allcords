//! Proxy for every account: one address for the whole app.
//!
//! All accounts share a single WebView2 environment (one engine for thirty
//! sessions), and WebView2 reads the proxy from the arguments of that
//! environment, so the address cannot differ from one account to the next and
//! only takes effect when Allcords starts. The address is kept in the file
//! `proxy` of the Allcords folder; empty means a direct connection.
//!
//! Chromium's `--proxy-server` carries no credentials: a proxy asking for a
//! username and a password is refused by the engine, so only an open proxy
//! (or one that recognises this PC's address) works here.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

static ADDRESS: Mutex<String> = Mutex::new(String::new());
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Read the saved address from `directory`. An unreadable or invalid file is
/// treated as no proxy at all, so a bad value can never keep the app offline.
pub fn load(directory: &Path) {
    let file = directory.join("proxy");
    let saved = std::fs::read_to_string(&file)
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| valid(text))
        .unwrap_or_default();
    *ADDRESS.lock().unwrap_or_else(|e| e.into_inner()) = saved;
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
}

/// The address in use, empty when Discord is reached directly.
pub fn address() -> String {
    ADDRESS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Remember an address (or an empty text to go back to a direct connection).
/// Returns false, and changes nothing, when the address is not usable.
pub fn set(value: &str) -> bool {
    let value = value.trim();
    if !value.is_empty() && !valid(value) {
        return false;
    }
    *ADDRESS.lock().unwrap_or_else(|e| e.into_inner()) = value.to_owned();
    if let Some(file) = FILE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = std::fs::write(file, value);
    }
    true
}

/// The browser argument for the saved address, empty when there is none.
pub fn browser_argument() -> String {
    let address = address();
    if address.is_empty() {
        String::new()
    } else {
        // Local addresses keep a direct connection: a proxy that is down must
        // not cut Allcords off from its own update check on allcords.com.
        format!(" --proxy-server={address} --proxy-bypass-list=<local>")
    }
}

/// `scheme://host:port`, with the scheme and the port required so the engine
/// never has to guess: a guess here means every account silently offline.
/// No credentials, no path, no space: `--proxy-server` accepts none of them.
pub fn valid(value: &str) -> bool {
    let value = value.trim();
    if value.len() > 200 || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    if !matches!(scheme, "http" | "https" | "socks4" | "socks5") {
        return false;
    }
    if rest.contains('@') || rest.contains('/') {
        return false;
    }
    let Some((host, port)) = rest.rsplit_once(':') else {
        return false;
    };
    let host_ok = !host.is_empty()
        && host.len() <= 180
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !host.starts_with('.')
        && !host.ends_with('.');
    host_ok && port.parse::<u16>().is_ok_and(|port| port > 0)
}

#[cfg(test)]
mod tests {
    use super::valid;

    #[test]
    fn addresses_are_checked() {
        assert!(valid("socks5://127.0.0.1:1080"));
        assert!(valid("http://proxy.example.com:8080"));
        assert!(valid("https://proxy.example.com:443"));
        // No scheme, no port, credentials, a path or a space: all refused.
        assert!(!valid("proxy.example.com:8080"));
        assert!(!valid("socks5://127.0.0.1"));
        assert!(!valid("http://user:pass@proxy.example.com:8080"));
        assert!(!valid("http://proxy.example.com:8080/path"));
        assert!(!valid("http://proxy example.com:8080"));
        assert!(!valid("ftp://proxy.example.com:21"));
        assert!(!valid("http://proxy.example.com:0"));
        assert!(!valid("http://proxy.example.com:70000"));
        assert!(!valid(""));
    }
}
