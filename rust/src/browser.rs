use crate::{
    Event,
    capture::{Frame, Key},
    profiles::Profile,
};
use anyhow::{Context, Result, ensure};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};
use tao::{event_loop::EventLoopProxy, window::Window};
use url::Url;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    CallDevToolsProtocolMethodCompletedHandler, ClearBrowsingDataCompletedHandler,
    DOMContentLoadedEventHandler, DevToolsProtocolEventReceivedEventHandler,
    DocumentTitleChangedEventHandler, FocusChangedEventHandler,
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
        COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED, ICoreWebView2_2, ICoreWebView2_8, ICoreWebView2_13,
        ICoreWebView2_17, ICoreWebView2_19, ICoreWebView2_27, ICoreWebView2Environment7, ICoreWebView2Environment12,
        ICoreWebView2, ICoreWebView2Profile2, ICoreWebView2Profile8, ICoreWebView2Settings4,
    },
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    ScreenCaptureStartingEventHandler, WebMessageReceivedEventHandler, take_pwstr,
};
use windows::{
    Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT},
    core::{BOOL, HSTRING, Interface, PWSTR},
};
use wry::{
    NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
};

const STEREO_SCRIPT: &str = include_str!("stereo.js");
const ACTIVITY_SCRIPT: &str = include_str!("activity.js");
/// Snow over Discord during the Christmas season.
const SNOW_SCRIPT: &str = include_str!("snow.js");
const CAPTURE_SCRIPT: &str = include_str!("native_capture.js");

#[derive(serde::Deserialize)]
struct CaptureMessage {
    #[serde(rename = "type")]
    kind: String,
    request: String,
}

pub fn set_capture_preference(web: &WebView, enabled: bool) -> wry::Result<()> {
    web.evaluate_script(&format!(
        "window.__allcordsNativeCaptureEnabled = {enabled};"
    ))
}

pub fn set_sharp_camera(web: &WebView, enabled: bool) -> wry::Result<()> {
    web.evaluate_script(&format!("window.__allcordsSharpCamera = {enabled};"))
}

pub fn post_capture_frame(
    web: &WebView,
    key: &Key,
    frame: &Frame,
    surface: &str,
    fps: u32,
    audio: bool,
) -> Result<()> {
    ensure!(
        web.url().is_ok_and(|url| account_page(&url)),
        "La page Discord a changé."
    );
    let metadata = serde_json::json!({"type":"native-capture-frame","request":key.request,
        "width":frame.width,"height":frame.height,"surface":surface,"fps":fps,"audio":audio,
        "format":if frame.nv12 { "NV12" } else { "BGRA" }});
    unsafe {
        let environment = web.environment().cast::<ICoreWebView2Environment12>()?;
        let core = web.webview().cast::<ICoreWebView2_17>()?;
        let shared = environment.CreateSharedBuffer(frame.pixels.len() as u64)?;
        let mut pointer = std::ptr::null_mut();
        shared.Buffer(&mut pointer)?;
        ensure!(!pointer.is_null(), "Tampon de capture indisponible.");
        std::ptr::copy_nonoverlapping(frame.pixels.as_ptr(), pointer, frame.pixels.len());
        let result = core.PostSharedBufferToScript(
            &shared,
            COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
            &HSTRING::from(metadata.to_string()),
        );
        let _ = shared.Close();
        result?;
    }
    Ok(())
}

/// Sends 20 ms of the PC's sound (interleaved stereo f32, 48 kHz) to the page.
pub fn post_capture_audio(web: &WebView, key: &Key, samples: &[f32]) -> Result<()> {
    ensure!(
        web.url().is_ok_and(|url| account_page(&url)),
        "La page Discord a changé."
    );
    let metadata = serde_json::json!({"type":"native-capture-audio","request":key.request,
        "frames":samples.len() / crate::audio::CHANNELS as usize,
        "channels":crate::audio::CHANNELS,"rate":crate::audio::RATE});
    let bytes = std::mem::size_of_val(samples);
    unsafe {
        let environment = web.environment().cast::<ICoreWebView2Environment12>()?;
        let core = web.webview().cast::<ICoreWebView2_17>()?;
        let shared = environment.CreateSharedBuffer(bytes as u64)?;
        let mut pointer = std::ptr::null_mut();
        shared.Buffer(&mut pointer)?;
        ensure!(!pointer.is_null(), "Tampon audio indisponible.");
        std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), pointer, bytes);
        let result = core.PostSharedBufferToScript(
            &shared,
            COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
            &HSTRING::from(metadata.to_string()),
        );
        let _ = shared.Close();
        result?;
    }
    Ok(())
}

