#![cfg_attr(not(test), windows_subsystem = "windows")]

mod ads;
mod ai;
mod background;
mod browser;
mod capture;
mod christmas_lights;
mod csp;
mod native_shell;
mod network;
mod overlay;
mod permissions;
mod profiles;
mod signing;
mod support;
mod terms;
mod audio;
mod lang;
mod tray;
mod translate;
mod tsx;
mod updater;
mod vencord;

use anyhow::{Context, Result, bail, ensure};
use overlay::Cutout;
use profiles::{Profile, Profiles};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    env,
    ffi::c_void,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use tao::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{Event as WindowEventLoop, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::windows::{IconExtWindows, WindowExtWindows},
    window::{Icon, Theme, Window, WindowBuilder},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, WAIT_OBJECT_0},
        Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
        },
        System::Threading::{
            CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
            WaitForSingleObject,
        },
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL},
        },
    },
    core::{HSTRING, PCWSTR, w},
};
use wry::{Rect, WebContext, WebView, WebViewExtWindows};

const LOGO: &[u8] = include_bytes!("../assets/logo.png");
/// Logo with a Santa hat, shown during the Christmas season.
const LOGO_CHRISTMAS: &[u8] = include_bytes!("../assets/logo-christmas.png");
/// Decorated tree of the home page during the Christmas season.
const CHRISTMAS_TREE: &[u8] = include_bytes!("../assets/christmas-tree.png");
const HEADER_HEIGHT: i32 = 46;
const MIN_WIDTH: f64 = 480.0;
const MIN_HEIGHT: f64 = 400.0;
const POLL_INTERVAL: Duration = Duration::from_secs(1);
const AVATAR_RETRY_INTERVAL: Duration = Duration::from_secs(5);
const AVATAR_REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const CLEANUP_INTERVAL: Duration = Duration::from_secs(10);
/// The accounts left most recently stay loaded for a while, so switching back to
/// them is instant instead of reloading Discord.
const WARM_TABS: usize = 3;
const WARM_TAB_GRACE: Duration = Duration::from_secs(10 * 60);
const COLD_TAB_GRACE: Duration = Duration::from_secs(60);
/// A hidden view keeps its full memory this long, so quick back-and-forth switches
/// never land on a trimmed page.
const LOW_MEMORY_DELAY: Duration = Duration::from_secs(30);
/// How long a view keeps running after leaving Discord, so the page can unload and
/// finish its pending storage writes before WebView2 closes the view.
const RETIRE_DELAY: Duration = Duration::from_millis(2500);

/// Projects the extension engine is built from (see NOTICE), shown on the home banner.
pub const CREDITS: [(&str, &str); 3] = [
    ("Nightcord", "https://source.nightcord.st/nightcord/nightcord"),
    ("Equicord", "https://github.com/Equicord/Equicord"),
    ("Vencord", "https://github.com/Vendicated/Vencord"),
];

enum Command {
    Home,
    Open {
        id: String,
    },
    OpenCredit {
        index: u8,
    },
    /// A click on the home page's sponsor panel.
    OpenSponsor,
    Add,
    Overlay {
        cutout: Option<Cutout>,
    },
    Reload,
    SetStereo {
        enabled: bool,
    },
    SetVencord {
        enabled: bool,
    },
    /// Opens the Allcords Discord invite in the member's browser.
    JoinDiscord,
    ChooseBackground,
    ClearBackground,
    InspectAudio,
    Rename {
        id: String,
        name: String,
    },
    CloseProfile,
    Remove {
        id: String,
    },
    SetNativeCapture {
        enabled: bool,
    },
    SetSharpCamera {
        enabled: bool,
    },
    StartNativeCapture {
        source: capture::Source,
        quality: capture::Quality,
        audio: bool,
    },
    CancelNativeCapture,
    StopNativeCapture,
    PermissionDecision {
        request: String,
        allow: bool,
        remember: bool,
    },
    Update,
    /// Share a diagnostic with the support team, and stop sharing.
    StartSupport,
    StopSupport,
}

enum Event {
    Shell(Command),
    BrowserLoaded(String, u64, bool),
    BrowserShown(String, u64),
    Title(String, u64, String),
    LegacyStereo(String, u64, bool),
    AudioInput(String, u64, Option<u8>),
    IdleTab(String, u64, Instant, bool),
    BrowserFocused(String, u64),
    Link(String, u64, String),
    /// "Reload Plugins": recreate the account's view so the plugins folder is read again.
    ReloadPlugins(String, u64),
    /// A translation service's answer for an account's mod (translate.rs).
    TranslateReply(String, u64, serde_json::Value),
    Picker,
    AccountRead(String, u64, String),
    AvatarReady(String, Option<native_shell::Picture>),
    Deleted(String, std::result::Result<(), String>),
    CaptureRequested(capture::Key),
    CaptureBypassed(String, u64),
    CaptureAcknowledged(capture::Key),
    CaptureLimit(capture::Key, u32, u32),
    CaptureReady(capture::Key),
    CaptureRetire(capture::Key),
    CaptureStopped(capture::Key),
    CaptureFrame(capture::Key, capture::Frame),
    /// 20 ms of the PC's sound (stereo f32, 48 kHz) for a native capture.
    CaptureAudio(capture::Key, Vec<f32>),
    CaptureEnded(capture::Key, Option<String>),
    CaptureNavigation(String, u64),
    CapturePreview(capture::Key, usize, capture::Frame),
    PermissionRequested(permissions::Key),
    CameraFailed(String, u64, String),
    UpdateAvailable(updater::Release),
    UpdateProgress(String, u8),
    UpdateDownloaded(String, std::result::Result<PathBuf, String>),
    /// A click on the notification-area icon.
    Tray(tray::Action),
    /// The régie answered: repaint so the sponsor panel shows its ad.
    Sponsor,
    /// Allcords was started again while already running: show this window.
    ShowRequested,
    /// The support share got its code, or could not start.
    SupportStarted(std::result::Result<String, String>),
    /// The support share ended on its own (the server closed the session).
    SupportStopped,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Page {
    Home,
    Loading,
    Ready,
    Error,
}

#[derive(Deserialize)]
struct AccountInfo {
    name: Option<String>,
    avatar: Option<String>,
    username: Option<String>,
}

#[derive(Serialize)]
struct ShellState<'a> {
    profiles: &'a [Profile],
    active: Option<&'a str>,
    page: Page,
    detail: &'a str,
    stereo: Option<bool>,
    audio_input: Option<u8>,
    vencord: bool,
    busy: bool,
    native_capture: bool,
    sharp_camera: bool,
    capturing: bool,
    background: bool,
    loaded: Vec<String>,
    /// Unread state per loaded profile: mention count, or 0 for unread messages only.
    unread: Vec<(String, u32)>,
    /// A newer Allcords: its version and where the update stands.
    #[serde(skip)]
    update: Option<(String, updater::Status)>,
}

struct NativeCapture {
    key: capture::Key,
    source: capture::Source,
    worker: capture::Capture,
    quality: capture::Quality,
    ready: bool,
    retiring: bool,
    /// The PC's sound, when the picker's Audio switch is on.
    audio: Option<audio::Loopback>,
}

struct BrowserTab {
    web: WebView,
    generation: u64,
    page: Page,
    detail: String,
    stereo: browser::StereoScripts,
    audio_input: Option<u8>,
    cutout: Cell<Option<Cutout>>,
    hidden_since: Option<Instant>,
    idle_check_pending: bool,
    permissions: permissions::Store,
    capture_preference: Rc<Cell<bool>>,
    zoom: Cell<f64>,
    low_memory: Cell<bool>,
    unread: Option<u32>,
}

impl Drop for BrowserTab {
    fn drop(&mut self) {
        self.permissions.clear();
    }
}

