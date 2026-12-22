//! Remote support, with the member's consent: a click makes a code, Allcords sends a
//! diagnostic snapshot (version, Windows, graphics card, settings, recent errors) and keeps
//! streaming new error lines while the support window stays open. The member gives the code
//! to the founder, who reads it in the panel. A token, a password or a message is never sent:
//! only the app's own diagnostic files, and those are cleaned of anything token-shaped first.

use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use serde_json::{Value, json};
use tao::event_loop::EventLoopProxy;

use crate::{Event, updater::CURRENT};

/// Diagnostic files kept in %LOCALAPPDATA%\Allcords, streamed live as they grow.
const LOGS: [&str; 3] = ["crash.log", "stream.log", "perf.log"];
const TAIL: u64 = 8 * 1024; // bytes of each log in the first snapshot
const STREAM_MAX: usize = 40; // new lines sent per round
const ROUND: Duration = Duration::from_secs(4);
const HEARTBEAT: Duration = Duration::from_secs(18);

/// What the running app knows and the diagnostic cannot gather on its own thread.
pub struct Context {
    pub accounts: usize,
    pub screen: String,
    pub settings: Value,
}

/// allcords.com, or a local test server for a debug build.
fn base() -> String {
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("ALLCORDS_SUPPORT_URL")
        && url.starts_with("http://127.0.0.1:")
    {
        return url.trim_end_matches('/').to_owned();
    }
    "https://allcords.com".to_owned()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(format!("Allcords/{CURRENT}"))
        .http_status_as_error(false)
        .build()
        .into()
}

/// The Allcords folder, as the crash log names it.
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Allcords")
}

// ---------- keeping secrets out ----------

/// A word is cut out when it looks like a Discord token or another opaque secret. The server
/// scrubs again with a stricter rule; this is the first guard, before anything leaves the PC.
fn secret_word(word: &str) -> bool {
    let token_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let parts: Vec<&str> = word.split('.').collect();
    if parts.len() == 3
        && parts[0].len() >= 23
        && parts[1].len() >= 6
        && parts[2].len() >= 27
        && parts.iter().all(|p| !p.is_empty() && p.chars().all(token_char))
    {
        return true;
    }
    if let Some(rest) = word.strip_prefix("mfa.")
        && rest.len() >= 60
        && rest.chars().all(token_char)
    {
        return true;
    }
    let run = word.trim_matches(|c: char| {
        !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '='))
    });
    run.len() >= 50
        && run.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '='))
}

/// Cuts out token-shaped words, keeping the rest of the line as it is. A word ends at a
/// space, a quote or a `=`/`:` (so `token=<value>` is checked as its own word), while dots,
/// slashes and dashes stay inside it, so a whole token or path is seen at once.
pub fn scrub(text: &str) -> String {
    let word_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '/');
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    for c in text.chars() {
        if word_char(c) {
            word.push(c);
        } else {
            if !word.is_empty() {
                out.push_str(if secret_word(&word) { "[caché]" } else { &word });
                word.clear();
            }
            out.push(c);
        }
    }
    if !word.is_empty() {
        out.push_str(if secret_word(&word) { "[caché]" } else { &word });
    }
    out
}

// ---------- the diagnostic snapshot ----------

fn os_version() -> String {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
    let mut info: OsVersionInfoW = unsafe { std::mem::zeroed() };
    info.size = std::mem::size_of::<OsVersionInfoW>() as u32;
    if unsafe { RtlGetVersion(&mut info) } != 0 {
        return "Windows".to_owned();
    }
    let name = if info.build >= 22000 { "11" } else { "10" };
    format!("Windows {name} (build {})", info.build)
}

fn memory() -> String {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
        return String::new();
    }
    let gb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    format!(
        "{:.1} Go libres sur {:.1} Go",
        gb(status.ullAvailPhys),
        gb(status.ullTotalPhys)
    )
}

/// The name of the main graphics card, read from the first DXGI adapter.
fn graphics() -> String {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return String::new();
        };
        let Ok(adapter) = factory.EnumAdapters1(0) else {
            return String::new();
        };
        let Ok(desc) = adapter.GetDesc1() else {
            return String::new();
        };
        let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        String::from_utf16_lossy(&desc.Description[..end]).trim().to_owned()
    }
}