/// Sends a JSON message to an account's page.
pub fn post_message(web: &WebView, value: &serde_json::Value) {
    unsafe {
        let _ = web.webview().PostWebMessageAsJson(&HSTRING::from(value.to_string()));
    }
}

pub fn end_capture(web: &WebView, key: &Key, message: &str) {
    let value =
        serde_json::json!({"type":"native-capture-end","request":key.request,"message":message});
    unsafe {
        let _ = web
            .webview()
            .PostWebMessageAsJson(&HSTRING::from(value.to_string()));
    }
}

fn stereo_preference_script(enabled: bool, revision: u64) -> String {
    format!(
        r#"(() => {{
            if (location.origin !== 'https://discord.com' || window !== window.top) return;
            if (window.__allcordsStereo) window.__allcordsStereo.setEnabled({enabled}, {revision});
            else if ((window.__allcordsStereoConfig?.revision ?? -1) <= {revision}) {{
                window.__allcordsStereoConfig = {{enabled: {enabled}, revision: {revision}}};
            }}
        }})();"#
    )
}

#[derive(Clone, Default)]
pub struct StereoScripts {
    revision: Rc<Cell<u64>>,
    registered: Rc<RefCell<Option<String>>>,
}

impl StereoScripts {
    pub fn sync(&self, web: &WebView, enabled: bool) -> wry::Result<()> {
        web.evaluate_script(&stereo_preference_script(enabled, self.revision.get()))
    }

    pub fn set(&self, web: &WebView, enabled: bool) -> Result<()> {
        let revision = self.revision.get() + 1;
        self.revision.set(revision);
        self.sync(web, enabled)?;

        let core = web.webview();
        let registration_core = core.clone();
        let state = self.clone();
        let script = HSTRING::from(stereo_preference_script(enabled, revision));
        unsafe {
            core.AddScriptToExecuteOnDocumentCreated(
                &script,
                &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
                    move |result, id| {
                        if result.is_ok() {
                            let obsolete = if state.revision.get() == revision {
                                state.registered.borrow_mut().replace(id)
                            } else {
                                Some(id)
                            };
                            if let Some(obsolete) = obsolete {
                                let _ = registration_core.RemoveScriptToExecuteOnDocumentCreated(
                                    &HSTRING::from(obsolete),
                                );
                            }
                        }
                        Ok(())
                    },
                )),
            )?;
        }
        Ok(())
    }
}

pub const READ_ACCOUNT: &str = include_str!("account.js");

/// Shared by every view of the single WebView2 environment. Turns off Edge services
/// Discord never uses (SmartScreen, translation, sync, shopping, the spare renderer
/// kept warm for new tabs) so fewer and smaller helper processes run. Lets WebRTC
/// encode H.264 streams on the graphics card (Media Foundation) instead of the CPU.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,\
SpareRendererForSitePerProcess,Translate,msEdgeTranslate,msEdgeShopping,msImplicitSignin,\
AutofillServerCommunication,msEdgeCollections,msShowReadingList \
--disable-background-networking --disable-component-update --disable-domain-reliability \
--disable-sync --no-pings \
--enable-features=MediaFoundationH264CbpEncoding";

/// What to tell the user when the camera does not start, from the browser's error name.
pub(crate) fn camera_problem(error: &str, label: &str) -> String {
    match error {
        "NotReadableError" | "AbortError" => "La caméra n'a pas pu démarrer : elle est sans doute déjà utilisée par un autre programme \
(OBS, Logi Capture, SmartBlur, Discord…). Ferme-le ou choisis une autre caméra."
            .into(),
        "NotAllowedError" => "La caméra est bloquée. Vérifie Paramètres Windows › Confidentialité › Caméra.".into(),
        "NotFoundError" | "OverconstrainedError" => "Cette caméra est introuvable. Choisis-en une autre dans la liste.".into(),
        "NoFrames" if label.to_lowercase().contains("obs") => {
            "OBS Virtual Camera n'envoie aucune image : dans OBS, clique sur « Démarrer la caméra virtuelle ».".into()
        }
        "NoFrames" => format!("La caméra {label} est ouverte mais n'envoie aucune image."),
        _ => "La caméra n'a pas pu démarrer.".into(),
    }
}