impl BrowserTab {
    fn set_cutout(&self, cutout: Option<Cutout>, resize: bool) {
        let previous = self.cutout.get();
        if (previous != cutout || (resize && cutout.is_some()))
            && overlay::apply(&self.web, cutout).is_ok()
        {
            self.cutout.set(cutout);
        }
    }
}

struct App {
    tabs: HashMap<String, BrowserTab>,
    /// Views leaving Discord, kept alive until their deadline.
    retiring: Vec<(BrowserTab, Instant)>,
    exiting: bool,
    /// Icon next to the clock; closing the window keeps Allcords running there.
    tray: Option<tray::Tray>,
    data_folder: PathBuf,
    resume_pages: HashMap<String, String>,
    shell: native_shell::NativeShell,
    browser_context: WebContext,
    window: Window,
    directory: PathBuf,
    plugins_dir: PathBuf,
    background_dir: PathBuf,
    profiles: Profiles,
    proxy: EventLoopProxy<Event>,
    active: Option<String>,
    overlay: Option<Cutout>,
    generation: u64,
    deleting: Option<String>,
    browser_error: String,
    next_check: Instant,
    next_cleanup: Instant,
    reading: Option<(String, u64)>,
    pending_capture: Option<capture::Key>,
    preview_job: Option<capture::PreviewJob>,
    captures: HashMap<capture::Key, NativeCapture>,
    permission: Option<permissions::Key>,
    permission_queue: VecDeque<permissions::Key>,
    /// Accounts the person allowed the microphone or camera for this session: a later
    /// request from the same account is honored even when its tab is in the background, so
    /// an ongoing call never loses the microphone when the person switches to another account.
    granted: HashSet<(String, permissions::Kind)>,
    update: Option<(updater::Release, updater::Status)>,
    /// The live remote-support share, while the member keeps it open.
    support: Option<support::Session>,
}

impl App {
    fn new(window: Window, directory: &Path, proxy: EventLoopProxy<Event>) -> Result<Self> {
        let profiles = Profiles::open(directory)?;
        let shell =
            native_shell::NativeShell::new(&window, directory.join("Avatars"), proxy.clone())?;

        let plugins_dir = directory.join("plugins");
        crate::vencord::prepare_plugins_dir(&plugins_dir);
        let background_dir = directory.join("background");
        crate::background::prepare_dir(&background_dir);

        let directory = directory.join("WebView2");
        Ok(Self {
            tabs: HashMap::new(),
            retiring: Vec::new(),
            exiting: false,
            tray: None,
            data_folder: directory.parent().map(Path::to_path_buf).unwrap_or_default(),
            resume_pages: HashMap::new(),
            shell,
            browser_context: WebContext::new(Some(directory.clone())),
            window,
            directory,
            plugins_dir,
            background_dir,
            profiles,
            proxy,
            active: None,
            overlay: None,
            generation: 0,
            deleting: None,
            browser_error: String::new(),
            next_check: Instant::now(),
            next_cleanup: Instant::now(),
            reading: None,
            pending_capture: None,
            preview_job: None,
            captures: HashMap::new(),
            permission: None,
            permission_queue: VecDeque::new(),
            granted: HashSet::new(),
            update: None,
            support: None,
        })
    }