/// The installed WebView2 runtime version, which every account's view runs on.
fn webview() -> String {
    use webview2_com::{Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString, take_pwstr};
    use windows::core::{PCWSTR, PWSTR};
    let mut out = PWSTR::null();
    unsafe {
        if GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut out).is_err() || out.is_null() {
            return String::new();
        }
        take_pwstr(out)
    }
}

/// The names of the plugin files the member added (public plugins, no content read).
fn plugins(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".js") && !name.ends_with(".disabled.js") {
                names.push(name.trim_end_matches(".js").to_owned());
            }
            if names.len() >= 60 {
                break;
            }
        }
    }
    names.sort();
    names
}

/// The last `max` bytes of a log, by whole lines, with token-shaped words removed.
fn tail(path: &Path, max: u64) -> String {
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(max);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut text = String::new();
    if file.take(max).read_to_string(&mut text).is_err() {
        // A log written as raw bytes: read what decodes, drop the rest.
        text = String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned();
    }
    if start > 0 {
        // The first partial line is dropped, so a word is never cut in half.
        if let Some(nl) = text.find('\n') {
            text = text[nl + 1..].to_owned();
        }
    }
    scrub(text.trim())
}

fn report(ctx: &Context) -> Value {
    let dir = root();
    let crash = dir.join("crash.log");
    let crashed = std::fs::metadata(&crash)
        .ok()
        .filter(|m| m.len() > 0)
        .map(|m| {
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        });
    json!({
        "version": CURRENT,
        "os": os_version(),
        "graphics": graphics(),
        "memory": memory(),
        "webview": webview(),
        "screen": ctx.screen,
        "accounts": ctx.accounts,
        "settings": ctx.settings,
        "plugins": plugins(&dir.join("plugins")),
        "crash_at": crashed,
        "logs": {
            "crash": tail(&crash, TAIL),
            "stream": tail(&dir.join("stream.log"), TAIL),
            "perf": tail(&dir.join("perf.log"), TAIL),
        },
    })
}

// ---------- the live session ----------

pub struct Session {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Session {
    /// Signals the thread to send a last "stopped" to the server and end. It is not waited on:
    /// the UI must never freeze on the network.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.join.take();
    }
}

pub fn start(ctx: Context, proxy: EventLoopProxy<Event>) -> Session {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let join = thread::Builder::new()
        .name("allcords-support".into())
        .spawn(move || run(ctx, proxy, flag))
        .ok();
    Session { stop, join }
}

fn post(agent: &ureq::Agent, path: &str, body: &Value) -> Option<Value> {
    let mut resp = agent
        .post(&format!("{}/api/support/{path}", base()))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .ok()?;
    serde_json::from_str(&resp.body_mut().read_to_string().ok()?).ok()
}

/// A log file and where we last read up to, so only new lines are streamed.
struct Watch {
    kind: &'static str,
    path: PathBuf,
    offset: u64,
}