/// Lets WebView2 trim a hidden view's caches; restored as soon as it is shown again.
pub fn set_low_memory(web: &WebView, low: bool) {
    unsafe {
        if let Ok(core) = web.webview().cast::<ICoreWebView2_19>() {
            let _ = core.SetMemoryUsageTargetLevel(if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            });
        }
    }
}

/// Unread state from Discord's tab title: `(3) Discord | …` has three mentions,
/// `• Discord | …` has unread messages without mentions.
pub fn unread_from_title(title: &str) -> Option<u32> {
    let title = title.trim_start();
    if let Some(rest) = title.strip_prefix('(')
        && let Some((count, _)) = rest.split_once(')')
        && let Ok(count) = count.trim().parse::<u32>()
    {
        return Some(count.max(1));
    }
    title.starts_with('•').then_some(0)
}

pub fn https_link(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https" && url.username().is_empty() && url.password().is_none())
        .then_some(url)
}

pub fn discord_url(value: &str) -> Option<Url> {
    let url = https_link(value)?;
    (url.host_str() == Some("discord.com") && url.port().is_none()).then_some(url)
}

/// Pages an account view may load itself: Discord's own sites (and about:blank).
pub fn stays_in_app(value: &str) -> bool {
    if value == "about:blank" {
        return true;
    }
    let Some(url) = https_link(value) else { return false };
    if url.port().is_some() {
        return false;
    }
    let host = url.host_str().unwrap_or("");
    ["discord.com", "discordapp.com", "discord.gg", "discord.new", "discord.gift"]
        .iter()
        .any(|base| host == *base || host.strip_suffix(base).is_some_and(|sub| sub.ends_with('.')))
}

pub fn account_page(value: &str) -> bool {
    discord_url(value).is_some_and(|url| {
        matches!(url.path(), "/app" | "/app/") || url.path().starts_with("/channels/")
    })
}