    fn handle(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Shell(command) => self.command(command)?,
            Event::Tray(tray::Action::Open) | Event::ShowRequested => self.show_window(),
            Event::Tray(tray::Action::Quit) => {
                if self.deleting.is_none() && !self.exiting {
                    self.begin_exit();
                }
            }
            Event::Sponsor => self.render(),
            Event::SupportStarted(result) => {
                if result.is_err() {
                    self.support = None;
                }
                self.shell.support_result(result);
                self.render();
            }
            Event::SupportStopped => {
                self.support = None;
                self.shell.support_idle();
                self.render();
            }
            Event::UpdateAvailable(release) => {
                let busy = self.update.as_ref().is_some_and(|(_, status)| {
                    matches!(status, updater::Status::Downloading(_) | updater::Status::Ready)
                });
                if !busy {
                    self.update = Some((release, updater::Status::Available));
                    self.render();
                }
            }
            Event::UpdateProgress(version, percent) => {
                if let Some((release, status)) = &mut self.update
                    && release.version == version
                    && matches!(status, updater::Status::Downloading(_))
                {
                    *status = updater::Status::Downloading(percent);
                    self.render();
                }
            }
            Event::UpdateDownloaded(version, result) => {
                let Some((release, status)) = &mut self.update else {
                    return Ok(());
                };
                if release.version != version {
                    return Ok(());
                }
                match result.map_err(anyhow::Error::msg).and_then(|path| updater::install(&path)) {
                    Ok(()) => {
                        *status = updater::Status::Ready;
                        self.render();
                        // Close normally: every account saves its data, then the new
                        // Allcords (already started, waiting for us) opens.
                        self.begin_exit();
                    }
                    Err(error) => {
                        *status = updater::Status::Failed;
                        self.render();
                        return Err(error.context("La mise à jour a échoué. Allcords n’a pas été modifié"));
                    }
                }
            }
            Event::Title(id, generation, title) => {
                let unread = browser::unread_from_title(&title);
                if let Some(tab) = self
                    .tabs
                    .get_mut(&id)
                    .filter(|tab| tab.generation == generation && tab.unread != unread)
                {
                    tab.unread = unread;
                    self.render();
                }
            }
            Event::BrowserShown(id, generation) => {
                if let Some(tab) = self
                    .tabs
                    .get_mut(&id)
                    .filter(|tab| tab.generation == generation && tab.page == Page::Loading)
                {
                    tab.page = Page::Ready;
                    tab.detail.clear();
                    self.render();
                }
            }
            Event::BrowserLoaded(id, generation, success) => {
                if self
                    .captures
                    .keys()
                    .any(|key| key.profile == id && key.generation == generation)
                {
                    self.stop_capture(&id, "La page a été rechargée.");
                }
                if let Some(tab) = self
                    .tabs
                    .get_mut(&id)
                    .filter(|tab| tab.generation == generation)
                {
                    tab.page = if success { Page::Ready } else { Page::Error };
                    tab.audio_input = None;
                    tab.detail = if success {
                        String::new()
                    } else {
                        "Vérifie ta connexion Internet, puis réessaie.".into()
                    };
                    self.render();
                    if success {
                        let tab = &self.tabs[&id];
                        browser::set_capture_preference(
                            &tab.web,
                            self.profiles.get(&id)?.native_capture.unwrap_or(true),
                        )?;
                        if self.active.as_deref() == Some(id.as_str()) {
                            self.next_check = Instant::now();
                        }
                        self.initialize_stereo(&id)?;
                    }
                }
            }
            Event::LegacyStereo(id, generation, enabled) => {
                if self
                    .tabs
                    .get(&id)
                    .is_some_and(|tab| tab.generation == generation)
                    && self
                        .profiles
                        .get(&id)
                        .is_ok_and(|profile| profile.stereo.is_none())
                {
                    self.set_stereo(&id, enabled)?;
                }
            }
            Event::AudioInput(id, generation, channels) => {
                if let Some(tab) = self
                    .tabs
                    .get_mut(&id)
                    .filter(|tab| tab.generation == generation)
                {
                    tab.audio_input = channels;
                    self.render();
                }
            }
            Event::IdleTab(id, generation, hidden_since, idle) => {
                self.release_inactive_tab(id, generation, hidden_since, idle);
            }
            Event::BrowserFocused(id, generation) => {
                if self.overlay.is_some()
                    && self.active.as_deref() == Some(id.as_str())
                    && self
                        .tabs
                        .get(&id)
                        .is_some_and(|tab| tab.generation == generation)
                {
                    self.overlay = None;
                    self.render_visibility();
                    self.shell.close_overlays();
                }
            }
            Event::ReloadPlugins(id, generation) => {
                if self.tabs.get(&id).is_some_and(|tab| tab.generation == generation) {
                    self.retire(&id);
                    self.open(id)?;
                }
            }
            Event::Link(id, generation, value) => {
                if let Some(tab) = self
                    .tabs
                    .get(&id)
                    .filter(|tab| tab.generation == generation)
                {
                    if let Some(url) = browser::discord_url(&value) {
                        tab.web.load_url(url.as_str())?;
                    } else if let Some(url) = browser::https_link(&value) {
                        unsafe {
                            ShellExecuteW(
                                None,
                                w!("open"),
                                &HSTRING::from(url.as_str()),
                                PCWSTR::null(),
                                PCWSTR::null(),
                                SW_SHOWNORMAL,
                            );
                        }
                    }
                }
            }
            Event::Picker => {
                if self.deleting.is_none() {
                    self.shell.picker();
                }
            }
            Event::AvatarReady(url, picture) => self.shell.avatar_ready(url, picture),
            Event::CaptureBypassed(id, generation) => {
                if self.active.as_deref() == Some(&id)
                    && self
                        .tabs
                        .get(&id)
                        .is_some_and(|tab| tab.generation == generation)
                    && self.pending_capture.is_none()
                    && self.permission.is_none()
                {
                    self.shell.notice("Discord a demandé le sélecteur standard. Actualise le profil et réessaie le partage natif.".into());
                }
            }
            Event::CaptureRequested(key) => {
                let valid = self.deleting.is_none()
                    && self.active.as_deref() == Some(&key.profile)
                    && self.capture_tab(&key).is_some()
                    && self
                        .profiles
                        .get(&key.profile)
                        .is_ok_and(|p| p.native_capture.unwrap_or(true))
                    && !self.captures.contains_key(&key)
                    && !self
                        .captures
                        .values()
                        .any(|capture| capture.key.profile == key.profile && !capture.ready)
                    && self.pending_capture.is_none()
                    && self.permission.is_none();
                if valid {
                    let current = self
                        .captures
                        .values()
                        .find(|capture| capture.key.profile == key.profile && !capture.retiring);
                    let replacing = current.is_some();
                    let quality = current.map(|capture| capture.quality);
                    let sources = capture::sources();
                    self.preview_job = Some(capture::previews(
                        sources.clone(),
                        key.clone(),
                        self.proxy.clone(),
                    ));
                    self.pending_capture = Some(key);
                    self.shell.share_picker(sources, replacing, quality);
                } else {
                    self.reject_capture(
                        &key,
                        "Un partage natif est déjà en cours ou indisponible.",
                    );
                }
            }
            Event::CaptureNavigation(id, generation) => {
                if self
                    .tabs
                    .get(&id)
                    .is_some_and(|tab| tab.generation == generation)
                {
                    self.cancel_profile_permissions(&id);
                }
                if self
                    .pending_capture
                    .as_ref()
                    .is_some_and(|key| key.profile == id && key.generation == generation)
                {
                    self.cancel_capture();
                    self.shell.close_overlays();
                }
                if self
                    .captures
                    .keys()
                    .any(|key| key.profile == id && key.generation == generation)
                {
                    self.stop_capture(&id, "La page a changé.");
                }
            }
            Event::CaptureAcknowledged(key) => {
                if let Some(active) = self.captures.get(&key) {
                    active.worker.acknowledge();
                }
            }
            Event::CaptureLimit(key, height, fps) => {
                if let Some(active) = self.captures.get(&key) {
                    active.worker.limit(height, fps);
                }
            }
            Event::CaptureReady(key) => {
                if let Some(active) = self.captures.get_mut(&key) {
                    if !active.ready {
                        active.ready = true;
                        // The old track stays available until Discord replaces it. Bound overlap
                        // so an abandoned old stream cannot keep capturing indefinitely.
                        for (old_key, old) in &mut self.captures {
                            if old_key != &key && old_key.profile == key.profile && !old.retiring {
                                old.retiring = true;
                                let proxy = self.proxy.clone();
                                let old_key = old_key.clone();
                                std::thread::spawn(move || {
                                    std::thread::sleep(Duration::from_secs(5));
                                    let _ = proxy.send_event(Event::CaptureRetire(old_key));
                                });
                            }
                        }
                    }
                }
            }
            Event::CaptureRetire(key) => {
                if self
                    .captures
                    .get(&key)
                    .is_some_and(|capture| capture.retiring)
                {
                    self.stop_capture_key(&key, "Source remplacée.");
                }
            }
            Event::TranslateReply(id, generation, reply) => {
                if let Some(tab) = self.tabs.get(&id).filter(|tab| tab.generation == generation) {
                    browser::post_message(&tab.web, &reply);
                }
            }
            Event::CameraFailed(id, generation, message) => {
                if self.active.as_deref() == Some(&id)
                    && self.tabs.get(&id).is_some_and(|tab| tab.generation == generation)
                {
                    self.shell.notice(message);
                }
            }
            Event::PermissionRequested(key) => {
                if self.active.as_deref() == Some(&key.profile)
                    && self
                        .tabs
                        .get(&key.profile)
                        .is_some_and(|tab| tab.generation == key.generation)
                {
                    self.permission_queue.push_back(key);
                } else if self.granted.contains(&(key.profile.clone(), key.kind)) {
                    // Already allowed for this account earlier in the session: honor it even
                    // now that its tab is in the background (a call renegotiating its
                    // microphone), instead of denying in silence and leaving the member
                    // unable to unmute. Only this exact account and kind is auto-allowed.
                    self.resolve_permission(&key, true, false);
                } else {
                    self.resolve_permission(&key, false, false);
                }
            }
            Event::CaptureStopped(key) => {
                if self.pending_capture.as_ref() == Some(&key) {
                    self.pending_capture = None;
                    self.preview_job = None;
                    self.shell.close_overlays();
                }
                if self.captures.remove(&key).is_some() {
                    self.render();
                }
            }
            Event::CaptureAudio(key, samples) => {
                // A lost sound chunk is only a short gap: the picture keeps going.
                if self.captures.get(&key).is_some_and(|active| active.audio.is_some()) {
                    if let Some(tab) = self.capture_tab(&key) {
                        let _ = browser::post_capture_audio(&tab.web, &key, &samples);
                    }
                }
            }
            Event::CapturePreview(key, index, frame) => {
                if self.pending_capture.as_ref() == Some(&key) {
                    self.shell.share_preview(index, frame);
                }
            }
            Event::CaptureFrame(key, frame) => {
                if let Some(active) = self.captures.get(&key) {
                    let result = self
                        .capture_tab(&key)
                        .context("Le profil de capture est fermé.")
                        .and_then(|tab| {
                            browser::post_capture_frame(
                                &tab.web,
                                &key,
                                &frame,
                                active.source.surface(),
                                active.quality.fps,
                                active.audio.is_some(),
                            )
                        });
                    if let Err(error) = result {
                        self.stop_capture_key(&key, &error.to_string());
                    }
                }
            }
            Event::CaptureEnded(key, error) => {
                if self.captures.contains_key(&key) {
                    self.stop_capture_key(&key, error.as_deref().unwrap_or("Partage arrêté."));
                }
            }
            Event::AccountRead(id, generation, value) => {
                if self.reading.as_ref() != Some(&(id.clone(), generation)) {
                    return Ok(());
                }
                self.reading = None;
                let current =
                    self.active.as_deref() == Some(id.as_str()) && self.deleting.is_none();
                if current
                    && let Ok(Some(account)) = serde_json::from_str::<Option<AccountInfo>>(&value)
                    && self.tabs.get(&id).is_some_and(|tab| {
                        tab.generation == generation
                            && tab.web.url().is_ok_and(|url| browser::account_page(&url))
                    })
                    && self.profiles.update_account(
                        &id,
                        account.name.as_deref(),
                        account.avatar.as_deref(),
                        account.username.as_deref(),
                    )?
                {
                    self.render();
                }
            }
            Event::Deleted(id, result) => {
                if self.deleting.as_deref() != Some(id.as_str()) {
                    return Ok(());
                }
                self.deleting = None;
                if let Err(error) = result {
                    self.render();
                    bail!("Impossible de supprimer le profil. {error}");
                }
                self.tabs.remove(&id);
                self.resume_pages.remove(&id);
                self.home();
                self.profiles.remove(&id)?;
                self.render();
            }
        }
        self.show_next_permission();
        Ok(())
    }

    fn command(&mut self, command: Command) -> Result<()> {
        if self.deleting.is_some() {
            return Ok(());
        }
        match command {
            Command::Home => self.home(),
            Command::Open { id } => self.open(id)?,
            Command::OpenSponsor => {
                // The régie's own click address, checked as an https link before
                // it is handed to Windows: an ad can never open anything else.
                if let Some(ad) = ads::current()
                    && let Some(url) = browser::https_link(&ad.link)
                {
                    unsafe {
                        ShellExecuteW(
                            None,
                            w!("open"),
                            &HSTRING::from(url.as_str()),
                            PCWSTR::null(),
                            PCWSTR::null(),
                            SW_SHOWNORMAL,
                        );
                    }
                    // Counted after the page is opened: the click never waits.
                    ads::count_ours(&ad.id, "click");
                }
            }
            Command::OpenCredit { index } => {
                if let Some((_, url)) = CREDITS.get(usize::from(index)) {
                    unsafe {
                        ShellExecuteW(
                            None,
                            w!("open"),
                            &HSTRING::from(*url),
                            PCWSTR::null(),
                            PCWSTR::null(),
                            SW_SHOWNORMAL,
                        );
                    }
                }
            }
            Command::Add => {
                let id = self.profiles.add()?;
                self.open(id)?;
            }
            Command::Overlay { cutout } => {
                self.overlay = cutout;
                self.render_visibility();
            }
            Command::Update => {
                if let Some((release, status)) = &mut self.update
                    && matches!(status, updater::Status::Available | updater::Status::Failed)
                {
                    *status = updater::Status::Downloading(0);
                    updater::spawn_download(
                        release.clone(),
                        self.directory.with_file_name("updates"),
                        self.proxy.clone(),
                    );
                    self.render();
                }
            }
            Command::Reload => {
                if let Some(id) = self.active.clone() {
                    match self.tabs.get_mut(&id) {
                        Some(tab) if tab.page == Page::Ready => unsafe {
                            tab.web.webview().Reload()?;
                        },
                        _ => {
                            self.retire(&id);
                            self.open(id)?;
                        }
                    }
                }
            }
            Command::SetStereo { enabled } => {
                if let Some(id) = self.active.clone() {
                    self.set_stereo(&id, enabled)?;
                }
            }
            Command::SetVencord { enabled } => {
                if let Some(id) = self.active.clone() {
                    self.set_vencord(&id, enabled)?;
                }
            }
            Command::ChooseBackground => self.choose_background()?,
            Command::ClearBackground => self.clear_background()?,
            Command::InspectAudio => self.inspect_audio()?,
            Command::Rename { id, name } => {
                ensure!(
                    self.active.as_deref() == Some(&id),
                    "Ce profil n’est plus ouvert."
                );
                self.profiles.rename(&id, &name)?;
                self.render();
            }
            Command::CloseProfile => {
                if let Some(id) = self.active.clone() {
                    self.stop_capture(&id, "Profil fermé.");
                    self.retire(&id);
                }
                self.home();
            }
            Command::Remove { id } => self.remove(id)?,
            Command::SetNativeCapture { enabled } => {
                if let Some(id) = self.active.clone() {
                    self.set_native_capture(&id, enabled)?;
                }
            }
            Command::SetSharpCamera { enabled } => {
                if let Some(id) = self.active.clone() {
                    self.profiles.set_sharp_camera(&id, enabled)?;
                    if let Some(tab) = self.tabs.get(&id) {
                        browser::set_sharp_camera(&tab.web, enabled)?;
                    }
                    self.render();
                }
            }
            Command::CancelNativeCapture => self.cancel_capture(),
            Command::StartNativeCapture {
                source,
                quality,
                audio,
            } => {
                if let Some(key) = self.pending_capture.take() {
                    self.preview_job = None;
                    if self.active.as_deref() == Some(&key.profile)
                        && self.capture_tab(&key).is_some()
                        && quality.valid()
                    {
                        let retiring: Vec<_> = self
                            .captures
                            .iter()
                            .filter(|(old_key, capture)| {
                                old_key.profile == key.profile && capture.retiring
                            })
                            .map(|(old_key, _)| old_key.clone())
                            .collect();
                        for old_key in retiring {
                            self.stop_capture_key(&old_key, "Source remplacée.");
                        }
                        let worker = capture::Capture::start(
                            source.clone(),
                            key.clone(),
                            quality,
                            self.proxy.clone(),
                        );
                        let audio = audio.then(|| {
                            let proxy = self.proxy.clone();
                            let key = key.clone();
                            audio::Loopback::start(move |samples| {
                                let _ = proxy.send_event(Event::CaptureAudio(key.clone(), samples));
                            })
                        });
                        self.captures.insert(
                            key.clone(),
                            NativeCapture {
                                key,
                                source,
                                worker,
                                quality,
                                ready: false,
                                retiring: false,
                                audio,
                            },
                        );
                        self.render();
                    } else {
                        self.reject_capture(&key, "Le compte a changé.");
                    }
                }
            }
            Command::StopNativeCapture => {
                if let Some(id) = self.active.clone() {
                    self.stop_capture(&id, "Partage arrêté.");
                }
            }
            Command::PermissionDecision {
                request,
                allow,
                remember,
            } => {
                if self
                    .permission
                    .as_ref()
                    .is_some_and(|key| key.request == request)
                    && let Some(key) = self.permission.take()
                {
                    if allow {
                        self.granted.insert((key.profile.clone(), key.kind));
                    }
                    self.resolve_permission(&key, allow, remember);
                }
            }
            Command::JoinDiscord => {
                unsafe {
                    ShellExecuteW(
                        None,
                        w!("open"),
                        w!("https://discord.gg/alcds"),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
            Command::StartSupport => self.start_support(),
            Command::StopSupport => {
                if let Some(session) = self.support.take() {
                    session.stop();
                }
            }
        }
        Ok(())
    }

    /// Gathers the diagnostic the member agreed to share and starts the live session. The
    /// settings are counts over the accounts, never a name, a token or a message.
    fn start_support(&mut self) {
        if self.support.is_some() {
            return;
        }
        let on = |pick: fn(&profiles::Profile) -> Option<bool>| {
            self.profiles.entries.iter().filter(|p| pick(p) == Some(true)).count()
        };
        let settings = serde_json::json!({
            "proxy": !network::address().is_empty(),
            "language": if lang::english() { "en" } else { "fr" },
            "extensions_on": on(|p| p.vencord),
            "native_share_on": on(|p| p.native_capture),
            "sharp_camera_on": on(|p| p.sharp_camera),
            "stereo_on": on(|p| p.stereo),
        });
        let screen = self
            .window
            .current_monitor()
            .map(|m| {
                let size = m.size();
                format!("{} x {} à {:.0} %", size.width, size.height, m.scale_factor() * 100.0)
            })
            .unwrap_or_default();
        let context = support::Context {
            accounts: self.profiles.entries.len(),
            screen,
            settings,
        };
        self.support = Some(support::start(context, self.proxy.clone()));
    }

    fn resolve_permission(&self, key: &permissions::Key, allow: bool, remember: bool) {
        if let Some(tab) = self
            .tabs
            .get(&key.profile)
            .filter(|tab| tab.generation == key.generation)
        {
            tab.permissions.resolve(key, allow, remember);
        }
    }
    fn show_next_permission(&mut self) {
        if self.permission.is_some() || self.pending_capture.is_some() || self.deleting.is_some() {
            return;
        }
        while let Some(key) = self.permission_queue.pop_front() {
            if self.active.as_deref() == Some(&key.profile)
                && self
                    .tabs
                    .get(&key.profile)
                    .is_some_and(|tab| tab.generation == key.generation)
            {
                let profile = self
                    .profiles
                    .get(&key.profile)
                    .ok()
                    .map(|p| {
                        p.username
                            .as_ref()
                            .map(|u| format!("@{u}"))
                            .unwrap_or_else(|| p.name.clone())
                    })
                    .unwrap_or_default();
                self.shell
                    .permission_dialog(key.kind, profile, key.request.clone());
                self.permission = Some(key);
                break;
            }
            self.resolve_permission(&key, false, false);
        }
    }
    fn cancel_profile_permissions(&mut self, id: &str) {
        if self
            .permission
            .as_ref()
            .is_some_and(|key| key.profile == id)
        {
            if let Some(key) = self.permission.take() {
                self.resolve_permission(&key, false, false);
            }
            self.shell.close_overlays();
        }
        let keys: Vec<_> = self.permission_queue.drain(..).collect();
        for key in keys {
            if key.profile == id {
                self.resolve_permission(&key, false, false);
            } else {
                self.permission_queue.push_back(key);
            }
        }
    }

    fn capture_tab(&self, key: &capture::Key) -> Option<&BrowserTab> {
        self.tabs.get(&key.profile).filter(|tab| {
            tab.generation == key.generation
                && tab.page == Page::Ready
                && tab.web.url().is_ok_and(|url| browser::account_page(&url))
        })
    }
    fn reject_capture(&self, key: &capture::Key, message: &str) {
        if let Some(tab) = self.capture_tab(key) {
            browser::end_capture(&tab.web, key, message);
        }
    }
    fn cancel_capture(&mut self) {
        self.preview_job = None;
        if let Some(key) = self.pending_capture.take() {
            self.reject_capture(&key, "Partage annulé.");
        }
    }
    fn stop_capture_key(&mut self, key: &capture::Key, message: &str) {
        if let Some(active) = self.captures.remove(key) {
            self.reject_capture(&active.key, message);
            self.render();
        }
    }
    fn stop_capture(&mut self, id: &str, message: &str) {
        if self
            .pending_capture
            .as_ref()
            .is_some_and(|key| key.profile == id)
        {
            self.cancel_capture();
            self.shell.close_overlays();
        }
        let keys: Vec<_> = self
            .captures
            .keys()
            .filter(|key| key.profile == id)
            .cloned()
            .collect();
        for key in keys {
            self.stop_capture_key(&key, message);
        }
    }
    fn set_native_capture(&mut self, id: &str, enabled: bool) -> Result<()> {
        self.profiles.set_native_capture(id, enabled)?;
        if let Some(tab) = self.tabs.get(id) {
            tab.capture_preference.set(enabled);
            browser::set_capture_preference(&tab.web, enabled)?;
        }
        self.render();
        Ok(())
    }

    fn home(&mut self) {
        self.cancel_capture();
        self.set_active(None);
        self.overlay = None;
        self.browser_error.clear();
        self.reading = None;
        self.render();
    }

    fn open(&mut self, id: String) -> Result<()> {
        self.cancel_capture();
        self.profiles.get(&id)?;
        self.set_active(Some(id.clone()));
        self.overlay = None;
        self.browser_error.clear();
        if !self.tabs.contains_key(&id) {
            let profile = self.profiles.get(&id)?;
            self.generation += 1;
            let permissions = permissions::Store::default();
            let capture_preference = Rc::new(Cell::new(profile.native_capture.unwrap_or(true)));
            match browser::build(
                &self.window,
                &mut self.browser_context,
                &self.directory,
                &self.plugins_dir,
                &self.background_dir,
                profile,
                browser_bounds(&self.window),
                self.generation,
                &self.proxy,
                self.resume_pages.get(&id).map(String::as_str),
                &permissions,
                capture_preference.clone(),
            ) {
                Ok(web) => {
                    let zoom = discord_zoom(
                        self.window
                            .inner_size()
                            .to_logical::<f64>(self.window.scale_factor())
                            .width,
                    );
                    let _ = web.zoom(zoom);
                    self.tabs.insert(
                        id,
                        BrowserTab {
                            web,
                            generation: self.generation,
                            page: Page::Loading,
                            detail: String::new(),
                            stereo: browser::StereoScripts::default(),
                            audio_input: None,
                            cutout: Cell::new(None),
                            hidden_since: None,
                            idle_check_pending: false,
                            permissions,
                            capture_preference,
                            zoom: Cell::new(zoom),
                            low_memory: Cell::new(false),
                            unread: None,
                        },
                    );
                }
                Err(error) => self.browser_error = format!("{error:#}"),
            }
        }
        self.render();
        Ok(())
    }

    fn set_active(&mut self, active: Option<String>) {
        if self.active == active {
            return;
        }
        if let Some(previous) = self.active.clone() {
            self.cancel_profile_permissions(&previous);
        }
        if let Some(tab) = self.active.as_ref().and_then(|id| self.tabs.get_mut(id)) {
            tab.hidden_since = Some(Instant::now());
        }
        if let Some(tab) = active.as_ref().and_then(|id| self.tabs.get_mut(id)) {
            tab.hidden_since = None;
            tab.idle_check_pending = false;
        }
        self.active = active;
        self.reading = None;
        self.next_check = Instant::now();
    }

    fn check_inactive_tabs(&mut self) {
        let now = Instant::now();
        if self.deleting.is_some() || now < self.next_cleanup {
            return;
        }
        self.next_cleanup = now + CLEANUP_INTERVAL;
        let hidden: Vec<Instant> = self.tabs.values().filter_map(|tab| tab.hidden_since).collect();
        for (id, tab) in &mut self.tabs {
            let Some(hidden_since) = tab.hidden_since else {
                continue;
            };
            if !tab.low_memory.get() && now.duration_since(hidden_since) >= LOW_MEMORY_DELAY {
                browser::set_low_memory(&tab.web, true);
                tab.low_memory.set(true);
            }
            if self.captures.keys().any(|key| &key.profile == id) {
                continue;
            }
            let grace = unload_grace(hidden_since, &hidden);
            if now.duration_since(hidden_since) < grace
                || tab.idle_check_pending
                || tab.page != Page::Ready
                || !tab.web.url().is_ok_and(|url| browser::account_page(&url))
                || !browser::silent(&tab.web)
            {
                continue;
            }
            let proxy = self.proxy.clone();
            let id = id.clone();
            let generation = tab.generation;
            tab.idle_check_pending = tab
                .web
                .evaluate_script_with_callback(
                    "globalThis.__allcordsCanUnload?.() === true",
                    move |result| {
                        let _ = proxy.send_event(Event::IdleTab(
                            id.clone(),
                            generation,
                            hidden_since,
                            result == "true",
                        ));
                    },
                )
                .is_ok();
        }
    }

    fn release_inactive_tab(
        &mut self,
        id: String,
        generation: u64,
        hidden_since: Instant,
        idle: bool,
    ) {
        let Some(tab) = self
            .tabs
            .get_mut(&id)
            .filter(|tab| tab.generation == generation && tab.hidden_since == Some(hidden_since))
        else {
            return;
        };
        tab.idle_check_pending = false;
        if self.captures.keys().any(|key| key.profile == id) {
            return;
        }
        if !idle || self.deleting.is_some() || tab.page != Page::Ready || !browser::silent(&tab.web)
        {
            return;
        }
        let Ok(url) = tab.web.url() else {
            return;
        };
        if !browser::account_page(&url) {
            return;
        }
        if let Some(channel) = browser::channel_url(&url) {
            self.resume_pages.insert(id.clone(), channel);
        } else {
            self.resume_pages.remove(&id);
        }
        // Profile storage is retained by WebView2; the view unloads Discord before closing.
        self.retire(&id);
        self.render();
    }

    /// Closes a view gently: a normal navigation lets Discord run its unload handlers
    /// and finish writing local storage, which dropping the view directly would skip.
    fn retire(&mut self, id: &str) {
        let Some(tab) = self.tabs.remove(id) else {
            return;
        };
        let _ = tab.web.set_visible(false);
        let on_discord = tab
            .web
            .url()
            .is_ok_and(|url| browser::discord_url(&url).is_some());
        if on_discord && tab.web.load_url("about:blank").is_ok() {
            self.retiring.push((tab, Instant::now() + RETIRE_DELAY));
        }
    }

    fn drop_retired(&mut self) {
        let now = Instant::now();
        self.retiring.retain(|(_, deadline)| *deadline > now);
    }

    /// The window's close button: Allcords keeps running next to the clock, like Discord.
    fn hide_to_tray(&mut self) {
        if self.tray.is_none() {
            self.begin_exit();
            return;
        }
        self.window.set_visible(false);
        let hint = self.data_folder.join("background-hint");
        if !hint.exists() {
            let _ = std::fs::write(&hint, b"1");
            if let Some(tray) = &self.tray {
                tray.balloon(
                    lang::tr("Allcords tourne en arrière-plan"),
                    lang::tr("Clique sur l'icône pour le rouvrir. Clic droit › Quitter pour le fermer."),
                );
            }
        }
    }

    fn show_window(&mut self) {
        if self.exiting {
            return;
        }
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
        self.resize();
    }

    fn begin_exit(&mut self) {
        self.exiting = true;
        self.tray = None;
        self.window.set_visible(false);
        self.cancel_capture();
        let ids: Vec<_> = self.tabs.keys().cloned().collect();
        for id in ids {
            self.stop_capture(&id, "Allcords se ferme.");
            self.retire(&id);
        }
    }

    fn ready_to_exit(&self) -> bool {
        self.exiting && self.retiring.is_empty()
    }

    fn next_tick(&self) -> Option<Instant> {
        let account_check = self.can_check_account().then_some(self.next_check);
        let cleanup = (self.deleting.is_none()
            && self.tabs.values().any(|tab| tab.hidden_since.is_some()))
        .then_some(self.next_cleanup);
        let retire = self.retiring.iter().map(|(_, deadline)| *deadline).min();
        account_check.into_iter().chain(cleanup).chain(retire).min()
    }

    fn remove(&mut self, id: String) -> Result<()> {
        ensure!(
            self.active.as_deref() == Some(&id),
            "Ce profil n’est plus ouvert."
        );
        self.stop_capture(&id, "Profil supprimé.");
        self.granted.retain(|(profile, _)| profile != &id);
        let tab = self
            .tabs
            .get(&id)
            .context("Ouvre le profil avant de le supprimer.")?;
        browser::delete(&tab.web, id.clone(), self.proxy.clone())?;
        self.deleting = Some(id);
        self.render();
        Ok(())
    }

    fn render(&self) {
        self.render_visibility();
        let state = match self.active.as_ref() {
            Some(id) => match self.tabs.get(id) {
                Some(tab) => (tab.page, tab.detail.as_str()),
                None => (Page::Error, self.browser_error.as_str()),
            },
            None => (Page::Home, ""),
        };
        let (page, detail) = if self.deleting.is_some() {
            (
                Page::Loading,
                "Effacement des données locales de ce profil…",
            )
        } else {
            state
        };
        self.shell.update(ShellState {
            profiles: &self.profiles.entries,
            active: self.active.as_deref(),
            page,
            detail,
            stereo: self
                .active
                .as_deref()
                .and_then(|id| self.profiles.get(id).ok())
                .map(|profile| profile.stereo.unwrap_or(false)),
            audio_input: self
                .active
                .as_ref()
                .and_then(|id| self.tabs.get(id))
                .and_then(|tab| tab.audio_input),
            busy: self.deleting.is_some(),
            native_capture: self
                .active
                .as_deref()
                .and_then(|id| self.profiles.get(id).ok())
                .is_some_and(|p| p.native_capture.unwrap_or(true)),
            sharp_camera: self
                .active
                .as_deref()
                .and_then(|id| self.profiles.get(id).ok())
                .is_some_and(|p| p.sharp_camera.unwrap_or(false)),
            vencord: self
                .active
                .as_deref()
                .and_then(|id| self.profiles.get(id).ok())
                .is_some_and(|p| p.vencord.unwrap_or(false)),
            capturing: self
                .active
                .as_ref()
                .is_some_and(|id| self.captures.keys().any(|key| &key.profile == id)),
            background: crate::background::has_image(&self.background_dir),
            loaded: self.tabs.keys().cloned().collect(),
            unread: self
                .tabs
                .iter()
                .filter_map(|(id, tab)| tab.unread.map(|count| (id.clone(), count)))
                .collect(),
            update: self
                .update
                .as_ref()
                .map(|(release, status)| (release.version.clone(), status.clone())),
        });
    }

    fn set_stereo(&mut self, id: &str, enabled: bool) -> Result<()> {
        self.profiles.set_stereo(id, enabled)?;
        self.render();
        if let Some(tab) = self.tabs.get(id) {
            tab.stereo
                .set(&tab.web, enabled)
                .context("Le réglage est enregistré. Réouvre le profil pour l’appliquer.")?;
        }
        Ok(())
    }

    /// Vencord is injected only when a view is created, so applying a change means
    /// recreating the active view (the account reloads once).
    fn set_vencord(&mut self, id: &str, enabled: bool) -> Result<()> {
        self.profiles.set_vencord(id, enabled)?;
        if enabled {
            // The very first time anyone turns extensions on, invite them to the
            // Allcords Discord. A hint file keeps it to once, never on every toggle.
            let hint = self.data_folder.join("discord-invite");
            if !hint.exists() {
                let _ = std::fs::write(&hint, b"1");
                self.shell.invite_notice(
                    crate::lang::pick(
                        "Les extensions sont activées. Rejoins le serveur Discord d’Allcords : \
                         entraide, nouveautés et idées de plugins.",
                        "Extensions are on. Join the Allcords Discord server: help, news and \
                         plugin ideas.",
                    )
                    .to_owned(),
                );
            }
        }
        if self.tabs.contains_key(id) {
            self.retire(id);
            self.open(id.to_owned())?;
        } else {
            self.render();
        }
        Ok(())
    }

    fn choose_background(&mut self) -> Result<()> {
        let Some(source) = crate::background::pick_image_file() else {
            return Ok(());
        };
        crate::background::set_image(&self.background_dir, &source)
            .context("Impossible d’appliquer l’image de fond")?;
        self.reapply_background()?;
        self.shell
            .notice("Fond d’écran appliqué. Rouvre les autres comptes pour l’y voir.".into());
        Ok(())
    }

    fn clear_background(&mut self) -> Result<()> {
        crate::background::clear(&self.background_dir)
            .context("Impossible de retirer le fond d’écran")?;
        self.reapply_background()?;
        self.shell.notice("Fond d’écran retiré.".into());
        Ok(())
    }

    /// Reloads the active profile so the new background takes effect at once.
    fn reapply_background(&mut self) -> Result<()> {
        if let Some(id) = self.active.clone() {
            if self.tabs.contains_key(&id) {
                self.retire(&id);
                self.open(id)?;
                return Ok(());
            }
        }
        self.render();
        Ok(())
    }

    fn initialize_stereo(&self, id: &str) -> Result<()> {
        let Some(tab) = self.tabs.get(id) else {
            return Ok(());
        };
        if let Some(enabled) = self.profiles.get(id)?.stereo {
            tab.stereo.sync(&tab.web, enabled)?;
            return Ok(());
        }
        let proxy = self.proxy.clone();
        let id = id.to_owned();
        let generation = tab.generation;
        tab.web.evaluate_script_with_callback(
            "globalThis.__allcordsStereo?.enabled ?? null",
            move |result| {
                if let Ok(enabled) = serde_json::from_str::<bool>(&result) {
                    let _ = proxy.send_event(Event::LegacyStereo(id.clone(), generation, enabled));
                }
            },
        )?;
        Ok(())
    }

    fn inspect_audio(&self) -> Result<()> {
        let Some(id) = self.active.as_ref() else {
            return Ok(());
        };
        let Some(tab) = self.tabs.get(id).filter(|tab| tab.page == Page::Ready) else {
            return Ok(());
        };
        let proxy = self.proxy.clone();
        let id = id.clone();
        let generation = tab.generation;
        tab.web.evaluate_script_with_callback(
            "globalThis.__allcordsStereo?.inputChannels() ?? null",
            move |result| {
                let channels = serde_json::from_str::<u8>(&result)
                    .ok()
                    .filter(|count| *count > 0);
                let _ = proxy.send_event(Event::AudioInput(id.clone(), generation, channels));
            },
        )?;
        Ok(())
    }

    fn render_visibility(&self) {
        let cutout = self.browser_cutout();
        for (id, tab) in &self.tabs {
            let visible = self.deleting.is_none()
                && self.active.as_ref() == Some(id)
                && tab.page == Page::Ready;
            tab.set_cutout(if visible { cutout } else { None }, false);
            let _ = tab.web.set_visible(visible);
            // Full memory as soon as a view is shown; trimming waits (check_inactive_tabs).
            if visible && tab.low_memory.get() {
                browser::set_low_memory(&tab.web, false);
                tab.low_memory.set(false);
            }
        }
    }

    fn browser_cutout(&self) -> Option<Cutout> {
        self.overlay.map(|cutout| {
            let origin = browser_origin(&self.window);
            cutout.relative_to(origin.x, origin.y)
        })
    }

    fn resize(&self) {
        self.shell.resize(&self.window);
        let bounds = browser_bounds(&self.window);
        let cutout = self.browser_cutout();
        let zoom = discord_zoom(
            self.window
                .inner_size()
                .to_logical::<f64>(self.window.scale_factor())
                .width,
        );
        for (id, tab) in &self.tabs {
            let _ = tab.web.set_bounds(bounds);
            if tab.zoom.get() != zoom && tab.web.zoom(zoom).is_ok() {
                tab.zoom.set(zoom);
            }
            if self.active.as_ref() == Some(id) && tab.page == Page::Ready {
                tab.set_cutout(cutout, true);
            }
        }
    }

    fn can_check_account(&self) -> bool {
        self.deleting.is_none()
            && self.overlay.is_none()
            && self
                .active
                .as_ref()
                .and_then(|id| self.tabs.get(id))
                .is_some_and(|tab| tab.page == Page::Ready)
    }

    fn poll_account(&mut self) -> Result<()> {
        let now = Instant::now();
        if !self.can_check_account() || now < self.next_check {
            return Ok(());
        }
        self.next_check = now + AVATAR_RETRY_INTERVAL;
        if self.reading.is_some() {
            return Ok(());
        }
        let id = self.active.as_ref().expect("active profile").clone();
        let profile = self.profiles.get(&id)?;
        self.next_check = now
            + if profile.needs_account_name {
                POLL_INTERVAL
            } else if profile.avatar.is_some() && profile.username.is_some() {
                AVATAR_REFRESH_INTERVAL
            } else {
                AVATAR_RETRY_INTERVAL
            };
        let tab = &self.tabs[&id];
        if !browser::account_page(&tab.web.url()?) {
            self.next_check = now + POLL_INTERVAL;
            return Ok(());
        }
        let generation = tab.generation;
        let proxy = self.proxy.clone();
        let reply_id = id.clone();
        tab.web
            .evaluate_script_with_callback(browser::READ_ACCOUNT, move |value| {
                let _ = proxy.send_event(Event::AccountRead(reply_id.clone(), generation, value));
            })?;
        self.reading = Some((id, generation));
        Ok(())
    }

    fn notice(&self, error: anyhow::Error) {
        self.shell.notice(format!("{error:#}"));
    }
}

fn browser_bounds(window: &Window) -> Rect {
    let origin = browser_origin(window);
    let size = window.inner_size();
    Rect {
        position: origin.into(),
        size: PhysicalSize::new(
            size.width.saturating_sub(origin.x as u32),
            size.height.saturating_sub(origin.y as u32),
        )
        .into(),
    }
}

fn browser_origin(window: &Window) -> PhysicalPosition<i32> {
    let dpi = window.scale_factor();
    let width = window.inner_size().to_logical::<f64>(dpi).width;
    PhysicalPosition::new(
        (f64::from(rail_width(width)) * dpi).round() as i32,
        (f64::from(HEADER_HEIGHT) * dpi).round() as i32,
    )
}

fn rail_width(logical_width: f64) -> i32 {
    match logical_width.round() as u32 {
        0..=560 => 50,
        561..=900 => 56,
        _ => 60,
    }
}

/// How long a hidden view stays loaded: long for the few accounts left most recently.
fn unload_grace(hidden_since: Instant, all_hidden: &[Instant]) -> Duration {
    let newer = all_hidden.iter().filter(|other| **other > hidden_since).count();
    if newer < WARM_TABS {
        WARM_TAB_GRACE
    } else {
        COLD_TAB_GRACE
    }
}

fn discord_zoom(logical_width: f64) -> f64 {
    // Discord's own scale; only very narrow windows shrink it slightly.
    if logical_width <= 640.0 { 0.9 } else { 1.0 }
}

fn initial_window_size(monitor: LogicalSize<f64>) -> LogicalSize<f64> {
    let portrait = monitor.height > monitor.width;
    let ideal: LogicalSize<f64> = if portrait {
        LogicalSize::new(900.0, 1320.0)
    } else {
        LogicalSize::new(1280.0, 820.0)
    };
    LogicalSize::new(
        ideal.width.min((monitor.width * 0.90).max(MIN_WIDTH)),
        ideal.height.min((monitor.height * 0.85).max(MIN_HEIGHT)),
    )
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn recently_left_accounts_stay_loaded_longer() {
        let start = Instant::now();
        let hidden: Vec<_> = (0..5).map(|i| start + Duration::from_secs(i)).collect();
        // The three most recently hidden (4, 3, 2) stay warm; older ones unload sooner.
        for (index, at) in hidden.iter().enumerate() {
            let expected = if index >= 2 { WARM_TAB_GRACE } else { COLD_TAB_GRACE };
            assert_eq!(unload_grace(*at, &hidden), expected);
        }
        assert_eq!(unload_grace(start, &[start]), WARM_TAB_GRACE);
    }

    #[test]
    fn window_and_rail_follow_the_available_logical_space() {
        assert_eq!(rail_width(480.0), 50);
        assert_eq!(rail_width(560.0), 50);
        assert_eq!(rail_width(561.0), 56);
        assert_eq!(rail_width(900.0), 56);
        assert_eq!(rail_width(901.0), 60);
        assert_eq!(discord_zoom(480.0), 0.9);
        assert_eq!(discord_zoom(900.0), 1.0);
        assert_eq!(discord_zoom(1920.0), 1.0);
        assert_eq!(
            initial_window_size(LogicalSize::new(1920.0, 1080.0)),
            LogicalSize::new(1280.0, 820.0)
        );
        assert_eq!(
            initial_window_size(LogicalSize::new(1080.0, 1920.0)),
            LogicalSize::new(900.0, 1320.0)
        );
        let compact = initial_window_size(LogicalSize::new(800.0, 600.0));
        assert_eq!(compact, LogicalSize::new(720.0, 510.0));
    }
}

struct Instance(HANDLE);
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Title bar in the app's own colors, thin border and rounded corners (Windows 11).
pub(crate) fn dark_title_bar(window: &Window) {
    unsafe {
        for (attribute, value) in [
            (DWMWA_CAPTION_COLOR, 0x121212u32),
            (DWMWA_TEXT_COLOR, 0xd6d6d6u32),
            (DWMWA_BORDER_COLOR, 0x262626u32),
            (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32),
        ] {
            let color = value;
            let _ = DwmSetWindowAttribute(
                HWND(window.hwnd() as _),
                attribute,
                (&color as *const u32).cast::<c_void>(),
                size_of::<u32>() as u32,
            );
        }
    }
}

const SHOW_EVENT: PCWSTR = w!(r"Local\Allcords.Show");
const QUIT_EVENT: PCWSTR = w!(r"Local\Allcords.Quit");

/// A second start of Allcords sets the show event (the running one shows its window);
/// `Allcords.exe --quit` sets the quit event (it closes gently, as "Quitter" does).
fn listen_for_show(proxy: tao::event_loop::EventLoopProxy<Event>) {
    for (name, make) in [(SHOW_EVENT, (|| Event::ShowRequested) as fn() -> Event), (QUIT_EVENT, || Event::Tray(tray::Action::Quit))] {
        let event = unsafe { CreateEventW(None, false, false, name) };
        let Ok(event) = event else { continue };
        let raw = event.0 as usize;
        let proxy = proxy.clone();
        std::thread::spawn(move || loop {
            let handle = HANDLE(raw as _);
            if unsafe { WaitForSingleObject(handle, INFINITE) } != WAIT_OBJECT_0 {
                break;
            }
            if proxy.send_event(make()).is_err() {
                break;
            }
        });
    }
}

/// `Allcords.exe --quit`: asks the running Allcords to close. True when the flag was given.
fn quit_running() -> bool {
    if !env::args().skip(1).any(|arg| arg == "--quit") {
        return false;
    }
    unsafe {
        if let Ok(quit) = OpenEventW(EVENT_MODIFY_STATE, false, QUIT_EVENT) {
            let _ = SetEvent(quit);
            let _ = CloseHandle(quit);
        }
    }
    true
}

fn run() -> Result<()> {
    if quit_running() {
        return Ok(());
    }
    // Started by an update: let the previous Allcords finish closing first.
    let updated = updater::after_update();
    let instance = unsafe {
        let mutex = Instance(CreateMutexW(None, false, w!(r"Local\Allcords.Desktop"))?);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Already running (maybe in the background): ask it to show its window.
            if let Ok(show) = OpenEventW(EVENT_MODIFY_STATE, false, SHOW_EVENT) {
                let _ = SetEvent(show);
                let _ = CloseHandle(show);
                return Ok(());
            }
            bail!("Allcords est déjà ouvert.");
        }
        mutex
    };
    let directory = PathBuf::from(
        env::var_os("LOCALAPPDATA").context("Le dossier local de Windows est introuvable.")?,
    )
    .join("Allcords");
    let mut event_loop = EventLoopBuilder::<Event>::with_user_event().build();
    // First launch: the terms of use must be accepted before anything else opens.
    if !terms::ensure(&mut event_loop, &directory)? {
        return Ok(());
    }
    let initial_size = event_loop
        .primary_monitor()
        .map(|monitor| initial_window_size(monitor.size().to_logical(monitor.scale_factor())))
        .unwrap_or_else(|| LogicalSize::new(1280.0, 820.0));
    let window = WindowBuilder::new()
        .with_title("Allcords")
        .with_window_icon(Icon::from_resource(1, None).ok())
        .with_theme(Some(Theme::Dark))
        .with_inner_size(initial_size)
        .with_min_inner_size(LogicalSize::new(MIN_WIDTH, MIN_HEIGHT))
        .with_visible(false)
        .build(&event_loop)?;
    dark_title_bar(&window);
    lang::load(&directory);
    network::load(&directory);
    ads::load(&directory);
    {
        // The régie is asked once, in the background: a slow or unreachable
        // service must never hold up the window.
        let proxy = event_loop.create_proxy();
        std::thread::spawn(move || {
            let ad = ads::fetch();
            ads::remember(ad);
            let _ = proxy.send_event(Event::Sponsor);
        });
    }
    let mut app = App::new(window, &directory, event_loop.create_proxy())?;
    let proxy = event_loop.create_proxy();
    app.tray = tray::Tray::new(move |action| {
        let _ = proxy.send_event(Event::Tray(action));
    })
    .ok();
    listen_for_show(event_loop.create_proxy());
    tray::desktop_shortcut_once(&directory);
    app.render();
    app.window.set_visible(true);
    updater::spawn_checker(event_loop.create_proxy());
    if updated && native_shell::christmas_season() {
        app.shell.festive_notice(format!(
            "Merry Christmas from the Allcords team!\n\n\
             You are now on version {}, with a festive look until January 6: \
             snow, a Christmas tree and a few surprises. Your accounts and settings are intact.\n\n\
             Happy holidays, and see you in the new year!",
            updater::CURRENT
        ));
    } else if updated {
        app.shell.notice(lang::pick(
            format!(
                "Allcords est à jour : version {}. Tes comptes et tes réglages sont intacts.",
                updater::CURRENT
            ),
            format!(
                "Allcords is up to date: version {}. Your accounts and settings are intact.",
                updater::CURRENT
            ),
        ));
    }
    event_loop.run(move |event, _, control_flow| {
        let _keep_mutex = &instance;
        let result = match event {
            WindowEventLoop::UserEvent(event) => app.handle(event),
            WindowEventLoop::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if app.deleting.is_none() && !app.exiting {
                    app.hide_to_tray();
                }
                Ok(())
            }
            WindowEventLoop::WindowEvent {
                event: WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. },
                ..
            } => {
                app.resize();
                Ok(())
            }
            WindowEventLoop::MainEventsCleared => {
                app.drop_retired();
                app.check_inactive_tabs();
                app.poll_account()
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            app.notice(error);
        }
        *control_flow = if app.ready_to_exit() {
            ControlFlow::Exit
        } else {
            app.next_tick()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
        };
    });
}