fn new_lines(watch: &mut Watch, out: &mut Vec<Value>) {
    let Ok(mut file) = std::fs::File::open(&watch.path) else {
        return;
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if len < watch.offset {
        watch.offset = 0; // the log was cleared or rolled over
    }
    if len <= watch.offset {
        return;
    }
    if file.seek(SeekFrom::Start(watch.offset)).is_err() {
        return;
    }
    let mut buffer = Vec::new();
    if file.take(256 * 1024).read_to_end(&mut buffer).is_err() {
        return;
    }
    watch.offset += buffer.len() as u64;
    for raw in String::from_utf8_lossy(&buffer).lines() {
        let line = scrub(raw.trim());
        if !line.is_empty() && out.len() < STREAM_MAX {
            out.push(json!({ "kind": watch.kind, "text": line }));
        }
    }
}

fn run(ctx: Context, proxy: EventLoopProxy<Event>, stop: Arc<AtomicBool>) {
    let agent = agent();
    let answer = post(&agent, "open", &json!({ "report": report(&ctx), "app": CURRENT }));
    let code = answer
        .as_ref()
        .and_then(|a| a["code"].as_str())
        .map(str::to_owned);
    let Some(code) = code else {
        let reason = answer
            .as_ref()
            .and_then(|a| a["error"].as_str())
            .unwrap_or("");
        let message = match reason {
            "limit" => "Trop de demandes de support aujourd'hui. Réessaie demain.".to_owned(),
            "off" | "" => "Le support n'est pas joignable. Vérifie ta connexion et réessaie.".to_owned(),
            other => format!("Le support a refusé la demande ({other})."),
        };
        let _ = proxy.send_event(Event::SupportStarted(Err(message)));
        return;
    };
    let _ = proxy.send_event(Event::SupportStarted(Ok(code.clone())));

    // From here on, only lines appended after the snapshot are streamed.
    let dir = root();
    let mut watches: Vec<Watch> = LOGS
        .iter()
        .map(|name| {
            let path = dir.join(name);
            let offset = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            Watch {
                kind: name.trim_end_matches(".log"),
                path,
                offset,
            }
        })
        .collect();

    let mut since_post = Duration::ZERO;
    while !stop.load(Ordering::SeqCst) {
        // Sleep in small steps so stopping is quick.
        let mut slept = Duration::ZERO;
        while slept < ROUND && !stop.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(400));
            slept += Duration::from_millis(400);
        }
        since_post += slept;
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let mut lines = Vec::new();
        for watch in &mut watches {
            new_lines(watch, &mut lines);
        }
        if lines.is_empty() && since_post < HEARTBEAT {
            continue;
        }
        since_post = Duration::ZERO;
        let answer = post(&agent, "log", &json!({ "code": code, "lines": lines }));
        if answer.map(|a| a["live"] == json!(false)).unwrap_or(false) {
            let _ = proxy.send_event(Event::SupportStopped);
            return;
        }
    }
    let _ = post(&agent, "stop", &json!({ "code": code }));
}

#[cfg(test)]
mod tests {
    use super::{graphics, memory, os_version, scrub, secret_word, webview};

    #[test]
    fn diagnostic_reads_this_machine() {
        let (os, gpu, ram, wv) = (os_version(), graphics(), memory(), webview());
        println!("os={os}\ngpu={gpu}\nram={ram}\nwebview={wv}");
        assert!(os.starts_with("Windows"), "os={os}");
        // The rest may be empty on an unusual machine, but must never panic.
    }

    // Against the local test server only. Run with:
    //   ALLCORDS_SUPPORT_URL=http://127.0.0.1:8791 cargo test ... -- --ignored --nocapture
    #[test]
    #[ignore]
    fn round_trip_on_local_server() {
        let agent = super::agent();
        let ctx = super::Context {
            accounts: 3,
            screen: "1920 x 1080 à 100 %".into(),
            settings: serde_json::json!({ "proxy": false, "language": "fr" }),
        };
        let opened = super::post(
            &agent,
            "open",
            &serde_json::json!({ "report": super::report(&ctx), "app": super::CURRENT }),
        )
        .expect("open");
        let code = opened["code"].as_str().expect("code").to_owned();
        println!("code={code}");
        let logged = super::post(
            &agent,
            "log",
            &serde_json::json!({ "code": code, "lines": [{ "kind": "crash", "text": "boom here" }] }),
        )
        .expect("log");
        assert_eq!(logged["live"], serde_json::json!(true));
        let stopped = super::post(&agent, "stop", &serde_json::json!({ "code": code })).expect("stop");
        assert_eq!(stopped["ok"], serde_json::json!(true));
    }

    #[test]
    fn tokens_are_cut_out() {
        let token = format!("{}.{}.{}", "A".repeat(24), "b".repeat(6), "C".repeat(38));
        assert!(secret_word(&token));
        assert!(secret_word(&format!("mfa.{}", "z".repeat(70))));
        assert!(secret_word(&"Q".repeat(60)));
        // Ordinary words and short ones stay.
        assert!(!secret_word("panic"));
        assert!(!secret_word("main.rs:1883"));
        assert!(!secret_word("3.14.0"));
        let scrubbed = scrub(&format!("login token={token} end"));
        assert!(!scrubbed.contains(&token) && scrubbed.contains("[caché]") && scrubbed.contains("end"));
        // Spacing is kept, so lines stay readable.
        assert_eq!(scrub("a\n  b   c"), "a\n  b   c");
    }
}