pub fn channel_url(value: &str) -> Option<String> {
    let mut url = discord_url(value)?;
    if !url.path().starts_with("/channels/") {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

pub fn silent(web: &WebView) -> bool {
    let Ok(core) = web.webview().cast::<ICoreWebView2_8>() else {
        return false;
    };
    let mut audible = BOOL(0);
    unsafe { core.IsDocumentPlayingAudio(&mut audible).is_ok() && !audible.as_bool() }
}

pub fn build(
    window: &Window,
    context: &mut WebContext,
    directory: &Path,
    plugins_dir: &Path,
    background_dir: &Path,
    profile: &Profile,
    bounds: Rect,
    generation: u64,
    proxy: &EventLoopProxy<Event>,
    resume_url: Option<&str>,
    permissions: &crate::permissions::Store,
    capture_preference: Rc<Cell<bool>>,
) -> Result<WebView> {
    let popup_proxy = proxy.clone();
    let popup_id = profile.id.clone();
    let stereo_preference = profile
        .stereo
        .map(|enabled| stereo_preference_script(enabled, 0))
        .unwrap_or_default();
    let native_capture = profile.native_capture.unwrap_or(true);
    let sharp_camera = profile.sharp_camera.unwrap_or(false);
    // The Vencord mod is baked into the document-start script, so a profile with it
    // turned off never carries its code at all.
    let vencord = if profile.vencord == Some(true) {
        crate::vencord::injection(plugins_dir)
    } else {
        String::new()
    };
    // A custom background works without the mod: it is only injected CSS.
    let background = crate::background::injection(background_dir);
    // La neige ne tombe sur Discord que si le mode Noël est allumé.
    let snow = if crate::native_shell::christmas_season() { SNOW_SCRIPT } else { "" };
    let web = WebViewBuilder::new_with_web_context(context)
        .with_profile_name(profile.browser_name())
        .with_initialization_script(format!(
            "window.__allcordsNativeCaptureEnabled = {native_capture};\nwindow.__allcordsSharpCamera = {sharp_camera};\n{CAPTURE_SCRIPT}\n{ACTIVITY_SCRIPT}\n{stereo_preference}\n{STEREO_SCRIPT}\n{snow}\n{background}\n{vencord}"
        ))
        // The proxy, when the user set one, rides with the engine arguments: every
        // account shares one WebView2 environment, so it is the same for all of them
        // and only changes when Allcords starts again.
        .with_additional_browser_args(format!("{BROWSER_ARGS}{}", crate::network::browser_argument()))
        .with_browser_accelerator_keys(false)
        .with_devtools(false)
        .with_focused(false)
        .with_visible(false)
        .with_background_color((16, 16, 16, 255))
        .with_bounds(bounds)
        // An account view only ever shows Discord: any other page opens in the browser.
        .with_navigation_handler({
            let proxy = proxy.clone();
            let id = profile.id.clone();
            move |url| {
                if stays_in_app(&url) {
                    return true;
                }
                if https_link(&url).is_some() {
                    let _ = proxy.send_event(Event::Link(id.clone(), generation, url));
                }
                false
            }
        })
        .with_new_window_req_handler(move |url, _| {
            if https_link(&url).is_some() {
                let _ = popup_proxy.send_event(Event::Link(popup_id.clone(), generation, url));
            }
            NewWindowResponse::Deny
        })
        .build_as_child(window)
        .context("Impossible d’ouvrir WebView2.")?;

    unsafe {
        let core = web.webview();
        let environment = web.environment().cast::<ICoreWebView2Environment7>()?;
        let mut folder = PWSTR::null();
        environment.UserDataFolder(&mut folder)?;
        ensure!(
            std::fs::canonicalize(take_pwstr(folder))? == std::fs::canonicalize(directory)?,
            "WebView2 a ouvert un dossier de données différent."
        );
        let mut name = PWSTR::null();
        core.cast::<ICoreWebView2_13>()?
            .Profile()?
            .ProfileName(&mut name)?;
        ensure!(
            take_pwstr(name) == profile.browser_name(),
            "WebView2 a ouvert un profil différent."
        );

        let settings = core.Settings()?;
        settings.SetIsWebMessageEnabled(true)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings4>()?
            .SetIsPasswordAutosaveEnabled(false)?;
        permissions.register(&core, profile.id.clone(), generation, proxy.clone())?;

        // A direct browser capture request must not silently open the browser picker
        // while native sharing is selected. Standard sharing remains opt-in.
        if let Ok(capture_core) = core.cast::<ICoreWebView2_27>() {
            let mut capture_token = 0;
            let capture_proxy = proxy.clone();
            let capture_id = profile.id.clone();
            capture_core.add_ScreenCaptureStarting(
                &ScreenCaptureStartingEventHandler::create(Box::new(move |_, args| {
                    if capture_preference.get()
                        && let Some(args) = args
                    {
                        args.SetCancel(true)?;
                        let _ = capture_proxy
                            .send_event(Event::CaptureBypassed(capture_id.clone(), generation));
                    }
                    Ok(())
                })),
                &mut capture_token,
            )?;
        }

        let mut token = 0;
        let message_proxy = proxy.clone();
        let message_id = profile.id.clone();
        // Only a profile with the mod enabled shows the plugins page.
        let message_plugins = (profile.vencord == Some(true)).then(|| plugins_dir.to_path_buf());
        core.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
                if let Some(args) = args {
                    let mut source = PWSTR::null();
                    args.Source(&mut source)?;
                    if !account_page(&take_pwstr(source)) {
                        return Ok(());
                    }
                    let mut raw = PWSTR::null();
                    args.WebMessageAsJson(&mut raw)?;
                    let raw = take_pwstr(raw);
                    // "Verify" / "Open Folder" buttons of the mod's User Plugins page.
                    if raw.len() <= 512
                        && let Some(dir) = &message_plugins
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("plugins-folder")
                    {
                        let nonce = value.get("nonce").and_then(|n| n.as_u64()).unwrap_or(0);
                        let action = value.get("action").and_then(|a| a.as_str()).unwrap_or("");
                        let file = value.get("file").and_then(|f| f.as_str()).unwrap_or("");
                        let status = match action {
                            // Answered before the view goes away, then the account reopens.
                            "reload" => "reloading",
                            "list" => "listed",
                            "toggle" => crate::vencord::toggle_plugin(dir, file),
                            _ => plugins_folder(dir, action),
                        };
                        if let Some(sender) = sender {
                            let mut reply = serde_json::json!({
                                "type": "plugins-folder", "nonce": nonce, "status": status,
                            });
                            if action == "list" {
                                reply["files"] = crate::vencord::list_plugins(dir).into();
                            }
                            let _ = sender.PostWebMessageAsJson(&HSTRING::from(reply.to_string()));
                        }
                        if action == "reload" {
                            let _ = message_proxy.send_event(Event::ReloadPlugins(message_id.clone(), generation));
                        }
                        return Ok(());
                    }
                    // A plugin's own api.log(...): Allcords has no DevTools, so the line
                    // goes to plugin.log next to the plugins folder, where it can be read.
                    if let Some(dir) = &message_plugins
                        && raw.len() <= 8 * 1024
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("plugin-log")
                    {
                        if let Some(text) = value.get("text").and_then(|t| t.as_str()) {
                            crate::vencord::append_plugin_log(dir, text);
                        }
                        return Ok(());
                    }
                    // Translation plugins (vencord/translate-bridge.js): Allcords fetches the
                    // translation service the page's CSP refuses, off the UI thread.
                    if message_plugins.is_some()
                        && raw.len() <= 20 * 1024
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("translate-fetch")
                    {
                        let nonce = value.get("nonce").and_then(|n| n.as_u64()).unwrap_or(0);
                        let url = value.get("url").and_then(|u| u.as_str()).unwrap_or("").to_string();
                        let proxy = message_proxy.clone();
                        let id = message_id.clone();
                        std::thread::spawn(move || {
                            let reply = crate::translate::fetch(nonce, &url);
                            let _ = proxy.send_event(Event::TranslateReply(id, generation, reply));
                        });
                        return Ok(());
                    }
                    // AutoCorrect (house plugin): the page's CSP refuses api.groq.com, so
                    // Allcords posts the request itself, off the UI thread. The key and the
                    // text travel to the service and nowhere else — never to a log.
                    if message_plugins.is_some()
                        && raw.len() <= 80 * 1024
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("ai-fetch")
                    {
                        let nonce = value.get("nonce").and_then(|n| n.as_u64()).unwrap_or(0);
                        let text = |name: &str| {
                            value.get(name).and_then(|v| v.as_str()).unwrap_or("").to_string()
                        };
                        let (url, key, body) = (text("url"), text("key"), text("body"));
                        let proxy = message_proxy.clone();
                        let id = message_id.clone();
                        std::thread::spawn(move || {
                            let reply = crate::ai::fetch(nonce, &url, &key, &body);
                            let _ = proxy.send_event(Event::TranslateReply(id, generation, reply));
                        });
                        return Ok(());
                    }
                    // Short status lines from the Allcords plugin (server invite), kept in the local log.
                    if raw.len() <= 512
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("allcords-log")
                        && let Some(line) = value.get("line").and_then(|l| l.as_str())
                    {
                        let line: String = line.chars().filter(|c| !c.is_control()).take(200).collect();
                        crate::capture::stream_log(&format!("allcords: {line}"));
                        return Ok(());
                    }
                    // Stream statistics from native_capture.js, kept in a local log.
                    if raw.len() <= 8192
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("capture-stats")
                        && let Some(stats) = value.get("stats")
                    {
                        crate::capture::stream_log(&format!("discord: {stats}"));
                        return Ok(());
                    }
                    // Video received from others (activity.js), kept in the same local log.
                    if raw.len() <= 8192
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("receive-stats")
                        && let Some(streams) = value.get("streams")
                    {
                        crate::capture::stream_log(&format!("reception: {streams}"));
                        return Ok(());
                    }
                    // Camera start-up outcome from activity.js.
                    if raw.len() <= 1024
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("camera")
                    {
                        let text = |name: &str| {
                            value.get(name).and_then(|v| v.as_str()).unwrap_or("").chars().take(160).collect::<String>()
                        };
                        let ok = value.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                        crate::capture::stream_log(&format!(
                            "camera: ok={ok} label={:?} error={:?} detail={:?}",
                            text("label"), text("error"), text("detail")
                        ));
                        if !ok {
                            let _ = message_proxy.send_event(Event::CameraFailed(
                                message_id.clone(),
                                generation,
                                camera_problem(&text("error"), &text("label")),
                            ));
                        }
                        return Ok(());
                    }
                    // Resolution fitted to the bitrate Discord grants (native_capture.js).
                    if raw.len() <= 256
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                        && value.get("type").and_then(|t| t.as_str()) == Some("capture-size")
                        && let Some(request) = value.get("request").and_then(|r| r.as_str())
                        && uuid::Uuid::parse_str(request).is_ok()
                        && let Some(height) = value.get("height").and_then(|h| h.as_u64())
                        && matches!(height, 360 | 480 | 540 | 720 | 1080)
                    {
                        // Frame rate Discord allows; absent or out of range: no limit.
                        let fps = value
                            .get("fps")
                            .and_then(|f| f.as_u64())
                            .filter(|f| (5..=60).contains(f))
                            .unwrap_or(0) as u32;
                        let key = Key {
                            profile: message_id.clone(),
                            generation,
                            request: request.to_string(),
                        };
                        let _ = message_proxy.send_event(Event::CaptureLimit(key, height as u32, fps));
                        return Ok(());
                    }
                    if raw.len() <= 256
                        && let Ok(message) = serde_json::from_str::<CaptureMessage>(&raw)
                        && uuid::Uuid::parse_str(&message.request).is_ok()
                    {
                        let key = Key {
                            profile: message_id.clone(),
                            generation,
                            request: message.request,
                        };
                        let event = match message.kind.as_str() {
                            "capture-request" => Event::CaptureRequested(key),
                            "capture-ack" => Event::CaptureAcknowledged(key),
                            "capture-ready" => Event::CaptureReady(key),
                            "capture-stop" => Event::CaptureStopped(key),
                            _ => return Ok(()),
                        };
                        let _ = message_proxy.send_event(event);
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        let navigation_proxy = proxy.clone();
        let navigation_id = profile.id.clone();
        core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    // Allcords leaves Discord through about:blank so its unload handlers run.
                    if uri == "about:blank" {
                        return Ok(());
                    }
                    if discord_url(&uri).is_none() {
                        args.SetCancel(true)?;
                        let mut initiated = BOOL(0);
                        args.IsUserInitiated(&mut initiated)?;
                        if initiated.as_bool() && https_link(&uri).is_some() {
                            let _ = navigation_proxy.send_event(Event::Link(
                                navigation_id.clone(),
                                generation,
                                uri,
                            ));
                        }
                    } else {
                        let _ = navigation_proxy.send_event(Event::CaptureNavigation(
                            navigation_id.clone(),
                            generation,
                        ));
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let title_proxy = proxy.clone();
        let title_id = profile.id.clone();
        core.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    let mut title = PWSTR::null();
                    sender.DocumentTitle(&mut title)?;
                    let _ = title_proxy.send_event(Event::Title(
                        title_id.clone(),
                        generation,
                        take_pwstr(title),
                    ));
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Show Discord as soon as its document is parsed: Discord then draws its own
        // loading screen instead of Allcords waiting for every resource to finish.
        let shown_proxy = proxy.clone();
        let shown_id = profile.id.clone();
        core.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(
            &DOMContentLoadedEventHandler::create(Box::new(move |_, _| {
                let _ = shown_proxy.send_event(Event::BrowserShown(shown_id.clone(), generation));
                Ok(())
            })),
            &mut token,
        )?;

        let loaded_proxy = proxy.clone();
        let id = profile.id.clone();
        core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut error = COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED;
                    let mut success = BOOL(0);
                    args.IsSuccess(&mut success)?;
                    args.WebErrorStatus(&mut error)?;
                    if success.as_bool()
                        || error != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
                    {
                        let _ = loaded_proxy.send_event(Event::BrowserLoaded(
                            id.clone(),
                            generation,
                            success.as_bool(),
                        ));
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let key_proxy = proxy.clone();
        let focus_proxy = proxy.clone();
        let focus_id = profile.id.clone();
        web.controller().add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                let _ = focus_proxy.send_event(Event::BrowserFocused(focus_id.clone(), generation));
                Ok(())
            })),
            &mut token,
        )?;
        web.controller().add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
                    let mut key = 0;
                    args.KeyEventKind(&mut kind)?;
                    args.VirtualKey(&mut key)?;
                    if matches!(
                        kind,
                        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                            | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                    ) && key == u32::from(b'K')
                        && GetKeyState(VK_CONTROL.0 as i32) < 0
                        && GetKeyState(VK_SHIFT.0 as i32) < 0
                    {
                        args.SetHandled(true)?;
                        let _ = key_proxy.send_event(Event::Picker);
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
    }

    let start = resume_url.unwrap_or_else(|| profile.start_url());
    if profile.vencord == Some(true) {
        widen_csp_then_load(&web, start)?;
    } else {
        web.load_url(start)?;
    }
    Ok(web)
}

/// Discord pages a profile with the extensions turned on may load.
const CSP_PATTERNS: &str = r#"{"patterns":[
{"urlPattern":"https://discord.com/*","resourceType":"Document","requestStage":"Response"},
{"urlPattern":"https://ptb.discord.com/*","resourceType":"Document","requestStage":"Response"},
{"urlPattern":"https://canary.discord.com/*","resourceType":"Document","requestStage":"Response"}]}"#;

/// Extensions on: every Discord document gets its Content-Security-Policy widened
/// with the plugins' services (csp.rs) before the page runs, then the account
/// loads. If DevTools interception is unavailable, the page loads unchanged.
fn widen_csp_then_load(web: &WebView, url: &str) -> Result<()> {
    unsafe {
        let core = web.webview();
        let receiver = core.GetDevToolsProtocolEventReceiver(&HSTRING::from("Fetch.requestPaused"))?;
        let mut token = 0;
        receiver.add_DevToolsProtocolEventReceived(
            &DevToolsProtocolEventReceivedEventHandler::create(Box::new(|sender, args| {
                let (Some(sender), Some(args)) = (sender, args) else {
                    return Ok(());
                };
                let mut raw = PWSTR::null();
                args.ParameterObjectAsJson(&mut raw)?;
                let params: serde_json::Value =
                    serde_json::from_str(&take_pwstr(raw)).unwrap_or_default();
                let Some(id) = params.get("requestId").and_then(|v| v.as_str()) else {
                    return Ok(());
                };
                let plain = serde_json::json!({ "requestId": id });
                let page = params
                    .pointer("/request/url")
                    .and_then(|u| u.as_str())
                    .and_then(|u| u.split(['?', '#']).next())
                    .unwrap_or("?")
                    .to_string();
                // No policy to widen: the page goes through untouched.
                let Some(headers) = params.get("responseHeaders").and_then(crate::csp::widen_headers)
                else {
                    continue_unchanged(&sender, &plain);
                    return Ok(());
                };
                let code = params
                    .get("responseStatusCode")
                    .and_then(|c| c.as_u64())
                    .unwrap_or(200);
                // The widened headers only take effect when Allcords hands the document
                // back itself: Chromium ignores headers passed to `Fetch.continueResponse`,
                // which is why the policy stayed as Discord sent it. So: read the body,
                // then fulfil the request with it and the widened policy.
                let id = id.to_string();
                let body_request = plain.clone();
                let unchanged = sender.clone();
                let fulfil = sender.clone();
                sender.CallDevToolsProtocolMethod(
                    &HSTRING::from("Fetch.getResponseBody"),
                    &HSTRING::from(body_request.to_string()),
                    &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, answer| {
                        let answer: serde_json::Value = result
                            .is_ok()
                            .then(|| answer.to_string())
                            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                            .unwrap_or_default();
                        let Some(body) = answer.get("body").and_then(|b| b.as_str()) else {
                            crate::capture::stream_log("csp: page illisible, chargée telle quelle");
                            continue_unchanged(&unchanged, &plain);
                            return Ok(());
                        };
                        let body = match answer.get("base64Encoded").and_then(|b| b.as_bool()) {
                            Some(true) => body.to_string(),
                            _ => crate::background::base64(body.as_bytes()),
                        };
                        let filled = serde_json::json!({
                            "requestId": id, "responseCode": code,
                            "responseHeaders": headers, "body": body,
                        });
                        fulfil.CallDevToolsProtocolMethod(
                            &HSTRING::from("Fetch.fulfillRequest"),
                            &HSTRING::from(filled.to_string()),
                            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
                                if result.is_ok() {
                                    crate::capture::stream_log(&format!("csp: politique élargie pour {page}"));
                                } else {
                                    // Never leave the page hanging: let it through unchanged.
                                    crate::capture::stream_log("csp: élargissement refusé, page chargée telle quelle");
                                    continue_unchanged(&unchanged, &plain);
                                }
                                Ok(())
                            })),
                        )?;
                        Ok(())
                    })),
                )?;
                Ok(())
            })),
            &mut token,
        )?;
        let navigate = core.clone();
        let url = url.to_string();
        core.CallDevToolsProtocolMethod(
            &HSTRING::from("Fetch.enable"),
            &HSTRING::from(CSP_PATTERNS),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
                if let Err(error) = result {
                    crate::capture::stream_log(&format!("csp: interception indisponible ({error})"));
                }
                navigate.Navigate(&HSTRING::from(url.as_str()))
            })),
        )?;
    }
    Ok(())
}