/// Writes a native crash (abort, e.g. from a C++ component inside the process)
/// to crash.log with the call stack, then lets the process end as it would have.
extern "C" fn on_abort(_signal: i32) {
    if let Some(folder) = env::var_os("LOCALAPPDATA") {
        let path = PathBuf::from(folder).join("Allcords").join("crash.log");
        let thread = std::thread::current();
        let line = format!(
            "[abort] Allcords {} thread {:?}\n{}\n",
            env!("CARGO_PKG_VERSION"),
            thread.name().unwrap_or("?"),
            std::backtrace::Backtrace::force_capture()
        );
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            use std::io::Write;
            let _ = file.write_all(line.as_bytes());
        }
    }
}

fn install_abort_log() {
    unsafe extern "C" {
        fn signal(signal: i32, handler: usize) -> usize;
    }
    const SIGABRT: i32 = 22;
    unsafe {
        signal(SIGABRT, on_abort as extern "C" fn(i32) as usize);
    }
}

/// Keeps a trace of unexpected failures in %LOCALAPPDATA%\Allcords\crash.log.
fn install_crash_log() {
    install_abort_log();
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(folder) = env::var_os("LOCALAPPDATA") {
            let path = PathBuf::from(folder).join("Allcords").join("crash.log");
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|t| t.as_secs())
                .unwrap_or_default();
            let line = format!(
                "[{stamp}] Allcords {} : {info}\n{}\n",
                env!("CARGO_PKG_VERSION"),
                std::backtrace::Backtrace::force_capture()
            );
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                use std::io::Write;
                let _ = file.write_all(line.as_bytes());
            }
        }
        default(info);
    }));
}

fn main() {
    install_crash_log();
    if let Err(error) = run() {
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(format!("{error:#}")),
                w!("Allcords"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}