fn continue_unchanged(core: &ICoreWebView2, plain: &serde_json::Value) {
    unsafe {
        let _ = core.CallDevToolsProtocolMethod(
            &HSTRING::from("Fetch.continueResponse"),
            &HSTRING::from(plain.to_string()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        );
    }
}

pub fn delete(web: &WebView, id: String, proxy: EventLoopProxy<Event>) -> Result<()> {
    unsafe {
        let profile = web.webview().cast::<ICoreWebView2_13>()?.Profile()?;
        let delete = profile.cast::<ICoreWebView2Profile8>()?;
        profile
            .cast::<ICoreWebView2Profile2>()?
            .ClearBrowsingDataAll(&ClearBrowsingDataCompletedHandler::create(Box::new(
                move |cleared| {
                    let result = cleared
                        .and_then(|()| delete.Delete())
                        .map_err(|error| error.to_string());
                    let _ = proxy.send_event(Event::Deleted(id, result));
                    Ok(())
                },
            )))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_problems_are_explained() {
        assert!(camera_problem("NotReadableError", "").contains("autre programme"));
        assert!(camera_problem("NoFrames", "OBS Virtual Camera").contains("Démarrer la caméra virtuelle"));
        assert!(camera_problem("NotAllowedError", "").contains("Confidentialité"));
    }

    #[test]
    fn unread_state_is_read_from_the_discord_title() {
        assert_eq!(unread_from_title("(3) Discord | #général"), Some(3));
        assert_eq!(unread_from_title("(0) Discord"), Some(1));
        assert_eq!(unread_from_title("• Discord | Amis"), Some(0));
        assert_eq!(unread_from_title("Discord | Amis"), None);
        assert_eq!(unread_from_title("(beta) Discord"), None);
    }

    #[test]
    fn account_views_only_load_discord() {
        for url in [
            "https://discord.com/login",
            "https://discord.com/channels/@me",
            "https://canary.discord.com/app",
            "https://discordapp.com/oauth2/authorize?x=1",
            "https://discord.gg/abc",
            "about:blank",
        ] {
            assert!(stays_in_app(url), "{url}");
        }
        for url in [
            "http://discord.com/app",
            "https://discord.com.evil.example/app",
            "https://evildiscord.com/",
            "https://name@discord.com/app",
            "https://discord.com:444/app",
            "https://example.com/",
            "javascript:alert(1)",
            "file:///C:/Windows",
            "data:text/html,x",
        ] {
            assert!(!stays_in_app(url), "{url}");
        }
    }

    #[test]
    fn account_reading_is_limited_to_discord_account_pages() {
        assert!(account_page("https://discord.com/channels/@me"));
        assert!(account_page("https://discord.com/app/"));
        for url in [
            "https://discord.com/login",
            "http://discord.com/app",
            "https://discord.com.example/app",
            "https://name@discord.com/app",
            "https://discord.com:444/app",
        ] {
            assert!(!account_page(url));
        }
    }
}

/// Handles the plugins folder buttons: `check` creates the folder (and its starter
/// files) only when it is missing; `open` makes sure it exists, then opens it in
/// Explorer. Returns "present", "created", "opened" or "error".
fn plugins_folder(dir: &Path, action: &str) -> &'static str {
    let existed = dir.is_dir();
    if !existed {
        crate::vencord::prepare_plugins_dir(dir);
        if !dir.is_dir() {
            return "error";
        }
    }
    match action {
        "check" if existed => "present",
        "check" => "created",
        "open" => {
            use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
            use windows::core::{PCWSTR, w};
            let result = unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    &HSTRING::from(dir.as_os_str()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            if result.0 as isize > 32 { "opened" } else { "error" }
        }
        _ => "error",
    }
}

#[cfg(test)]
mod plugins_folder_tests {
    use super::plugins_folder;

    #[test]
    fn check_creates_only_when_missing() {
        let dir = std::env::temp_dir().join(format!("allcords-plugins-folder-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(plugins_folder(&dir, "check"), "created");
        assert!(dir.join("README.txt").exists(), "fichiers de départ créés");
        std::fs::write(dir.join("mine.js"), "1").unwrap();
        assert_eq!(plugins_folder(&dir, "check"), "present");
        assert!(dir.join("mine.js").exists(), "rien n'est touché quand le dossier existe");
        assert_eq!(plugins_folder(&dir, "nope"), "error");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
