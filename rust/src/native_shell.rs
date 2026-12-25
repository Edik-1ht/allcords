//! Allcords' native account manager. Only Discord's own content uses WebView2.
#![allow(unsafe_op_in_unsafe_fn)]

use crate::{
    Command, Event, HEADER_HEIGHT, Page, ShellState, overlay::Cutout, profiles::Profile, rail_width,
};
use anyhow::{Context, Result};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc,
    time::Duration,
};
use tao::{event_loop::EventLoopProxy, platform::windows::WindowExtWindows, window::Window};
use windows::{
    Win32::{
        Foundation::{HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{Gdi::*, GdiPlus as gp},
        System::{
            DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
            LibraryLoader::GetModuleHandleW,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetKeyState, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL,
                VK_SHIFT,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

fn clipboard_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let result = (|| {
            let handle = HGLOBAL(GetClipboardData(13).ok()?.0);
            let pointer = GlobalLock(handle);
            if pointer.is_null() {
                return None;
            }
            let length = (GlobalSize(handle) / 2).min(512);
            let units = std::slice::from_raw_parts(pointer.cast::<u16>(), length);
            let end = units.iter().position(|unit| *unit == 0).unwrap_or(length);
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(handle);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

// Monochrome palette, from the darkest layer (the rail) to the brightest text.
// Four steps of depth, each one a shade lighter: rail, page, card, row. Surfaces
// carry the layout, borders only underline it.
/// Or, blanc et noir. La page et la barre sont d'un noir franc, comme dans
/// Liner ; les surfaces montent par paliers, et rien d'autre n'est coloré.
/// Les calculs de mouvement du kit Allcords-UI : une courbe et la géométrie
/// de chaque commande, en pixels logiques.
mod motion;

const RAIL_BG: u32 = 0x080808;
const BG: u32 = 0x080808;
const SURFACE: u32 = 0x171717;
/// A row inside a card: the lightest surface of all.
const RAISED: u32 = 0x242424;
const BORDER: u32 = 0x282828;
const TEXT: u32 = 0xffffff;
const SOFT: u32 = 0xb5b5b5;
const MUTED: u32 = 0xa2a2a2;
const FAINT: u32 = 0x959595;
/// Text drawn on white surfaces.
const INK: u32 = 0x080808;
/// The one colour in the palette: what cannot be undone, and what went wrong.
const DANGER: u32 = 0xb4b4b4;
/// The accent: pure monochrome. It marks the one action that matters on a
/// screen, never a whole surface. (Noir et blanc : plus d'or.)
const ACCENT: u32 = 0xf2f2f2;
/// A touch brighter, for the moment the pointer is on it.
const ACCENT_LIT: u32 = 0xffffff;
/// The deep of that coat: text and icons laid on the accent.
const ACCENT_INK: u32 = 0x141414;
/// Le filet gris de la charte : les bordures qui portent l'accent sans
/// l'allumer.
const ACCENT_DEEP: u32 = 0x8f8f8f;
/// Buttons, fields and small blocks.
const RADIUS: f32 = 9.0;
/// Cards, dialogs and the big panels: visibly rounder than the controls inside.
const CARD_RADIUS: f32 = 18.0;
const PICKER_ROW: i32 = 48;
const GROUP_ROW: i32 = 30;
const RAIL_GROUP: i32 = 22;
/// Gap between two rail tiles: the rounded blocks need to read one by one, not as
/// a single column.
const RAIL_GAP: i32 = 11;
const WM_MOUSE_LEAVE: u32 = 0x02A3;
const ANIMATION_TIMER: usize = 1;
/// Christmas frames while only the rail and header show (about 30 a second).
const FESTIVE_TIMER: usize = 2;
/// Posted once per screen refresh while something animates.
const WM_FRAME: u32 = WM_APP + 0x41;

/// Paces animations on the screen's refresh. A Windows timer ticks every 15.6 ms
/// with several ms of jitter against the display's 16.7 ms, so frames landed unevenly
/// (6 to 24 ms apart) and motion stuttered. `DwmFlush` returns right after each
/// composition, so one frame is drawn per refresh, every time.
mod frames {
    use super::WM_FRAME;
    use std::sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicIsize, Ordering},
    };
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::Dwm::DwmFlush,
        UI::WindowsAndMessaging::PostMessageW,
    };

    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    static RUNNING: AtomicBool = AtomicBool::new(false);
    /// Festive frames only: they may be spread out (see FRAME_GAP). An interface
    /// animation, which lasts a moment, keeps the screen's full rate.
    static CAPPED: AtomicBool = AtomicBool::new(false);
    static PENDING: AtomicBool = AtomicBool::new(false);
    static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();

    pub fn start(hwnd: HWND, capped: bool) {
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        CAPPED.store(capped, Ordering::Relaxed);
        if RUNNING.swap(true, Ordering::AcqRel) {
            return;
        }
        let thread = THREAD.get_or_init(|| {
            std::thread::Builder::new()
                .name("allcords-frames".into())
                .spawn(run)
                .map(|handle| handle.thread().clone())
                .unwrap_or_else(|_| std::thread::current())
        });
        thread.unpark();
    }

    pub fn stop() {
        RUNNING.store(false, Ordering::Release);
    }

    /// The UI thread took the last posted frame; the next refresh may post again.
    pub fn taken() {
        PENDING.store(false, Ordering::Release);
    }

    /// Longest gap between two animated frames: 30 per second is smooth to the eye
    /// for snow and twinkling lights, and costs a third of what a 75 or 144 Hz
    /// screen would ask for.
    const FRAME_GAP: std::time::Duration = std::time::Duration::from_millis(33);
    /// Les animations d'interface (défilement, survols) : une cadence RÉGULIÈRE
    /// vaut mieux qu'un débit maximal inégal. Viser chaque image sur un écran
    /// 144 Hz laissait le rendu (~10-13 ms) déborder du budget de 7 ms, donc les
    /// images tombaient de façon irrégulière et ça saccadait. En en sautant une
    /// sur deux, la cadence est tenue et régulière (≈72 i/s), donc fluide.
    const INTERFACE_GAP: std::time::Duration = std::time::Duration::from_millis(12);

    fn run() {
        let mut posted = std::time::Instant::now() - FRAME_GAP;
        loop {
            if !RUNNING.load(Ordering::Acquire) {
                std::thread::park();
                posted = std::time::Instant::now() - FRAME_GAP;
                continue;
            }
            if unsafe { DwmFlush() }.is_err() {
                std::thread::sleep(std::time::Duration::from_millis(16));
            }
            // Still on the screen's own beat, but only every second or third one:
            // a whole refresh is skipped rather than half a frame drawn late.
            let now = std::time::Instant::now();
            let gap = if CAPPED.load(Ordering::Relaxed) { FRAME_GAP } else { INTERFACE_GAP };
            if now.duration_since(posted) < gap {
                continue;
            }
            posted = now;
            // Skip a refresh rather than queue frames when the UI thread is busy.
            if RUNNING.load(Ordering::Acquire) && !PENDING.swap(true, Ordering::AcqRel) {
                let hwnd = HWND(WINDOW.load(Ordering::Relaxed) as _);
                if unsafe { PostMessageW(Some(hwnd), WM_FRAME, WPARAM(0), LPARAM(0)) }.is_err() {
                    PENDING.store(false, Ordering::Release);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Area {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
impl Area {
    fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self {
            x,
            y,
            w: w.max(0),
            h: h.max(0),
        }
    }
    fn right(self) -> i32 {
        self.x + self.w
    }
    fn bottom(self) -> i32 {
        self.y + self.h
    }
    fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    fn inset(self, n: i32) -> Self {
        Self::new(self.x + n, self.y + n, self.w - 2 * n, self.h - 2 * n)
    }
    fn intersection(self, other: Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Self::new(
            x,
            y,
            self.right().min(other.right()) - x,
            self.bottom().min(other.bottom()) - y,
        )
    }
    fn physical(self, scale: f64) -> RECT {
        let p = |value: i32| (f64::from(value) * scale).round() as i32;
        RECT {
            left: p(self.x),
            top: p(self.y),
            right: p(self.right()),
            bottom: p(self.bottom()),
        }
    }
}

pub struct Picture {
    width: i32,
    height: i32,
    bits: Vec<u8>,
    /// Copies already scaled and rounded for the sizes on screen: drawing one is a plain
    /// copy instead of a bicubic resize and a clip on every frame.
    baked: RefCell<Vec<((i32, i32, i32), usize)>>,
}
impl Drop for Picture {
    fn drop(&mut self) {
        for (_, bitmap) in self.baked.get_mut().drain(..) {
            unsafe {
                gp::GdipDisposeImage(bitmap as *mut gp::GpImage);
            }
        }
    }
}
impl Picture {
    /// The picture at `w`×`h` device pixels with corners of `diameter` pixels, cached.
    fn baked(&self, w: i32, h: i32, diameter: i32) -> Option<*mut gp::GpImage> {
        let key = (w, h, diameter);
        let mut baked = self.baked.borrow_mut();
        if let Some(index) = baked.iter().position(|(k, _)| *k == key) {
            let entry = baked.remove(index);
            baked.push(entry);
            return Some(entry.1 as *mut gp::GpImage);
        }
        let bitmap = unsafe { self.bake(w, h, diameter)? };
        // A morphing avatar passes through many radii: keep only the latest few.
        if baked.len() >= 8 {
            let (_, old) = baked.remove(0);
            unsafe {
                gp::GdipDisposeImage(old as *mut gp::GpImage);
            }
        }
        baked.push((key, bitmap as usize));
        Some(bitmap)
    }
    unsafe fn bake(&self, w: i32, h: i32, diameter: i32) -> Option<*mut gp::GpImage> {
        unsafe {
            let mut source = std::ptr::null_mut();
            if gp::GdipCreateBitmapFromScan0(
                self.width,
                self.height,
                self.width * 4,
                PIXEL_FORMAT_ARGB,
                Some(self.bits.as_ptr()),
                &mut source,
            ) != gp::Ok
            {
                return None;
            }
            let blank = |w: i32, h: i32| {
                let mut bitmap = std::ptr::null_mut();
                (gp::GdipCreateBitmapFromScan0(w, h, 0, PIXEL_FORMAT_PARGB, None, &mut bitmap)
                    == gp::Ok)
                    .then_some(bitmap)
            };
            let context = |bitmap: *mut gp::GpBitmap| {
                let mut graphics = std::ptr::null_mut();
                gp::GdipGetImageGraphicsContext(bitmap.cast(), &mut graphics);
                gp::GdipSetSmoothingMode(graphics, gp::SmoothingModeAntiAlias8x8);
                gp::GdipSetPixelOffsetMode(graphics, gp::PixelOffsetModeHighQuality);
                gp::GdipSetInterpolationMode(graphics, gp::InterpolationModeHighQualityBicubic);
                graphics
            };
            let result = (|| {
                let scaled = blank(w, h)?;
                let graphics = context(scaled);
                gp::GdipDrawImageRectI(graphics, source.cast(), 0, 0, w, h);
                gp::GdipDeleteGraphics(graphics);
                let Some(rounded) = blank(w, h) else {
                    gp::GdipDisposeImage(scaled.cast());
                    return None;
                };
                let graphics = context(rounded);
                let mut brush = std::ptr::null_mut();
                let mut path = std::ptr::null_mut();
                if gp::GdipCreateTexture(scaled.cast(), gp::WrapModeClamp, &mut brush) == gp::Ok
                    && gp::GdipCreatePath(gp::FillModeAlternate, &mut path) == gp::Ok
                {
                    let (fw, fh) = (w as f32, h as f32);
                    let d = (diameter as f32 / 2.0).min(fw).min(fh).max(1.0);
                    for (left, top, angle) in [
                        (0.0, 0.0, 180.0),
                        (fw - d, 0.0, 270.0),
                        (fw - d, fh - d, 0.0),
                        (0.0, fh - d, 90.0),
                    ] {
                        gp::GdipAddPathArc(path, left, top, d, d, angle, 90.0);
                    }
                    gp::GdipClosePathFigure(path);
                    gp::GdipFillPath(graphics, brush.cast(), path);
                }
                if !path.is_null() {
                    gp::GdipDeletePath(path);
                }
                if !brush.is_null() {
                    gp::GdipDeleteBrush(brush.cast());
                }
                gp::GdipDeleteGraphics(graphics);
                gp::GdipDisposeImage(scaled.cast());
                Some(rounded.cast::<gp::GpImage>())
            })();
            gp::GdipDisposeImage(source.cast());
            result
        }
    }
    fn decode(data: &[u8], side: u32) -> Option<Self> {
        let image = image::load_from_memory(data).ok()?;
        let image = if image.width() > side || image.height() > side {
            image.resize(side, side, image::imageops::FilterType::Lanczos3)
        } else {
            image
        }
        .to_rgba8();
        let (width, height) = image.dimensions();
        let mut bits = image.into_raw();
        for pixel in bits.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Some(Self {
            width: width as i32,
            height: height as i32,
            bits,
            baked: RefCell::new(Vec::new()),
        })
    }
}

fn avatar_worker(
    directory: PathBuf,
    proxy: EventLoopProxy<Event>,
    requests: mpsc::Receiver<String>,
) {
    let _ = std::fs::create_dir_all(&directory);
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .build();
    let agent: ureq::Agent = config.into();
    for url in requests {
        // The profile store validates and canonicalizes Discord CDN avatar URLs.
        let key = url
            .split('?')
            .next()
            .unwrap_or(&url)
            .replace("https://cdn.discordapp.com/", "")
            .replace('/', "_");
        if !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
        {
            continue;
        }
        let file = directory.join(key);
        let mut picture = std::fs::read(&file)
            .ok()
            .and_then(|bytes| Picture::decode(&bytes, 256));
        let custom = url.contains("/avatars/") && !url.contains("/embed/avatars/");
        let request_url = if custom {
            url.split('?').next().unwrap_or(&url).to_owned() + "?size=256"
        } else {
            url.clone()
        };
        if picture.is_none() || (custom && picture.as_ref().is_some_and(|p| p.width < 192)) {
            if let Ok(mut response) = agent.get(&request_url).call()
                && let Ok(bytes) = response
                    .body_mut()
                    .with_config()
                    .limit(512 * 1024)
                    .read_to_vec()
                && let Some(decoded) = Picture::decode(&bytes, 256)
            {
                let _ = std::fs::write(file, bytes);
                picture = Some(decoded);
            }
        }
        let _ = proxy.send_event(Event::AvatarReady(url, picture));
    }
}

struct GdiPlus(usize);
impl GdiPlus {
    fn start() -> Result<Self> {
        let mut token = 0;
        let input = gp::GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        anyhow::ensure!(
            unsafe { gp::GdiplusStartup(&mut token, &input, std::ptr::null_mut()) } == gp::Ok,
            "Impossible d'initialiser le moteur graphique Windows."
        );
        Ok(Self(token))
    }
}
impl Drop for GdiPlus {
    fn drop(&mut self) {
        unsafe {
            gp::GdiplusShutdown(self.0);
        }
    }
}

// GDI+ uses straight-alpha BGRA memory for the native PixelFormat32bppARGB.
const PIXEL_FORMAT_ARGB: i32 = 0x0026200A;
const PIXEL_FORMAT_PARGB: i32 = 0x000E200B;
/// Colors without an alpha byte are opaque; `0xAARRGGBB` values keep their alpha.
/// Le mode Noël est éteint à la demande : plus de neige, de sapin ni de logo
/// de fête. Le calendrier reste là, il suffit de repasser ceci à true.
const CHRISTMAS: bool = false;
/// From 1 December to 6 January, Allcords dresses up for Christmas.
pub fn christmas_season() -> bool {
    CHRISTMAS && {
        let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        festive_day(now.wMonth, now.wDay)
    }
}
fn festive_day(month: u16, day: u16) -> bool {
    month == 12 || (month == 1 && day <= 6)
}
/// A fixed pseudo-random value in [0, 1) for item `i` and channel `k`.
fn noise(i: i32, k: u32) -> f32 {
    let mut v = (i as u32).wrapping_mul(0x9e37_79b9) ^ k.wrapping_mul(0x85eb_ca6b);
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb_352d);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846c_a68b);
    v ^= v >> 16;
    (v >> 8) as f32 / (1u32 << 24) as f32
}
/// Attention : une couleur dont l'octet de tête vaut zéro est traitée comme
/// opaque. Une transparence calculée qui tombe à zéro par arrondi repasse donc
/// en plein — il faut la planchéier à 1, ou ne rien dessiner.
fn argb(color: u32) -> u32 {
    if color >> 24 == 0 {
        0xff000000 | color
    } else {
        color
    }
}
/// Blends two opaque grays (or any RGB colors) for hover and selection transitions.
fn mix(from: u32, to: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let a = ((from >> shift) & 0xff) as f32;
        let b = ((to >> shift) & 0xff) as f32;
        ((a + (b - a) * t).round() as u32 & 0xff) << shift
    };
    channel(16) | channel(8) | channel(0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Weight {
    Regular,
    Semibold,
    Bold,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Icon {
    Plus,
    Gear,
    Switch,
    Reload,
    Search,
    Close,
    Check,
    Mic,
    Camera,
    Monitor,
    Window,
    Speaker,
    Trash,
    Pencil,
    Power,
    Stop,
    Puzzle,
    Download,
}

thread_local! {
    /// Off-screen bitmap the UI is drawn into, kept between paints (recreated on resize).
    static BACK_BUFFER: Cell<Option<(isize, isize, isize, i32, i32)>> = const { Cell::new(None) };
    static SCENE_BUFFER: Cell<Option<(isize, isize, isize, i32, i32)>> = const { Cell::new(None) };
    /// The scene buffer holds the current window (minus the festive layer).
    static SCENE_READY: Cell<bool> = const { Cell::new(false) };
    /// Something else than the festive layer changed since the last paint.
    static SCENE_STALE: Cell<bool> = const { Cell::new(true) };
    /// Festive pictures ready to copy as they are (key, bitmap, cached bitmap).
    static SPRITES: std::cell::RefCell<Vec<(u64, usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// When the current screen refresh began: the festive layer moves by whole
    /// refreshes, so its motion stays even when a paint runs a little late.
    static FRAME_TIME: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    /// This paint only moves the festive layer.
    static FESTIVE_TICK: Cell<bool> = const { Cell::new(false) };
}

/// Returns the memory DC of a `width`×`height` back buffer, reusing the previous one.
/// Seconds of festive animation at the current screen refresh.
fn festive_time(clock: std::time::Instant) -> f32 {
    let now = FRAME_TIME.get().unwrap_or_else(std::time::Instant::now);
    now.saturating_duration_since(clock).as_secs_f32()
}

unsafe fn back_buffer(dc: HDC, width: i32, height: i32) -> Option<HDC> {
    BACK_BUFFER.with(|cell| unsafe { buffer_in(cell, dc, width, height) })
}
/// The window without its festive animation: each Christmas frame starts from a copy
/// of it, so only the snow, lights and logo are drawn again.
unsafe fn scene_buffer(dc: HDC, width: i32, height: i32) -> Option<HDC> {
    SCENE_BUFFER.with(|cell| unsafe {
        let fresh = !matches!(cell.get(), Some((_, _, _, w, h)) if (w, h) == (width, height));
        if fresh {
            SCENE_READY.set(false);
        }
        buffer_in(cell, dc, width, height)
    })
}
unsafe fn buffer_in(
    cell: &Cell<Option<(isize, isize, isize, i32, i32)>>,
    dc: HDC,
    width: i32,
    height: i32,
) -> Option<HDC> {
    {
        if let Some((buffer, _, _, w, h)) = cell.get()
            && (w, h) == (width, height)
        {
            return Some(HDC(buffer as _));
        }
        if let Some((buffer, bitmap, previous, _, _)) = cell.take() {
            SelectObject(HDC(buffer as _), HGDIOBJ(previous as _));
            let _ = DeleteObject(HGDIOBJ(bitmap as _));
            let _ = DeleteDC(HDC(buffer as _));
        }
        let buffer = CreateCompatibleDC(Some(dc));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(buffer);
            return None;
        };
        let previous = SelectObject(buffer, bitmap.into());
        cell.set(Some((buffer.0 as isize, bitmap.0 as isize, previous.0 as isize, width, height)));
        Some(buffer)
    }
}

/// Paint timings, written to %LOCALAPPDATA%\Allcords\perf.log when ALLCORDS_PERF is set.
mod perf {
    use std::{cell::RefCell, time::Duration};
    use windows::Win32::Foundation::RECT;

    thread_local! {
        static SAMPLES: RefCell<Option<Vec<(f64, i32)>>> =
            RefCell::new(std::env::var_os("ALLCORDS_PERF").map(|_| Vec::new()));
        static GAPS: RefCell<Option<(Option<std::time::Instant>, Vec<f64>)>> =
            RefCell::new(std::env::var_os("ALLCORDS_PERF").map(|_| (None, Vec::new())));
    }

    /// Time between consecutive animation frames: the regularity the eye notices.
    pub fn animation_frame(animating: bool) {
        GAPS.with(|gaps| {
            let mut gaps = gaps.borrow_mut();
            let Some((last, list)) = gaps.as_mut() else {
                return;
            };
            let now = std::time::Instant::now();
            if !animating {
                *last = None;
                return;
            }
            if let Some(previous) = last.replace(now) {
                list.push((now - previous).as_secs_f64() * 1000.0);
            }
            if list.len() < 240 {
                return;
            }
            let mut times = list.clone();
            times.sort_by(f64::total_cmp);
            let mean = times.iter().sum::<f64>() / times.len() as f64;
            let jitter = (times.iter().map(|t| (t - mean).powi(2)).sum::<f64>() / times.len() as f64).sqrt();
            let line = format!(
                "{} écarts entre images animées : médiane {:.2} ms, p5 {:.2}, p95 {:.2}, max {:.2}, écart-type {:.2}, >20 ms : {}\n",
                times.len(),
                times[times.len() / 2],
                times[times.len() * 5 / 100],
                times[times.len() * 95 / 100],
                times[times.len() - 1],
                jitter,
                times.iter().filter(|t| **t > 20.0).count()
            );
            list.clear();
            write(&line);
        });
    }

    fn write(line: &str) {
        if let Some(folder) = std::env::var_os("LOCALAPPDATA") {
            use std::io::Write;
            let path = std::path::PathBuf::from(folder).join("Allcords").join("perf.log");
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = file.write_all(line.as_bytes());
            }
        }
    }

    thread_local! {
        static SECTIONS: RefCell<([f64; 5], u32)> = const { RefCell::new(([0.0; 5], 0)) };
    }
    /// Average time of the named parts of a full frame, logged every 60 frames.
    pub fn parts(label: &'static str, times: &[Duration]) {
        thread_local! {
            static ON: bool = std::env::var_os("ALLCORDS_PERF").is_some();
            static SUM: RefCell<std::collections::HashMap<&'static str, (Vec<f64>, u32)>> = RefCell::new(Default::default());
        }
        if !ON.with(|on| *on) {
            return;
        }
        SUM.with(|s| {
            let mut s = s.borrow_mut();
            let entry = s.entry(label).or_insert_with(|| (vec![0.0; times.len()], 0));
            for (sum, time) in entry.0.iter_mut().zip(times) {
                *sum += time.as_secs_f64() * 1000.0;
            }
            entry.1 += 1;
            if entry.1 >= 60 {
                let n = entry.1 as f64;
                let values: Vec<String> = entry.0.iter().map(|v| format!("{:.2}", v / n)).collect();
                write(&format!("{label} : {}\n", values.join(" / ")));
                *entry = (vec![0.0; times.len()], 0);
            }
        });
    }
    /// Time spent in one part of the festive layer (0 logo, 1 snow bank, 2 tree, 3 snow, 4 copy).
    pub fn section(part: usize, time: Duration) {
        thread_local! {
            static ON: bool = std::env::var_os("ALLCORDS_PERF").is_some();
        }
        if !ON.with(|on| *on) {
            return;
        }
        SECTIONS.with(|s| {
            let mut s = s.borrow_mut();
            s.0[part] += time.as_secs_f64() * 1000.0;
            if part == 3 {
                s.1 += 1;
            }
            if s.1 >= 120 {
                let n = s.1 as f64;
                let line = format!(
                    "noel : logo {:.2} ms, neige au sol {:.2}, sapin {:.2}, flocons {:.2}, copie {:.2}\n",
                    s.0[0] / n, s.0[1] / n, s.0[2] / n, s.0[3] / n, s.0[4] / n
                );
                *s = ([0.0; 5], 0);
                if let Some(folder) = std::env::var_os("LOCALAPPDATA") {
                    use std::io::Write;
                    let path = std::path::PathBuf::from(folder).join("Allcords").join("perf.log");
                    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                        let _ = file.write_all(line.as_bytes());
                    }
                }
            }
        });
    }

    pub fn record(time: Duration, dirty: &RECT) {
        SAMPLES.with(|samples| {
            let mut samples = samples.borrow_mut();
            let Some(list) = samples.as_mut() else {
                return;
            };
            let area = (dirty.right - dirty.left) * (dirty.bottom - dirty.top);
            list.push((time.as_secs_f64() * 1000.0, area));
            if list.len() < 120 {
                return;
            }
            let mut times: Vec<f64> = list.iter().map(|s| s.0).collect();
            times.sort_by(f64::total_cmp);
            let line = format!(
                "{} images : médiane {:.2} ms, p95 {:.2} ms, max {:.2} ms, zone moyenne {} px\n",
                times.len(),
                times[times.len() / 2],
                times[times.len() * 95 / 100],
                times[times.len() - 1],
                list.iter().map(|s| s.1 as i64).sum::<i64>() / list.len() as i64
            );
            list.clear();
            if let Some(folder) = std::env::var_os("LOCALAPPDATA") {
                use std::io::Write;
                let path = std::path::PathBuf::from(folder).join("Allcords").join("perf.log");
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    let _ = file.write_all(line.as_bytes());
                }
            }
        });
    }
}

struct Canvas {
    graphics: *mut gp::GpGraphics,
    regular: *mut gp::GpFontFamily,
    semibold: *mut gp::GpFontFamily,
    scale: f64,
}
impl Canvas {
    fn new(dc: HDC, scale: f64) -> Option<Self> {
        unsafe {
            let mut graphics = std::ptr::null_mut();
            if gp::GdipCreateFromHDC(dc, &mut graphics) != gp::Ok {
                return None;
            }
            let (regular, semibold) = font_families();
            if regular.is_null() {
                gp::GdipDeleteGraphics(graphics);
                return None;
            }
            // 8x4 box filter: smooth edges at a fraction of the 8x8 cost.
            gp::GdipSetSmoothingMode(graphics, gp::SmoothingModeAntiAlias);
            gp::GdipSetPixelOffsetMode(graphics, gp::PixelOffsetModeHighQuality);
            gp::GdipSetTextRenderingHint(graphics, gp::TextRenderingHintAntiAliasGridFit);
            gp::GdipSetInterpolationMode(graphics, gp::InterpolationModeHighQualityBicubic);
            Some(Self {
                graphics,
                regular,
                semibold,
                scale,
            })
        }
    }
    fn px(&self, value: f32) -> f32 {
        value * self.scale as f32
    }
    fn fill(&self, area: Area, color: u32) {
        if area.w <= 0 || area.h <= 0 {
            return;
        }
        unsafe {
            let mut brush = std::ptr::null_mut();
            if gp::GdipCreateSolidFill(argb(color), &mut brush) != gp::Ok {
                return;
            }
            let r = area.physical(self.scale);
            gp::GdipFillRectangleI(
                self.graphics,
                brush.cast(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
            );
            gp::GdipDeleteBrush(brush.cast());
        }
    }
    fn rounded_path(&self, area: Area, radius: f32, inset: f32) -> Option<*mut gp::GpPath> {
        let r = area.physical(self.scale);
        let (x, y) = (r.left as f32 + inset, r.top as f32 + inset);
        let (w, h) = (
            (r.right - r.left) as f32 - 2.0 * inset,
            (r.bottom - r.top) as f32 - 2.0 * inset,
        );
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let d = (radius * 2.0 * self.scale as f32).min(w).min(h).max(1.0);
        unsafe {
            let mut path = std::ptr::null_mut();
            if gp::GdipCreatePath(gp::FillModeAlternate, &mut path) != gp::Ok {
                return None;
            }
            for (left, top, angle) in [
                (x, y, 180.0),
                (x + w - d, y, 270.0),
                (x + w - d, y + h - d, 0.0),
                (x, y + h - d, 90.0),
            ] {
                gp::GdipAddPathArc(path, left, top, d, d, angle, 90.0);
            }
            gp::GdipClosePathFigure(path);
            Some(path)
        }
    }
    fn shape(&self, area: Area, color: Option<u32>, border: Option<u32>, radius: f32) {
        let Some(path) = self.rounded_path(area, radius, 0.5) else {
            return;
        };
        unsafe {
            if let Some(color) = color {
                let mut brush = std::ptr::null_mut();
                if gp::GdipCreateSolidFill(argb(color), &mut brush) == gp::Ok {
                    gp::GdipFillPath(self.graphics, brush.cast(), path);
                    gp::GdipDeleteBrush(brush.cast());
                }
            }
            if let Some(border) = border {
                let mut pen = std::ptr::null_mut();
                if gp::GdipCreatePen1(argb(border), 1.0, gp::UnitPixel, &mut pen) == gp::Ok {
                    gp::GdipDrawPath(self.graphics, pen, path);
                    gp::GdipDeletePen(pen);
                }
            }
            gp::GdipDeletePath(path);
        }
    }
    fn round(&self, area: Area, color: u32, border: u32, radius: i32) {
        self.shape(area, Some(color), Some(border), radius as f32);
    }
    fn fill_round(&self, area: Area, color: u32, radius: f32) {
        self.shape(area, Some(color), None, radius);
    }
    fn outline(&self, area: Area, color: u32, radius: f32) {
        self.shape(area, None, Some(color), radius);
    }
    fn circle(&self, area: Area, color: u32) {
        self.fill_round(area, color, area.w.min(area.h) as f32 / 2.0);
    }
    /// A picture of `pw`×`ph` device pixels painted once by `paint`, then copied as is at
    /// (x, y) device pixels: the cheapest way to draw something on every frame.
    fn sprite(&self, key: u64, pw: i32, ph: i32, x: i32, y: i32, paint: impl FnOnce(*mut gp::GpGraphics)) {
        if pw <= 0 || ph <= 0 {
            return;
        }
        let key = key ^ ((pw as u64) << 40) ^ ((ph as u64) << 20);
        let cached = SPRITES.with(|sprites| unsafe {
            let mut sprites = sprites.borrow_mut();
            if let Some(entry) = sprites.iter().find(|e| e.0 == key) {
                return Some(entry.2);
            }
            let mut bitmap = std::ptr::null_mut();
            if gp::GdipCreateBitmapFromScan0(pw, ph, 0, PIXEL_FORMAT_PARGB, None, &mut bitmap) != gp::Ok {
                return None;
            }
            let mut graphics = std::ptr::null_mut();
            gp::GdipGetImageGraphicsContext(bitmap.cast(), &mut graphics);
            gp::GdipSetSmoothingMode(graphics, gp::SmoothingModeAntiAlias8x8);
            gp::GdipSetPixelOffsetMode(graphics, gp::PixelOffsetModeHalf);
            gp::GdipSetInterpolationMode(graphics, gp::InterpolationModeHighQualityBilinear);
            paint(graphics);
            gp::GdipDeleteGraphics(graphics);
            let mut cached = std::ptr::null_mut();
            if gp::GdipCreateCachedBitmap(bitmap, self.graphics, &mut cached) != gp::Ok {
                gp::GdipDisposeImage(bitmap.cast());
                return None;
            }
            // Old sizes go once the window was resized a few times.
            if sprites.len() >= 160 {
                let (_, old_bitmap, old_cached) = sprites.remove(0);
                gp::GdipDeleteCachedBitmap(old_cached as *mut gp::GpCachedBitmap);
                gp::GdipDisposeImage(old_bitmap as *mut gp::GpImage);
            }
            sprites.push((key, bitmap as usize, cached as usize));
            Some(cached as usize)
        });
        if let Some(cached) = cached {
            unsafe {
                gp::GdipDrawCachedBitmap(self.graphics, cached as *mut gp::GpCachedBitmap, x, y);
            }
        }
    }
    /// Draws a still piece of the interface once into a cached bitmap, then only
    /// copies it: scrolling past it costs a blit instead of every shape and text.
    /// `key` must change whenever what `paint` draws changes; `margin` leaves room
    /// for shadows outside `area`. `paint` draws with the usual coordinates.
    fn cached(&self, key: u64, area: Area, margin: i32, paint: impl FnOnce(&Canvas)) {
        let outer = Area::new(area.x - margin, area.y - margin, area.w + 2 * margin, area.h + 2 * margin);
        let r = outer.physical(self.scale);
        let (regular, semibold, scale) = (self.regular, self.semibold, self.scale);
        let key = key ^ (self.scale.to_bits().rotate_left(17));
        self.sprite(key, r.right - r.left, r.bottom - r.top, r.left, r.top, |g| unsafe {
            gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
            gp::GdipSetPixelOffsetMode(g, gp::PixelOffsetModeHighQuality);
            gp::GdipSetTextRenderingHint(g, gp::TextRenderingHintAntiAliasGridFit);
            gp::GdipSetInterpolationMode(g, gp::InterpolationModeHighQualityBicubic);
            gp::GdipTranslateWorldTransform(g, -(r.left as f32), -(r.top as f32), gp::MatrixOrderPrepend);
            // Borrowed graphics: the sprite cache deletes it, not this canvas.
            let canvas = std::mem::ManuallyDrop::new(Canvas { graphics: g, regular, semibold, scale });
            paint(&canvas);
        });
    }
    /// A disc at a fractional position (logical units), for smooth small motion.
    fn dot(&self, x: f32, y: f32, radius: f32, color: u32) {
        if radius <= 0.0 {
            return;
        }
        let (x, y, r) = (self.px(x), self.px(y), self.px(radius));
        unsafe {
            let mut brush = std::ptr::null_mut();
            if gp::GdipCreateSolidFill(argb(color), &mut brush) == gp::Ok {
                gp::GdipFillEllipse(self.graphics, brush.cast(), x - r, y - r, 2.0 * r, 2.0 * r);
                gp::GdipDeleteBrush(brush.cast());
            }
        }
    }
    /// Many discs (x, y, radius, color) with a single brush.
    fn dots(&self, dots: &[(f32, f32, f32, u32)]) {
        unsafe {
            let mut brush = std::ptr::null_mut();
            if gp::GdipCreateSolidFill(0, &mut brush) != gp::Ok {
                return;
            }
            for &(x, y, r, color) in dots {
                let (x, y, r) = (self.px(x), self.px(y), self.px(r));
                gp::GdipSetSolidFillColor(brush, argb(color));
                gp::GdipFillEllipse(self.graphics, brush.cast(), x - r, y - r, 2.0 * r, 2.0 * r);
            }
            gp::GdipDeleteBrush(brush.cast());
        }
    }
    /// A filled polygon; points in logical units.
    fn polygon(&self, points: &[(f32, f32)], color: u32) {
        if points.len() < 3 {
            return;
        }
        let points: Vec<gp::PointF> =
            points.iter().map(|&(x, y)| gp::PointF { X: self.px(x), Y: self.px(y) }).collect();
        unsafe {
            let mut brush = std::ptr::null_mut();
            if gp::GdipCreateSolidFill(argb(color), &mut brush) == gp::Ok {
                gp::GdipFillPolygon(
                    self.graphics,
                    brush.cast(),
                    points.as_ptr(),
                    points.len() as i32,
                    gp::FillModeAlternate,
                );
                gp::GdipDeleteBrush(brush.cast());
            }
        }
    }
    /// Soft shadow cast downward by a raised surface. Two translucent black layers
    /// grow and offset down for a gentle falloff; `strength` scales the opacity
    /// (e.g. with a card's hover progress).
    fn shadow(&self, area: Area, radius: f32, strength: f32) {
        let strength = strength.clamp(0.0, 1.0);
        for (grow, dy, alpha) in [(7.0_f32, 6.0_f32, 0.10_f32), (3.0, 3.0, 0.16)] {
            let a = ((alpha * strength * 255.0) as u32) & 0xff;
            if a == 0 {
                continue;
            }
            let g = grow as i32;
            let shadow = Area::new(area.x - g, area.y + dy as i32, area.w + 2 * g, area.h + g);
            self.shape(shadow, Some((a << 24) | 0x000000), None, radius + grow);
        }
    }
    fn pen(&self, color: u32, width: f32) -> Option<*mut gp::GpPen> {
        unsafe {
            let mut pen = std::ptr::null_mut();
            if gp::GdipCreatePen1(argb(color), self.px(width), gp::UnitPixel, &mut pen) != gp::Ok {
                return None;
            }
            gp::GdipSetPenStartCap(pen, gp::LineCapRound);
            gp::GdipSetPenEndCap(pen, gp::LineCapRound);
            gp::GdipSetPenLineJoin(pen, gp::LineJoinRound);
            Some(pen)
        }
    }
    /// Draws an arc around the center of `area`; angles are clockwise from 3 o'clock.
    fn arc(&self, area: Area, start: f32, sweep: f32, color: u32, width: f32) {
        let Some(pen) = self.pen(color, width) else {
            return;
        };
        let r = area.physical(self.scale);
        unsafe {
            gp::GdipDrawArc(
                self.graphics,
                pen,
                r.left as f32,
                r.top as f32,
                (r.right - r.left) as f32,
                (r.bottom - r.top) as f32,
                start,
                sweep,
            );
            gp::GdipDeletePen(pen);
        }
    }
    fn font(&self, size: f32, weight: Weight) -> Option<*mut gp::GpFont> {
        let (family, style) = match weight {
            Weight::Regular => (self.regular, gp::FontStyleRegular),
            Weight::Semibold if !self.semibold.is_null() => (self.semibold, gp::FontStyleRegular),
            _ => (self.regular, gp::FontStyleBold),
        };
        let pixels = self.px(size);
        let key = (pixels.to_bits(), weight as u8);
        FONTS.with(|fonts| {
            if let Some(&font) = fonts.borrow().get(&key) {
                return Some(font as *mut gp::GpFont);
            }
            let mut font = std::ptr::null_mut();
            let created = unsafe {
                gp::GdipCreateFont(family, pixels, style.0, gp::UnitPixel, &mut font) == gp::Ok
            };
            created.then(|| {
                fonts.borrow_mut().insert(key, font as usize);
                font
            })
        })
    }
    fn format(&self, align: Align, wrap: bool) -> Option<*mut gp::GpStringFormat> {
        let key = (align == Align::Center, wrap);
        FORMATS.with(|formats| {
            if let Some(&format) = formats.borrow().get(&key) {
                return Some(format as *mut gp::GpStringFormat);
            }
            let format = self.create_format(align, wrap)?;
            formats.borrow_mut().insert(key, format as usize);
            Some(format)
        })
    }
    fn create_format(&self, align: Align, wrap: bool) -> Option<*mut gp::GpStringFormat> {
        unsafe {
            let mut format = std::ptr::null_mut();
            let flags = if wrap {
                gp::StringFormatFlagsLineLimit.0
            } else {
                gp::StringFormatFlagsNoWrap.0
            };
            if gp::GdipCreateStringFormat(flags, 0, &mut format) != gp::Ok {
                return None;
            }
            gp::GdipSetStringFormatAlign(
                format,
                match align {
                    Align::Left => gp::StringAlignmentNear,
                    Align::Center => gp::StringAlignmentCenter,
                },
            );
            gp::GdipSetStringFormatLineAlign(
                format,
                if wrap {
                    gp::StringAlignmentNear
                } else {
                    gp::StringAlignmentCenter
                },
            );
            gp::GdipSetStringFormatTrimming(
                format,
                if wrap {
                    gp::StringTrimmingEllipsisWord
                } else {
                    gp::StringTrimmingEllipsisCharacter
                },
            );
            Some(format)
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn write(
        &self,
        area: Area,
        value: &str,
        size: i32,
        color: u32,
        weight: Weight,
        align: Align,
        wrap: bool,
    ) {
        if area.w <= 0 || area.h <= 0 || value.is_empty() {
            return;
        }
        let value = crate::lang::tr(value);
        let size = if wrap {
            size
        } else {
            size.min((area.h * 9 / 10).max(9))
        };
        let Some(font) = self.font(size as f32, weight) else {
            return;
        };
        unsafe {
            if let Some(format) = self.format(align, wrap) {
                let mut brush = std::ptr::null_mut();
                if gp::GdipCreateSolidFill(argb(color), &mut brush) == gp::Ok {
                    let r = area.physical(self.scale);
                    let bounds = gp::RectF {
                        X: r.left as f32 - 2.0,
                        Y: r.top as f32,
                        Width: (r.right - r.left) as f32 + 4.0,
                        Height: (r.bottom - r.top) as f32,
                    };
                    let text: Vec<u16> = value.encode_utf16().collect();
                    gp::GdipDrawString(
                        self.graphics,
                        PCWSTR(text.as_ptr()),
                        text.len() as i32,
                        font,
                        &bounds,
                        format,
                        brush.cast(),
                    );
                    gp::GdipDeleteBrush(brush.cast());
                }
            }
            let _ = font;
        }
    }
    fn text(&self, area: Area, value: &str, size: i32, color: u32, bold: bool, center: bool) {
        self.write(
            area,
            value,
            size,
            color,
            if bold { Weight::Semibold } else { Weight::Regular },
            if center { Align::Center } else { Align::Left },
            false,
        );
    }
    fn title(&self, area: Area, value: &str, size: i32, color: u32) {
        self.write(area, value, size, color, Weight::Bold, Align::Left, false);
    }
    /// Section heading: large and light, the way Liner opens each of its sections.
    fn display(&self, area: Area, value: &str, size: i32, color: u32) {
        self.write(area, value, size, color, Weight::Regular, Align::Left, false);
    }
    fn paragraph(&self, area: Area, value: &str, size: i32, color: u32) {
        self.write(area, value, size, color, Weight::Regular, Align::Left, true);
    }
    /// Logical width of one line of text, as `write` would draw it.
    fn measure(&self, value: &str, size: i32, weight: Weight) -> i32 {
        if value.is_empty() {
            return 0;
        }
        let value = crate::lang::tr(value);
        let Some(font) = self.font(size as f32, weight) else {
            return value.chars().count() as i32 * size / 2;
        };
        let mut width = 0.0;
        unsafe {
            if let Some(format) = self.format(Align::Left, false) {
                let text: Vec<u16> = value.encode_utf16().collect();
                let layout = gp::RectF {
                    X: 0.0,
                    Y: 0.0,
                    Width: 100_000.0,
                    Height: 1_000.0,
                };
                let mut bounds = gp::RectF::default();
                if gp::GdipMeasureString(
                    self.graphics,
                    PCWSTR(text.as_ptr()),
                    text.len() as i32,
                    font,
                    &layout,
                    format,
                    &mut bounds,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ) == gp::Ok
                {
                    width = bounds.Width;
                }
            }
            let _ = font;
        }
        (f64::from(width) / self.scale).ceil() as i32
    }
    fn icon(&self, area: Area, icon: Icon, color: u32) {
        let r = area.physical(self.scale);
        let cx = (r.left + r.right) as f32 / 2.0;
        let cy = (r.top + r.bottom) as f32 / 2.0;
        let side = area.w.min(area.h) as f32;
        let s = self.px((side * 0.3).clamp(5.0, 10.0));
        let Some(pen) = self.pen(color, if side < 24.0 { 1.6 } else { 1.9 }) else {
            return;
        };
        unsafe {
            let g = self.graphics;
            let line = |x1: f32, y1: f32, x2: f32, y2: f32| {
                gp::GdipDrawLine(g, pen, cx + x1 * s, cy + y1 * s, cx + x2 * s, cy + y2 * s);
            };
            let poly = |points: &[(f32, f32)], closed: bool| {
                for pair in points.windows(2) {
                    line(pair[0].0, pair[0].1, pair[1].0, pair[1].1);
                }
                if closed && let (Some(first), Some(last)) = (points.first(), points.last()) {
                    line(last.0, last.1, first.0, first.1);
                }
            };
            let ellipse = |x: f32, y: f32, radius: f32| {
                gp::GdipDrawEllipse(
                    g,
                    pen,
                    cx + (x - radius) * s,
                    cy + (y - radius) * s,
                    2.0 * radius * s,
                    2.0 * radius * s,
                );
            };
            let arc = |x: f32, y: f32, radius: f32, start: f32, sweep: f32| {
                gp::GdipDrawArc(
                    g,
                    pen,
                    cx + (x - radius) * s,
                    cy + (y - radius) * s,
                    2.0 * radius * s,
                    2.0 * radius * s,
                    start,
                    sweep,
                );
            };
            let rect = |x1: f32, y1: f32, x2: f32, y2: f32, radius: f32| {
                let mut path = std::ptr::null_mut();
                if gp::GdipCreatePath(gp::FillModeAlternate, &mut path) != gp::Ok {
                    return;
                }
                let d = 2.0 * radius * s;
                let (left, top, right, bottom) =
                    (cx + x1 * s, cy + y1 * s, cx + x2 * s, cy + y2 * s);
                for (x, y, angle) in [
                    (left, top, 180.0),
                    (right - d, top, 270.0),
                    (right - d, bottom - d, 0.0),
                    (left, bottom - d, 90.0),
                ] {
                    gp::GdipAddPathArc(path, x, y, d, d, angle, 90.0);
                }
                gp::GdipClosePathFigure(path);
                gp::GdipDrawPath(g, pen, path);
                gp::GdipDeletePath(path);
            };
            match icon {
                Icon::Download => {
                    line(0., -0.85, 0., 0.35);
                    poly(&[(-0.45, -0.08), (0., 0.38), (0.45, -0.08)], false);
                    poly(&[(-0.8, 0.45), (-0.8, 0.82), (0.8, 0.82), (0.8, 0.45)], false);
                }
                Icon::Plus => {
                    line(-0.8, 0., 0.8, 0.);
                    line(0., -0.8, 0., 0.8);
                }
                Icon::Close => {
                    line(-0.62, -0.62, 0.62, 0.62);
                    line(0.62, -0.62, -0.62, 0.62);
                }
                Icon::Check => poly(&[(-0.72, 0.02), (-0.22, 0.52), (0.74, -0.5)], false),
                Icon::Gear => {
                    ellipse(0., 0., 0.56);
                    ellipse(0., 0., 0.2);
                    for i in 0..8 {
                        let a = i as f32 * std::f32::consts::FRAC_PI_4;
                        line(a.cos() * 0.62, a.sin() * 0.62, a.cos() * 0.92, a.sin() * 0.92);
                    }
                }
                Icon::Switch => {
                    poly(&[(-0.85, -0.38), (0.85, -0.38)], false);
                    poly(&[(0.45, -0.78), (0.85, -0.38), (0.45, 0.02)], false);
                    poly(&[(0.85, 0.38), (-0.85, 0.38)], false);
                    poly(&[(-0.45, -0.02), (-0.85, 0.38), (-0.45, 0.78)], false);
                }
                Icon::Reload => {
                    arc(0., 0., 0.78, 30., 290.);
                    poly(&[(0.78, -0.82), (0.72, -0.3), (0.2, -0.38)], false);
                }
                Icon::Search => {
                    ellipse(-0.15, -0.15, 0.6);
                    line(0.3, 0.3, 0.85, 0.85);
                }
                Icon::Mic => {
                    rect(-0.32, -0.95, 0.32, 0.25, 0.32);
                    arc(0., -0.15, 0.65, 0., 180.);
                    line(0., 0.5, 0., 0.9);
                    line(-0.35, 0.9, 0.35, 0.9);
                }
                Icon::Camera => {
                    rect(-0.92, -0.55, 0.32, 0.55, 0.18);
                    poly(&[(0.32, -0.12), (0.9, -0.48), (0.9, 0.48), (0.32, 0.12)], false);
                }
                Icon::Monitor => {
                    rect(-0.92, -0.72, 0.92, 0.42, 0.12);
                    line(0., 0.42, 0., 0.78);
                    line(-0.42, 0.82, 0.42, 0.82);
                }
                Icon::Window => {
                    rect(-0.92, -0.75, 0.92, 0.75, 0.15);
                    line(-0.92, -0.35, 0.92, -0.35);
                }
                Icon::Speaker => {
                    poly(
                        &[
                            (-0.9, -0.3),
                            (-0.45, -0.3),
                            (0.05, -0.78),
                            (0.05, 0.78),
                            (-0.45, 0.3),
                            (-0.9, 0.3),
                        ],
                        true,
                    );
                    arc(0.05, 0., 0.42, -50., 100.);
                    arc(0.05, 0., 0.8, -50., 100.);
                }
                Icon::Trash => {
                    line(-0.82, -0.55, 0.82, -0.55);
                    poly(&[(-0.3, -0.55), (-0.3, -0.85), (0.3, -0.85), (0.3, -0.55)], false);
                    poly(&[(-0.6, -0.55), (-0.5, 0.88), (0.5, 0.88), (0.6, -0.55)], false);
                }
                Icon::Pencil => {
                    poly(
                        &[
                            (-0.82, 0.82),
                            (-0.65, 0.22),
                            (0.42, -0.85),
                            (0.85, -0.42),
                            (-0.22, 0.65),
                        ],
                        true,
                    );
                    line(0.15, -0.58, 0.58, -0.15);
                }
                Icon::Power => {
                    arc(0., 0.05, 0.78, 300., 300.);
                    line(0., -0.95, 0., -0.15);
                }
                Icon::Stop => rect(-0.62, -0.62, 0.62, 0.62, 0.18),
                Icon::Puzzle => {
                    rect(-0.78, -0.78, 0.78, 0.78, 0.16);
                    ellipse(0.0, -0.78, 0.26);
                    ellipse(0.78, 0.0, 0.26);
                }
            }
            gp::GdipDeletePen(pen);
        }
    }
    fn clip(&self, area: Area) -> u32 {
        unsafe {
            let mut saved = 0;
            gp::GdipSaveGraphics(self.graphics, &mut saved);
            let r = area.physical(self.scale);
            gp::GdipSetClipRectI(
                self.graphics,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                gp::CombineModeIntersect,
            );
            saved
        }
    }
    fn restore(&self, saved: u32) {
        unsafe {
            gp::GdipRestoreGraphics(self.graphics, saved);
        }
    }
    fn image(&self, area: Area, picture: &Picture, radius: f32) {
        let r = area.physical(self.scale);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return;
        }
        // Diameter in half pixels keeps the morph smooth while bounding the cache.
        let diameter = (radius * 4.0 * self.scale as f32).round() as i32;
        if let Some(bitmap) = picture.baked(w, h, diameter) {
            unsafe {
                gp::GdipSetInterpolationMode(self.graphics, gp::InterpolationModeNearestNeighbor);
                gp::GdipSetPixelOffsetMode(self.graphics, gp::PixelOffsetModeHalf);
                gp::GdipDrawImageRectRectI(
                    self.graphics,
                    bitmap,
                    r.left,
                    r.top,
                    w,
                    h,
                    0,
                    0,
                    w,
                    h,
                    gp::UnitPixel,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                );
                gp::GdipSetPixelOffsetMode(self.graphics, gp::PixelOffsetModeHighQuality);
            }
        }
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            gp::GdipDeleteGraphics(self.graphics);
        }
    }
}

thread_local! {
    /// GDI+ objects reused by every paint of the UI thread; they live as long as it.
    static FAMILIES: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    static FONTS: RefCell<HashMap<(u32, u8), usize>> = RefCell::new(HashMap::new());
    static FORMATS: RefCell<HashMap<(bool, bool), usize>> = RefCell::new(HashMap::new());
}

/// A cache key for `Canvas::cached`.
fn hash_of(value: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn font_families() -> (*mut gp::GpFontFamily, *mut gp::GpFontFamily) {
    FAMILIES.with(|cell| {
        if let Some((regular, semibold)) = cell.get() {
            return (regular as *mut _, semibold as *mut _);
        }
        let family = |name: PCWSTR| unsafe {
            let mut family = std::ptr::null_mut();
            if gp::GdipCreateFontFamilyFromName(name, std::ptr::null_mut(), &mut family) == gp::Ok
            {
                family
            } else {
                std::ptr::null_mut()
            }
        };
        let regular = family(w!("Segoe UI"));
        // Optional: Windows ships it, but fall back to synthetic bold otherwise.
        let semibold = family(w!("Segoe UI Semibold"));
        if !regular.is_null() {
            cell.set(Some((regular as usize, semibold as usize)));
        }
        (regular, semibold)
    })
}

#[derive(Clone, PartialEq, Eq)]
enum DirectoryFilter {
    All,
    Loaded,
    Unread,
}

impl DirectoryFilter {
    fn matches(&self, loaded: bool, unread: bool) -> bool {
        match self {
            Self::All => true,
            Self::Loaded => loaded,
            Self::Unread => unread,
        }
    }
}

#[test]
fn directory_filters_distinguish_loaded_and_unread() {
    for loaded in [false, true] {
        for unread in [false, true] {
            assert!(DirectoryFilter::All.matches(loaded, unread));
            assert_eq!(DirectoryFilter::Loaded.matches(loaded, unread), loaded);
            assert_eq!(DirectoryFilter::Unread.matches(loaded, unread), unread);
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Action {
    Filter(DirectoryFilter),
    ResetDirectory,
    Home,
    Add,
    Open(String),
    /// Le menu d'une carte de profil, pour celui-là et pas pour l'ouvert.
    CardMenu(String),
    /// Le + de l'accueil, qui déploie quelques profils autour de lui.
    Radial,
    /// Le menu de la fenêtre étroite, quand la barre ne tient plus.
    Menu,
    Reload,
    Manage,
    Picker,
    Close,
    Stereo,
    Vencord,
    ChooseBackground,
    ClearBackground,
    Rename,
    Remove,
    Confirm,
    Cancel,
    Search,
    NativeCapture,
    SharpCamera,
    CaptureSource(usize),
    CaptureStart,
    CaptureAudio,
    CaptureStop,
    CaptureSettings,
    CaptureResolution(u32),
    Update,
    CaptureFps(u32),
    CapturePreset(u8),
    PermissionAllow,
    PermissionDeny,
    PermissionRemember,
    /// Interface language: true for English.
    Language(bool),
    /// Opens the proxy address shared by every account.
    Proxy,
    /// Opens the page of a credited project (index into `CREDITS`).
    Credit(u8),
    /// Opens the sponsor panel's link in the user's own browser.
    Sponsor,
    /// Opens the remote-support panel, and starts or stops the share.
    Support,
    SupportStart,
    SupportStop,
    /// Opens the Allcords Discord invite (the one-time banner shown when extensions
    /// are turned on).
    JoinDiscord,
}
/// Where the remote-support share is for the member.
#[derive(Clone, PartialEq, Eq)]
enum SupportUi {
    Idle,
    Starting,
    /// Sharing: the code to give the founder.
    Active(String),
    /// Could not start: the reason to show.
    Failed(String),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Popup {
    None,
    /// Les options d'un profil de l'accueil, sans avoir à l'ouvrir.
    Card,
    /// Accueil, changer, ajouter : ce que la barre offre quand elle est large.
    Menu,
    Picker,
    Manage,
    Rename,
    Remove,
    Notice,
    Share,
    Permission,
    /// The proxy address shared by every account.
    Proxy,
    /// Share a diagnostic with the support team.
    Support,
}
#[derive(Clone, PartialEq, Eq)]
struct Hit {
    area: Area,
    action: Action,
}

fn hit_hovered(hover: Option<&Hit>, action: &Action, area: Area) -> bool {
    hover.is_some_and(|hit| {
        let overlap = hit.area.intersection(area);
        &hit.action == action && overlap.w > 0 && overlap.h > 0
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Primary,
    Secondary,
    Ghost,
    /// A dark button placed on the light-to-dark welcome banner.
    OnLight,
}

/// Les deux carpes du site, portées en natif depuis `main.py` / `koi.js`.
///
/// Même anatomie, même palette, même nage : le profil du corps, les écailles,
/// les nageoires pectorales et pelviennes, les deux lobes de la caudale, la
/// crête dorsale et le sillage. Le script d'origine pose un caractère ASCII par
/// point ; ici chaque point devient un grain, parce que le cache de sprites de
/// l'interface ne tient que 160 images et qu'un atlas de glyphes le viderait à
/// chaque image. Sur un fond à trois dixièmes d'opacité le grain et la lettre
/// se ressemblent, et un seul pinceau suffit pour tout poser.
mod koi {
    use std::f32::consts::{PI, TAU};

    const RADIUS: f32 = 286.0;
    const LOOP: f32 = 15.0;
    /// Demi-largeur du nez (s = 0) au pédoncule (s = 428).
    const PROFILE: [(f32, f32); 12] = [
        (0.0, 0.0), (8.0, 21.0), (25.0, 36.0), (57.0, 49.0), (105.0, 56.0),
        (157.0, 55.0), (211.0, 47.0), (267.0, 37.0), (318.0, 26.0),
        (367.0, 15.0), (399.0, 9.0), (428.0, 10.0),
    ];
    /// La robe, du creux le plus sombre au reflet. Noir et blanc : deux nuances
    /// d'argent (la première un peu plus claire) pour garder les deux carpes
    /// distinctes sans la moindre couleur.
    const COATS: [[u32; 4]; 2] = [
        [0x2a2a2a, 0x737373, 0xc8c8c8, 0xe6e6e6],
        [0x1f1f1f, 0x6c6c6c, 0xd3d3d3, 0xf8f8f8],
    ];
    /// Pas d'échantillonnage du corps, comme dans le script. À 9 le poisson se
    /// lisait en points épars au lieu d'un corps.
    const STRIDE: f32 = 8.0;

    fn clamp(v: f32) -> f32 { v.clamp(0.0, 1.0) }
    fn smooth(v: f32) -> f32 { let v = clamp(v); v * v * (3.0 - 2.0 * v) }

    fn half_width(s: f32) -> f32 {
        for pair in PROFILE.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if s <= b.0 {
                return a.1 + (b.1 - a.1) * smooth((s - a.0) / (b.0 - a.0));
            }
        }
        PROFILE[PROFILE.len() - 1].1
    }

    /// Le grain de la peau doit être le même à chaque lancement : le script
    /// tire un Mersenne Twister de graine 186, qu'on ne peut pas rejouer ici,
    /// alors on hache l'indice du point. Le bruit ne vaut que ±0,05 de clarté.
    fn noise(i: u32) -> f32 {
        let mut x = i.wrapping_mul(2_654_435_761).wrapping_add(186);
        x ^= x >> 15;
        x = x.wrapping_mul(2_246_822_519);
        x ^= x >> 13;
        x = x.wrapping_mul(3_266_489_917);
        x ^= x >> 16;
        x as f32 / u32::MAX as f32
    }

    /// Les taches de pigment, dans les coordonnées du poisson.
    fn flecks(s: f32, n: f32, variant: usize) -> f32 {
        let v = variant as f32;
        let cloud = (0.034 * s + 0.075 * n + v).sin()
            + 0.69 * (0.063 * s - 0.057 * n + 1.2).cos()
            + 0.38 * (0.113 * s + 0.13 * n).sin();
        smooth((cloud - 0.12) / 0.86)
    }

    /// Un point du poisson : son abscisse le long de l'échine, son décalage
    /// latéral, sa clarté, son grain et, pour une nageoire, son battement.
    pub struct Dot {
        pub s: f32,
        pub n: f32,
        pub light: f32,
        pub patch: f32,
        pub size: f32,
        pub flex: f32,
    }

    /// Le corps, les nageoires et les détails, calculés une seule fois.
    pub fn anatomy() -> &'static (Vec<Dot>, Vec<Dot>) {
        static BODY: std::sync::OnceLock<(Vec<Dot>, Vec<Dot>)> = std::sync::OnceLock::new();
        BODY.get_or_init(build)
    }

    fn build() -> (Vec<Dot>, Vec<Dot>) {
        let mut skin: Vec<Dot> = Vec::new();
        let mut fins: Vec<Dot> = Vec::new();
        let mut seed = 0u32;

        // La peau : une coupe tous les STRIDE, du museau au pédoncule.
        let mut s = 3.0;
        while s < 429.0 {
            let width = half_width(s);
            let mut n = -(width / STRIDE).floor() * STRIDE;
            while n <= width {
                seed += 1;
                let eye = (s - 34.0).hypot(n.abs() - 33.0);
                if eye < 7.0 {
                    n += STRIDE;
                    continue;
                }
                let v = n / width.max(0.001);
                let depth = (1.0 - v * v).max(0.0).sqrt();
                let mut light = 0.25 + 0.49 * depth + 0.14 * v;
                if s >= 69.0 {
                    // Les écailles : une rangée sur deux est décalée.
                    let row = (n / 8.0).round();
                    let scale = ((s + (row.rem_euclid(2.0)) * 5.0 - 5.0 * (n / 25.0).powi(2))
                        * TAU / 11.0)
                        .cos();
                    light += 0.12 * scale.max(0.0).powi(3) * depth;
                    light -= 0.05 * (n * TAU / 16.0).sin().abs();
                }
                let grain = noise(seed);
                light += (grain - 0.5) * 0.10;
                if s < 70.0 {
                    // La joue attrape la lumière.
                    light += 0.08 * (-((s - 33.0) / 31.0).powi(2) - (n / 24.0).powi(2)).exp();
                }
                if v.abs() > 0.88 {
                    light += 0.07;
                }
                // Le caractère du script devient ici la taille du grain.
                let ramp = clamp(light + 0.10 * grain);
                skin.push(Dot {
                    s,
                    n,
                    light,
                    patch: 0.0,
                    size: 1.1 + 1.5 * ramp,
                    flex: 0.0,
                });
                n += STRIDE;
            }
            s += STRIDE;
        }

        // Pectorales et pelviennes : des rayons courbes depuis chaque racine.
        for (root, length, span) in [(74.0f32, 105.0f32, 90.0f32), (234.0, 69.0, 55.0)] {
            for side in [-1.0f32, 1.0] {
                for ray in 0..10 {
                    let cross = ray as f32 / 9.0;
                    for j in 1..15 {
                        let q = j as f32 / 15.0;
                        let s = root + q * length * (0.56 + 0.44 * cross);
                        let n = side
                            * (half_width(root) * 0.66
                                + span * q * (0.33 + cross * 2.0).sin()
                                - 15.0 * q * q);
                        let value = (0.43 + 0.18 * f32::from(ray % 3 == 0)) * (1.0 - 0.52 * q);
                        fins.push(Dot { s, n, light: value, patch: 0.25, size: 1.0 + q, flex: q * side });
                    }
                }
            }
        }

        // Les deux lobes de la caudale, fourchus et effilés.
        for side in [-1.0f32, 1.0] {
            for ray in 0..12 {
                let cross = ray as f32 / 11.0;
                for j in 1..21 {
                    let q = j as f32 / 20.0;
                    let length = 78.0 + 49.0 * (cross * PI * 0.81).sin();
                    let s = 416.0 + q * length;
                    let n = side
                        * (3.0 + q.powf(0.85) * (9.0 + 59.0 * cross)
                            + 11.0 * (PI * q).sin() * cross);
                    let value = (0.56 + 0.12 * f32::from(ray % 4 == 0)) * (1.0 - 0.62 * q);
                    fins.push(Dot { s, n, light: value, patch: 0.25, size: 1.0 + 1.2 * q, flex: q * side });
                }
            }
        }

        // La crête dorsale, puis les reflets sur les opercules et les barbillons.
        let mut s = 116.0;
        while s < 329.0 {
            let n = 4.0 + 7.0 * ((s - 116.0) / 213.0 * PI).sin();
            skin.push(Dot { s, n, light: 0.79, patch: 0.05, size: 1.6, flex: 0.0 });
            s += 6.0;
        }
        for side in [-1.0f32, 1.0] {
            for j in 0..10 {
                let v = j as f32 / 9.0;
                skin.push(Dot {
                    s: 68.0 + 14.0 * (v * PI).sin(),
                    n: side * (20.0 + v * 24.0),
                    light: 0.51,
                    patch: 0.05,
                    size: 1.3,
                    flex: 0.0,
                });
            }
            for j in 0..9 {
                let q = j as f32 / 8.0;
                skin.push(Dot {
                    s: 11.0 - q * 35.0,
                    n: side * (13.0 + 20.0 * q + 7.0 * q * q),
                    light: 0.66 - 0.41 * q,
                    patch: 0.05,
                    size: 1.1,
                    flex: 0.0,
                });
            }
        }
        (skin, fins)
    }


    /// Les poussières en suspension du script (allégées pour la fluidité).
    pub fn drift(out: &mut Vec<(f32, f32, f32, u32)>, view: super::Area, t: f32, scale: f32) {
        let phase = (t / LOOP).fract() * TAU;
        for i in 0..120u32 {
            // Le script tire les positions une fois sur 1080 × 1119 ; on hache
            // l'indice pour obtenir la même dispersion, stable au lancement.
            let x = noise(i * 3 + 1) * view.w as f32;
            let y = noise(i * 3 + 2) * view.h as f32;
            let seed = noise(i * 3 + 3) * TAU;
            let depth = noise(i * 3 + 7);
            let px = view.x as f32 + x + 12.0 * scale * (phase + seed).sin();
            let py = view.y as f32 + y + 16.0 * scale * (phase + seed * 2.0).cos();
            let bright = 0.11 + 0.28 * depth * (0.7 + 0.3 * (3.0 * phase + seed).sin());
            let color = super::mix(0x050505, 0x6e6e6e, bright);
            out.push((px, py, if depth > 0.98 { 2.0 } else { 1.0 } * scale.max(0.5), 0xff000000 | color));
        }
    }

    /// Une teinte de la robe, du creux (0) au reflet (1).
    pub fn ink(variant: usize, v: f32) -> u32 {
        let coat = COATS[variant];
        let level = clamp(v) * 3.0;
        let i = (level.floor() as usize).min(2);
        super::mix(coat[i], coat[i + 1], level - i as f32)
    }

    /// La couleur d'un point, taches de pigment comprises, comme dans le script.
    pub fn tone(variant: usize, light: f32, patch: f32) -> u32 {
        let base = ink(variant, light);
        if variant == 1 {
            super::mix(base, ink(0, light), patch * 0.68)
        } else {
            super::mix(base, 0x373737, patch * 0.48)
        }
    }

    /// L'échine animée : un point et sa normale le long du corps.
    const STEP: f32 = 6.0;
    const FIRST: f32 = -30.0;
    const LAST: f32 = 552.0;
    const BONES: usize = ((LAST - FIRST) / STEP) as usize + 1;

    pub struct Spine {
        variant: usize,
        phase: f32,
        points: [(f32, f32); BONES],
        normals: [(f32, f32); BONES],
    }

    impl Spine {
        pub fn new(variant: usize, time: f32) -> Self {
            let phase = (time / LOOP).fract() * TAU;
            let heading = phase - 1.13 + variant as f32 * PI;
            let radius = RADIUS + 13.0 * (2.0 * phase + 0.5).sin();
            let mut points = [(0.0, 0.0); BONES];
            let mut normals = [(0.0, 0.0); BONES];
            for (i, point) in points.iter_mut().enumerate() {
                let s = FIRST + i as f32 * STEP;
                let bend = heading - s / (RADIUS + 15.0);
                let q = clamp(s / 540.0);
                let sway = (0.7 + 33.0 * q.powf(1.8))
                    * (6.0 * phase - s * 0.024 + variant as f32 * 0.7).sin();
                let radial = radius + sway;
                *point = (radial * bend.cos(), radial * bend.sin());
            }
            for i in 0..BONES {
                let a = points[i];
                let b = points[(i + 1).min(BONES - 1)];
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = dx.hypot(dy).max(0.001);
                normals[i] = (-dy / len, dx / len);
            }
            Self { variant, phase, points, normals }
        }

        fn at(&self, s: f32, n: f32) -> (f32, f32) {
            let i = (((s - FIRST) / STEP).round().max(0.0) as usize).min(BONES - 1);
            let (p, normal) = (self.points[i], self.normals[i]);
            (p.0 + n * normal.0, p.1 + n * normal.1)
        }

        /// Tous les grains du poisson, prêts à être posés.
        pub fn stipple(&self, out: &mut Vec<(f32, f32, f32, u32)>, place: impl Fn((f32, f32)) -> (f32, f32), scale: f32, alpha: u32) {
            let (skin, fins) = anatomy();
            let flutter = 6.0 * self.phase + self.variant as f32;
            for dot in fins {
                let n = dot.n + 7.0 * dot.flex * (flutter - dot.s * 0.023).sin();
                let (x, y) = place(self.at(dot.s, n));
                let color = (alpha << 24) | (tone(self.variant, dot.light, dot.patch) & 0xffffff);
                out.push((x, y, (dot.size * scale).max(0.6), color));
            }
            for dot in skin {
                let patch = if dot.patch > 0.0 { dot.patch } else { flecks(dot.s, dot.n, self.variant) };
                let (x, y) = place(self.at(dot.s, dot.n));
                let color = (alpha << 24) | (tone(self.variant, dot.light, patch) & 0xffffff);
                // Moins de grains (STRIDE plus large) mais un peu plus gros :
                // la peau garde la même densité à l'œil, pour bien moins de coût.
                out.push((x, y, (dot.size * scale * 1.3).max(0.7), color));
            }
            // L'oeil et son reflet, de chaque côté de la tête.
            let eye = if self.variant == 0 { 0x909090 } else { 0xb4b4b4 };
            for side in [-1.0f32, 1.0] {
                let (x, y) = place(self.at(34.0, side * 33.0));
                out.push((x, y, (2.6 * scale).max(1.2), (alpha << 24) | eye));
                let (x, y) = place(self.at(29.0, side * 34.0));
                out.push((x, y, (1.2 * scale).max(0.6), (alpha << 24) | 0xe6e6e6));
            }
        }

        /// Le halo chaud du script : quatre foyers le long du corps. L'original
        /// l'ajoute en lumière sur une surface floutée ; ici ce sont des disques
        /// de plus en plus larges et de plus en plus transparents, ce qui donne
        /// le même éclaircissement sur une eau aussi sombre.
        pub fn glow(&self, out: &mut Vec<(f32, f32, f32, u32)>, place: impl Fn((f32, f32)) -> (f32, f32), scale: f32) {
            // Halo argenté (ex-« chaud ») : la lueur de l'orbe, en noir et blanc.
            let warm = if self.variant == 0 { 0x606060 } else { 0x565656 };
            // La lueur cesse de grossir au-delà d'une certaine taille : en plein
            // écran, de gros disques translucides coûtaient bien trop cher.
            let gscale = scale.min(1.8);
            for (s, gain) in [(53.0f32, 0.85f32), (111.0, 1.0), (174.0, 0.74), (234.0, 0.42)] {
                let (x, y) = place(self.at(s, 0.0));
                for ring in 0..5 {
                    let q = ring as f32 / 4.0;
                    let radius = (28.0 + 150.0 * q) * gscale;
                    let alpha = (0x4e as f32 * gain * (1.0 - q).powi(2)) as u32;
                    if alpha > 1 {
                        out.push((x, y, radius, (alpha << 24) | warm));
                    }
                }
            }
        }

        /// Le sillage : des particules qui filent derrière la queue.
        pub fn wake(&self, out: &mut Vec<(f32, f32, f32, u32)>, place: impl Fn((f32, f32)) -> (f32, f32), scale: f32, alpha: u32) {
            let heading = self.phase - 1.13 + self.variant as f32 * PI;
            let radius = RADIUS + 13.0 * (2.0 * self.phase + 0.5).sin();
            for j in 0..40 {
                let q = j as f32 / 40.0;
                let grain = (j as f32 * 64.7 + self.variant as f32 * 10.0).sin();
                let bend = heading - 1.73 - q * 0.84;
                let spread = (19.0 + q * 51.0) * grain;
                let r = radius + spread + 13.0 * (3.0 * self.phase - q * 7.0 + j as f32 * 0.23).sin();
                let (x, y) = place((r * bend.cos(), r * bend.sin()));
                let level = (0.08 + 0.19 * (1.0 - q).powi(2))
                    * (0.73 + 0.27 * (5.0 * self.phase + j as f32).sin());
                let color = super::mix(0x04090c, ink(self.variant, 0.66), level);
                out.push((x, y, if j % 13 == 0 { 2.0 * scale } else { scale }.max(0.6), (alpha << 24) | (color & 0xffffff)));
            }
        }
    }
}

fn button_palette(primary: bool, hovered: bool, light_surface: bool) -> (u32, u32, u32) {
    if light_surface {
        (
            if hovered { 0x2e2e2e } else { 0x141414 },
            TEXT,
            if hovered { 0x383838 } else { 0x2a2a2a },
        )
    } else if primary {
        // The koi's coat: the one action a screen really asks for.
        // L'or champagne au repos, l'or lumineux sous la souris, et un filet
        // d'or métallique qui tient le bord : la charte ne les mélange pas.
        let background = if hovered { ACCENT_LIT } else { ACCENT };
        (background, ACCENT_INK, if hovered { ACCENT } else { ACCENT_DEEP })
    } else {
        (
            if hovered { 0x333333 } else { 0x262626 },
            TEXT,
            if hovered { 0x3d3d3d } else { 0x2e2e2e },
        )
    }
}

#[cfg(test)]
mod hover_tests {
    use super::*;

    #[test]
    fn christmas_season_runs_from_december_to_epiphany() {
        assert!(festive_day(12, 1) && festive_day(12, 25) && festive_day(1, 6));
        assert!(!festive_day(1, 7) && !festive_day(11, 30) && !festive_day(6, 15));
        for i in 0..200 {
            let n = noise(i, 3);
            assert!((0.0..1.0).contains(&n));
        }
    }
    #[test]
    fn buttons_with_same_action_have_independent_hover() {
        let top = Area::new(900, 5, 180, 34);
        let hero = Area::new(300, 270, 185, 34);
        let hover = Hit {
            area: top,
            action: Action::Picker,
        };
        assert!(hit_hovered(Some(&hover), &Action::Picker, top));
        assert!(!hit_hovered(Some(&hover), &Action::Picker, hero));
        assert!(!hit_hovered(Some(&hover), &Action::Add, top));
    }

    #[test]
    fn light_card_button_remains_dark_with_visible_text_on_hover() {
        for hovered in [false, true] {
            let (bg, ink, border) = button_palette(false, hovered, true);
            assert!(bg <= 0x383838);
            assert_eq!(ink, TEXT);
            assert!(border <= 0x383838);
        }
        assert_ne!(
            button_palette(false, false, true),
            button_palette(false, true, true)
        );
    }
}

struct Ui {
    proxy: EventLoopProxy<Event>,
    requests: mpsc::Sender<String>,
    pictures: HashMap<String, Picture>,
    requested: HashSet<String>,
    logo: Option<Picture>,
    profiles: Vec<Profile>,
    active: Option<String>,
    page: Page,
    detail: String,
    stereo: bool,
    background: bool,
    audio_input: Option<u8>,
    busy: bool,
    native_capture: bool,
    sharp_camera: bool,
    vencord: bool,
    capturing: bool,
    /// A newer Allcords: version and where the update stands.
    update: Option<(String, crate::updater::Status)>,
    share_sources: Vec<crate::capture::Source>,
    share_replacing: bool,
    share_previews: HashMap<usize, Picture>,
    share_settings: bool,
    share_quality: crate::capture::Quality,
    /// Share the PC's sound with the picture (Allcords and the call excluded).
    share_audio: bool,
    share_selected: Option<usize>,
    share_scroll: i32,
    permission_kind: Option<crate::permissions::Kind>,
    permission_profile: String,
    permission_request: String,
    permission_remember: bool,
    width: i32,
    height: i32,
    scale: f64,
    rail: i32,
    popup: Popup,
    home_query: String,
    filter: DirectoryFilter,
    koi_area: Option<Area>,
    /// Le profil que le menu d'une carte vise. Vide, les actions portent sur
    /// le profil ouvert, comme avant.
    menu_profile: Option<String>,
    /// Le + de l'accueil est déployé.
    radial: bool,
    /// Le dernier appui sur une commande : sa zone, le point touché et
    /// l'instant, pour l'onde qui en part.
    press: Option<(Area, i32, i32, std::time::Instant)>,
    picker_query: String,
    edit_name: String,
    /// The proxy address being typed, and whether the last save was refused.
    edit_proxy: String,
    proxy_error: bool,
    /// Where the remote-support share is: idle, waiting for a code, live, or failed.
    support: SupportUi,
    search_focus: bool,
    select_all: bool,
    typing_surrogate: Option<u16>,
    notice: String,
    /// The notice is the Christmas greeting shown after an update.
    notice_festive: bool,
    /// The notice invites joining the Allcords Discord: a Join button beside Later.
    notice_invite: bool,
    rail_scroll: i32,
    home_scroll: i32,
    picker_scroll: i32,
    selected: usize,
    hits: Vec<Hit>,
    hover: Option<Hit>,
    last_cutout: Option<Cutout>,
    /// Popup shown by the last full repaint; while it stays open, only its area is redrawn.
    painted_popup: Popup,
    /// Profiles whose Discord view is loaded in memory.
    loaded: HashSet<String>,
    /// Unread state of loaded profiles: mention count, or 0 for unread messages.
    unread: HashMap<String, u32>,
    animations: HashMap<String, (f32, f32)>,
    animating: bool,
    /// When animations last advanced, so their speed does not depend on the frame rate.
    last_step: Option<std::time::Instant>,
    spinner: f32,
    tooltip_area: Option<Area>,
    /// Region of the loading spinner, repainted alone while nothing else animates.
    spinner_area: Option<Area>,
    /// Christmas season (1 December to 6 January): festive logo and animated banner.
    festive: bool,
    /// Clock of the festive animations (snow, lights, star).
    festive_clock: std::time::Instant,
    /// The decorated tree of the home page (Christmas season only).
    tree: Option<Picture>,
    /// Festive animation this frame: Some(true) every screen refresh (home page),
    /// Some(false) about 30 times a second (only the rail and header show).
    festive_live: Option<bool>,
    /// Where the home banner's logo floats: x, y, side and the area it is clipped to.
    festive_logo_spot: Option<(f32, f32, i32, Area)>,
}

fn label(profile: &Profile) -> String {
    profile
        .username
        .as_ref()
        .map(|username| format!("@{username}"))
        .unwrap_or_else(|| profile.name.clone())
}
fn category(profile: &Profile) -> usize {
    match profile.username.as_ref().map(String::len) {
        Some(3) => 0,
        Some(4) => 1,
        Some(5) => 2,
        Some(_) => 3,
        None => 4,
    }
}
fn alphabetical(profile: &Profile) -> Vec<u32> {
    profile
        .username
        .as_deref()
        .unwrap_or(&profile.name)
        .to_lowercase()
        .chars()
        .map(|ch| match ch {
            '_' => 0,
            '.' => 1,
            _ => u32::from(ch) + 2,
        })
        .collect()
}
const FULL_GROUPS: [&str; 5] = [
    "3 caractères",
    "4 caractères",
    "5 caractères",
    "Autres",
    "À synchroniser",
];
const SHORT_GROUPS: [&str; 5] = ["3C", "4C", "5C", "Autres", "À sync."];

impl Ui {
    fn send(&self, command: Command) {
        let _ = self.proxy.send_event(Event::Shell(command));
    }
    fn sorted(&self, query: &str) -> Vec<Profile> {
        let query = query.trim().to_lowercase();
        let mut results: Vec<_> = self
            .profiles
            .iter()
            .filter(|p| {
                label(p).to_lowercase().contains(&query) || p.name.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        results.sort_by(|a, b| {
            category(a)
                .cmp(&category(b))
                .then_with(|| alphabetical(a).cmp(&alphabetical(b)))
                .then_with(|| a.id.cmp(&b.id))
        });
        results
    }
    fn directory(&self) -> Vec<Profile> {
        let mut results = self.sorted(&self.home_query);
        results.retain(|p| self.filter.matches(
            self.loaded.contains(&p.id),
            self.unread.contains_key(&p.id),
        ));
        results
    }
    /// Le profil sur lequel portent renommage et suppression : celui que le
    /// menu d'une carte a désigné, sinon le profil ouvert.
    fn menu_target(&self) -> Option<&Profile> {
        match &self.menu_profile {
            Some(id) => self.profiles.iter().find(|p| &p.id == id),
            None => self.current(),
        }
    }
    fn current(&self) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|p| Some(&p.id) == self.active.as_ref())
    }
    fn compact(&self) -> bool {
        self.width <= 700
    }
    fn rail_icon_size(&self) -> i32 {
        if self.width <= 560 {
            34
        } else if self.width <= 900 {
            38
        } else {
            40
        }
    }
    fn show_active_in_rail(&mut self) {
        let (size, _, list_top, add) = self.rail_layout();
        let height = add.y - 15 - list_top;
        let mut row_y = 0;
        let mut last = usize::MAX;
        for profile in self.sorted("") {
            let group = category(&profile);
            if group != last {
                row_y += RAIL_GROUP;
                last = group;
            }
            if Some(&profile.id) == self.active.as_ref() {
                if row_y < self.rail_scroll {
                    self.rail_scroll = row_y;
                }
                if row_y + size > self.rail_scroll + height {
                    self.rail_scroll = (row_y + size - height).max(0);
                }
                break;
            }
            row_y += size + RAIL_GAP;
        }
    }
    fn popup_area(&self) -> Option<Area> {
        let w = (self.width - 32).min(match self.popup {
            Popup::Share if self.share_replacing => 480,
            Popup::Share => 900,
            Popup::Permission => 460,
            Popup::Picker => 580,
            _ => 520,
        });
        let h = match self.popup {
            Popup::None => return None,
            Popup::Manage => {
                let w = 280.min(self.width - 24);
                return Some(Area::new(
                    self.width - 12 - w,
                    HEADER_HEIGHT + 6,
                    w,
                    self.manage_height().min(self.height - HEADER_HEIGHT - 18),
                ));
            }
            Popup::Picker => (self.height - 34).min(540),
            Popup::Rename => 236,
            Popup::Proxy => 300,
            Popup::Menu => {
                let w = 248.min(self.width - 24);
                return Some(Area::new(self.rail + 10, HEADER_HEIGHT + 6, w, 152));
            }
            Popup::Card => 268,
            Popup::Support => {
                if matches!(self.support, SupportUi::Active(_)) {
                    330
                } else {
                    250
                }
            }
            Popup::Remove => 270,
            Popup::Notice if self.notice_festive => 300,
            Popup::Notice => 220,
            Popup::Share if self.share_replacing => (self.height - 28)
                .min(84 + 8 + self.share_sources.len().max(1) as i32 * 64 + 76)
                .max(260),
            Popup::Share => (self.height - 28).min(680),
            Popup::Permission => 240,
        };
        Some(Area::new((self.width - w) / 2, (self.height - h) / 2, w, h))
    }
    fn publish_overlay(&mut self) {
        let radius = if self.popup == Popup::None { 11.0 } else { CARD_RADIUS };
        let cutout = self.popup_area().or(self.tooltip_area).map(|area| {
            let r = area.physical(self.scale);
            Cutout::from_bounds(
                r.left,
                r.top,
                r.right,
                r.bottom,
                (f64::from(radius) * self.scale).round() as i32,
            )
        });
        if cutout != self.last_cutout {
            self.last_cutout = cutout;
            self.send(Command::Overlay { cutout });
        }
    }
    fn set_popup(&mut self, popup: Popup) {
        if self.popup != popup {
            self.hover = None;
        }
        if self.popup == Popup::Share && popup != Popup::Share {
            self.share_previews.clear();
            self.share_sources.clear();
        }
        if popup == Popup::None {
            self.menu_profile = None;
        }
        if popup != Popup::None && popup != self.popup {
            // Elle apparaît en fondu au lieu de surgir d'un coup.
            self.animations.insert("popup:open".to_owned(), (0.0, 1.0));
        }
        self.popup = popup;
        self.search_focus = matches!(popup, Popup::Picker | Popup::Rename | Popup::Proxy);
        self.select_all = matches!(popup, Popup::Rename | Popup::Proxy);
        if popup == Popup::Picker {
            self.picker_query.clear();
            self.picker_scroll = 0;
            self.animations.remove("scroll:picker");
            self.selected = self
                .sorted("")
                .iter()
                .position(|p| Some(&p.id) == self.active.as_ref())
                .unwrap_or(0);
        }
        if popup == Popup::Rename {
            self.edit_name = self.menu_target().map(|p| p.name.clone()).unwrap_or_default();
        }
        if popup == Popup::Proxy {
            self.edit_proxy = crate::network::address();
            self.proxy_error = false;
        }
        if popup != Popup::None {
            self.tooltip_area = None;
        }
        self.publish_overlay();
    }
    fn dismiss_popup(&mut self) {
        if self.popup == Popup::Share {
            self.send(Command::CancelNativeCapture);
        }
        if self.popup == Popup::Permission {
            self.send(Command::PermissionDecision {
                request: self.permission_request.clone(),
                allow: false,
                remember: false,
            });
        }
        self.set_popup(Popup::None);
    }
    fn activate(&mut self, action: Action) {
        if self.busy && action != Action::Cancel {
            return;
        }
        match action {
            Action::Language(english) => crate::lang::set(english),
            Action::Proxy => self.set_popup(Popup::Proxy),
            Action::Support => self.set_popup(Popup::Support),
            Action::SupportStart => {
                if matches!(self.support, SupportUi::Idle | SupportUi::Failed(_)) {
                    self.support = SupportUi::Starting;
                    self.send(Command::StartSupport);
                }
            }
            Action::SupportStop => {
                self.support = SupportUi::Idle;
                self.send(Command::StopSupport);
            }
            Action::Credit(index) => self.send(Command::OpenCredit { index }),
            Action::Sponsor => self.send(Command::OpenSponsor),
            Action::JoinDiscord => {
                self.send(Command::JoinDiscord);
                self.set_popup(Popup::None);
            }
            Action::Picker => self.set_popup(Popup::Picker),
            Action::Manage => {
                if self.popup == Popup::Manage {
                    self.set_popup(Popup::None)
                } else {
                    self.set_popup(Popup::Manage);
                    if self.stereo {
                        self.send(Command::InspectAudio);
                    }
                }
            }
            Action::Menu => self.set_popup(if self.popup == Popup::Menu {
                Popup::None
            } else {
                Popup::Menu
            }),
            Action::Radial => self.radial = !self.radial,
            Action::CardMenu(id) => {
                self.menu_profile = Some(id.clone());
                self.set_popup(Popup::Card);
            }
            Action::Rename => self.set_popup(Popup::Rename),
            Action::Remove => self.set_popup(Popup::Remove),
            Action::Cancel => self.dismiss_popup(),
            Action::PermissionRemember => self.permission_remember = !self.permission_remember,
            Action::PermissionAllow | Action::PermissionDeny => {
                self.send(Command::PermissionDecision {
                    request: self.permission_request.clone(),
                    allow: action == Action::PermissionAllow,
                    remember: self.permission_remember,
                });
                self.set_popup(Popup::None);
            }
            Action::NativeCapture => self.send(Command::SetNativeCapture {
                enabled: !self.native_capture,
            }),
            Action::SharpCamera => self.send(Command::SetSharpCamera {
                enabled: !self.sharp_camera,
            }),
            Action::CaptureSource(index) => {
                self.share_selected = Some(index);
                self.activate(Action::CaptureStart);
            }
            Action::CaptureSettings => {
                self.share_settings = !self.share_settings;
                self.share_scroll = 0;
            }
            Action::CaptureResolution(height) => self.share_quality.height = height,
            Action::CaptureFps(fps) => self.share_quality.fps = fps,
            Action::CapturePreset(preset) => {
                self.share_quality = match preset {
                    1 => crate::capture::Quality {
                        height: 720,
                        fps: 60,
                    },
                    2 => crate::capture::Quality {
                        height: 1080,
                        fps: 15,
                    },
                    3 => crate::capture::Quality {
                        height: 1080,
                        fps: 60,
                    },
                    _ => crate::capture::Quality::default(),
                };
            }
            Action::CaptureStart => {
                if let Some(source) = self
                    .share_selected
                    .and_then(|i| self.share_sources.get(i))
                    .cloned()
                {
                    self.set_popup(Popup::None);
                    self.send(Command::StartNativeCapture {
                        source,
                        quality: self.share_quality,
                        audio: self.share_audio,
                    });
                }
            }
            Action::CaptureAudio => self.share_audio = !self.share_audio,
            Action::CaptureStop => {
                if self.popup == Popup::Share {
                    self.send(Command::CancelNativeCapture);
                }
                self.set_popup(Popup::None);
                self.send(Command::StopNativeCapture);
            }
            Action::ResetDirectory => {
                self.home_query.clear();
                self.filter = DirectoryFilter::All;
                self.home_scroll = 0;
            }
            Action::Filter(filter) => {
                self.filter = filter;
                self.home_scroll = 0;
            }
            Action::Search => self.search_focus = true,
            Action::Stereo => self.send(Command::SetStereo {
                enabled: !self.stereo,
            }),
            Action::Vencord => {
                self.set_popup(Popup::None);
                self.send(Command::SetVencord {
                    enabled: !self.vencord,
                });
            }
            Action::ChooseBackground => {
                self.set_popup(Popup::None);
                self.send(Command::ChooseBackground);
            }
            Action::ClearBackground => {
                self.set_popup(Popup::None);
                self.send(Command::ClearBackground);
            }
            Action::Home => {
                self.set_popup(Popup::None);
                self.send(Command::Home)
            }
            Action::Add => {
                self.set_popup(Popup::None);
                self.send(Command::Add)
            }
            Action::Open(id) => {
                self.set_popup(Popup::None);
                self.send(Command::Open { id })
            }
            Action::Reload => self.send(Command::Reload),
            Action::Update => self.send(Command::Update),
            Action::Close => {
                self.set_popup(Popup::None);
                self.send(Command::CloseProfile)
            }
            Action::Confirm => {
                let id = self.menu_target().map(|p| p.id.clone());
                match self.popup {
                    Popup::Permission => {}
                    Popup::Share => self.activate(Action::CaptureStart),
                    Popup::Picker => {
                        if let Some(p) = self.sorted(&self.picker_query).get(self.selected) {
                            self.activate(Action::Open(p.id.clone()));
                        }
                    }
                    Popup::Rename => {
                        if let Some(id) = id {
                            let name = self.edit_name.trim().to_owned();
                            if !name.is_empty() {
                                self.set_popup(Popup::None);
                                self.send(Command::Rename { id, name });
                            }
                        }
                    }
                    Popup::Remove => {
                        if let Some(id) = id {
                            self.set_popup(Popup::None);
                            self.send(Command::Remove { id });
                        }
                    }
                    Popup::Proxy => {
                        let address = self.edit_proxy.trim().to_owned();
                        if crate::network::set(&address) {
                            // The engine reads its arguments once, when it starts.
                            self.notice = crate::lang::pick(
                                if address.is_empty() {
                                    "Proxy retiré. Redémarrez Allcords pour que les comptes se reconnectent en direct."
                                } else {
                                    "Proxy enregistré. Redémarrez Allcords pour que les comptes passent par cette adresse."
                                },
                                if address.is_empty() {
                                    "Proxy removed. Restart Allcords for the accounts to connect directly again."
                                } else {
                                    "Proxy saved. Restart Allcords for the accounts to go through that address."
                                },
                            )
                            .to_owned();
                            self.notice_festive = false;
                            self.notice_invite = false;
                            self.set_popup(Popup::Notice);
                        } else {
                            self.proxy_error = true;
                        }
                    }
                    _ => self.set_popup(Popup::None),
                }
            }
        }
    }
    /// Eases a value toward `target`; a timer keeps repainting until every value settles.
    fn animate(&mut self, key: &str, target: f32) -> f32 {
        // Drawn again at every frame: the key is only copied the first time, not
        // allocated for each element of each image.
        let entry = if self.animations.contains_key(key) {
            self.animations.get_mut(key).expect("just found")
        } else {
            self.animations
                .entry(key.to_owned())
                .or_insert((target, target))
        };
        entry.1 = target;
        if (entry.0 - target).abs() > 0.002 {
            self.animating = true;
        }
        entry.0
    }
    /// Advances every animation; returns whether any value other than the spinner moved.
    fn step_animations(&mut self) -> bool {
        let now = std::time::Instant::now();
        // Frames are ~16 ms apart; after a pause, restart from one frame's worth.
        let frames = self
            .last_step
            .map(|last| (now - last).as_secs_f32() * 60.0)
            .filter(|frames| *frames <= 3.0)
            .unwrap_or(1.0);
        self.last_step = Some(now);
        let ease = 1.0 - 0.68f32.powf(frames);
        let mut moved = false;
        for (value, target) in self.animations.values_mut() {
            moved |= *value != *target;
            let next = *value + (*target - *value) * ease;
            *value = if (*target - next).abs() < 0.01 {
                *target
            } else {
                next
            };
        }
        self.spinner = (self.spinner + 14.0 * frames) % 360.0;
        moved
    }
    /// Displayed scroll offset, easing toward the target kept in the `*_scroll` fields.
    fn smooth(&mut self, key: &str, target: i32) -> i32 {
        self.animate(key, target as f32).round() as i32
    }
    /// Thin overlay scrollbar shown when `content` is taller than `view`.
    fn scrollbar(&self, c: &Canvas, view: Area, content: i32, offset: i32, x: i32) {
        if content <= view.h || view.h <= 0 {
            return;
        }
        let h = (view.h * view.h / content).max(28);
        let y = view.y + ((view.h - h) as f32 * offset as f32 / (content - view.h) as f32).round() as i32;
        c.fill_round(Area::new(x, y, 4, h), 0x3a3a3a, 2.0);
    }
    fn hovered(&self, action: &Action, area: Area) -> bool {
        hit_hovered(self.hover.as_ref(), action, area)
    }
    fn disabled(&self, action: &Action) -> bool {
        self.busy || (*action == Action::Add && self.profiles.len() >= crate::profiles::LIMIT)
    }
    fn button(&mut self, c: &Canvas, area: Area, text: &str, action: Action, primary: bool) {
        self.styled_button(
            c,
            area,
            None,
            text,
            action,
            if primary { Style::Primary } else { Style::Secondary },
        );
    }
    fn styled_button(
        &mut self,
        c: &Canvas,
        area: Area,
        icon: Option<Icon>,
        text: &str,
        action: Action,
        style: Style,
    ) {
        let disabled = self.disabled(&action);
        let hovered = self.hovered(&action, area) && !disabled;
        // Hover fades in and out instead of switching colour in one frame.
        let t = self.animate(
            &format!("btn:{text}:{}x{}", area.w, area.h),
            if hovered { 1.0 } else { 0.0 },
        );
        let ink = match style {
            _ if disabled => {
                c.fill_round(area, 0x1f1f1f, RADIUS);
                FAINT
            }
            Style::Ghost => {
                if t > 0.01 {
                    c.fill_round(area, mix(0x181818, 0x262626, t), RADIUS);
                }
                mix(SOFT, TEXT, t)
            }
            Style::Primary => {
                // La capsule du kit : un filet d'or au repos, l'or plein quand
                // la souris arrive. L'or se pose par-dessus ce qu'il y a
                // derrière, donc le bandeau et les carpes restent visibles.
                let radius = area.h as f32 / 2.0;
                let alpha = (t * 255.0) as u32;
                if alpha > 2 {
                    c.fill_round(area, (alpha << 24) | ACCENT, radius);
                }
                c.outline(area, mix(ACCENT_DEEP, ACCENT_LIT, t), radius);
                if t > 0.02 && t < 0.98 {
                    // Un reflet traverse la capsule pendant qu'elle se remplit.
                    let saved = c.clip(area);
                    let band = area.h as f32 * 0.9;
                    let cx = area.x as f32 - band + t * (area.w as f32 + band * 2.0);
                    let sheen = ((t * std::f32::consts::PI).sin() * 104.0) as u32;
                    if sheen > 0 {
                        let (top, bottom) = (area.y as f32 - 2.0, area.bottom() as f32 + 2.0);
                        let lean = area.h as f32 * 0.45;
                        c.polygon(
                            &[
                                (cx + lean, top),
                                (cx + lean + band, top),
                                (cx + band, bottom),
                                (cx, bottom),
                            ],
                            (sheen << 24) | 0xffffff,
                        );
                    }
                    c.restore(saved);
                }
                mix(ACCENT, 0x110f09, t)
            }
            _ => {
                let light = style == Style::OnLight;
                let primary = false;
                let (b0, ink, e0) = button_palette(primary, false, light);
                let (b1, _, e1) = button_palette(primary, true, light);
                c.round(area, mix(b0, b1, t), mix(e0, e1, t), RADIUS as i32);
                ink
            }
        };
        let size = if area.h >= 36 { 15 } else { 14 };
        let text_w = c.measure(text, size, Weight::Semibold);
        let icon_side = if area.h >= 36 { 18 } else { 16 };
        let total = text_w + icon.map_or(0, |_| icon_side + 8);
        let mut x = area.x + ((area.w - total) / 2).max(8);
        if let Some(icon) = icon {
            // Sur « Ajouter un profil », l'icône part vers la droite au survol.
            let slide = if action == Action::Add {
                motion::sample(t, area.w as f32, area.h as f32, 0.0).arrow_x.round() as i32
            } else {
                0
            };
            c.icon(
                Area::new(x + slide, area.y + (area.h - icon_side) / 2, icon_side, icon_side),
                icon,
                ink,
            );
            x += icon_side + 8;
        }
        let label = Area::new(x, area.y, area.right() - x - 6, area.h);
        if style == Style::Primary && !disabled {
            // Le libellé sort par le haut pendant que le même revient par le
            // bas : une seule ligne est lisible à la fois, le reste est coupé.
            let saved = c.clip(area);
            for dy in motion::sample(t, area.w as f32, area.h as f32, 0.0).label_y {
                let mut line = label;
                line.y += dy.round() as i32;
                c.write(line, text, size, ink, Weight::Semibold, Align::Left, false);
            }
            c.restore(saved);
        } else {
            c.write(label, text, size, ink, Weight::Semibold, Align::Left, false);
        }
        if !disabled {
            self.hits.push(Hit { area, action });
        }
    }
    /// Header button for a new version, like Discord's: one click updates.
    /// Returns the x where the rest of the header must stop.
    fn update_button(
        &mut self,
        c: &Canvas,
        right: i32,
        version: &str,
        status: &crate::updater::Status,
    ) -> i32 {
        use crate::updater::Status;
        let (text, clickable) = match status {
            Status::Available => (
                format!("Update · {version}"),
                true,
            ),
            Status::Downloading(percent) => (
                format!("Downloading {percent}%"),
                false,
            ),
            Status::Ready => ("Restarting…".to_owned(), false),
            Status::Failed => ("Retry update".to_owned(), true),
        };
        let w = c.measure(&text, 13, Weight::Semibold) + 46;
        let area = Area::new(right - w, (HEADER_HEIGHT - 30) / 2, w, 30);
        let hovered = clickable && self.hovered(&Action::Update, area);
        let ink = if clickable {
            c.fill_round(area, if hovered { 0xffffff } else { TEXT }, 8.0);
            INK
        } else {
            c.round(area, 0x161616, 0x333333, 8);
            if let Status::Downloading(percent) = status {
                let done = (area.w - 16) * i32::from(*percent) / 100;
                c.fill(Area::new(area.x + 8, area.bottom() - 4, area.w - 16, 2), 0x2e2e2e);
                c.fill(Area::new(area.x + 8, area.bottom() - 4, done, 2), TEXT);
            }
            TEXT
        };
        c.icon(Area::new(area.x + 11, area.y + 7, 16, 16), Icon::Download, ink);
        c.write(
            Area::new(area.x + 34, area.y, area.w - 40, area.h),
            &text,
            13,
            ink,
            Weight::Semibold,
            Align::Left,
            false,
        );
        if clickable {
            self.hits.push(Hit { area, action: Action::Update });
        }
        area.x - 10
    }
    fn icon_button(&mut self, c: &Canvas, area: Area, icon: Icon, action: Action, active: bool) {
        let disabled = self.disabled(&action);
        let hovered = self.hovered(&action, area) && !disabled;
        let t = self.animate(
            &format!("icon:{}:{}", area.x, area.y),
            if active { 2.0 } else if hovered { 1.0 } else { 0.0 },
        );
        if t > 0.01 {
            // Fades from the surface behind it: the header, or a dialog.
            let under = if area.bottom() <= HEADER_HEIGHT { BG } else { 0x1b1b1b };
            let fill = if t <= 1.0 { mix(under, 0x232323, t) } else { mix(0x232323, 0x2c2c2c, t - 1.0) };
            c.fill_round(area, fill, RADIUS);
        }
        let ink = if disabled { FAINT } else { mix(0xa6a6a6, TEXT, t.min(1.0)) };
        c.icon(area, icon, ink);
        if !disabled {
            self.hits.push(Hit { area, action });
        }
    }
    fn toggle(&self, c: &Canvas, area: Area, on: f32) {
        // La piste : le gris des bordures éteinte, l'or champagne allumée, et
        // dans les deux cas un filet qui tient le bord — en or métallique quand
        // c'est allumé, pour que l'aplat ne flotte pas.
        c.round(
            area,
            mix(BORDER, ACCENT, on),
            mix(0x3a3a3a, ACCENT_DEEP, on),
            (area.h / 2) as i32,
        );
        let knob = area.h - 6;
        let travel = area.w - knob - 6;
        // La pastille s'étire en chemin et reprend sa forme en arrivant : c'est
        // ce qui fait qu'un interrupteur paraît souple au lieu de sauter d'un
        // bord à l'autre.
        let stretch = ((on * std::f32::consts::PI).sin() * knob as f32 * 0.34).round() as i32;
        let low = area.x + 3;
        let high = (area.right() - 3 - knob - stretch).max(low);
        let _ = travel;
        let knob_x = motion::sample(on, area.w as f32, area.h as f32, 0.0).knob_x;
        let x = (area.x + knob_x.round() as i32 - stretch / 2).clamp(low, high);
        c.fill_round(
            Area::new(x, area.y + 3, knob + stretch, knob),
            mix(0xb5b5b5, INK, on),
            knob as f32 / 2.0,
        );
    }
    fn initial(profile: &Profile) -> String {
        profile
            .username
            .as_deref()
            .unwrap_or(&profile.name)
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string()
    }
    /// A profile picture with Discord-like shapes: `radius` morphs circle → squircle, and
    /// `highlight` lightens the placeholder of profiles without a picture.
    fn avatar_shape(&self, c: &Canvas, area: Area, profile: &Profile, radius: f32, highlight: f32) {
        if let Some(picture) = profile
            .avatar
            .as_ref()
            .and_then(|url| self.pictures.get(url))
        {
            c.fill_round(area, 0x1e1e1e, radius);
            c.image(area, picture, radius);
        } else {
            c.fill_round(area, mix(0x262626, TEXT, highlight), radius);
            c.text(
                area,
                &Self::initial(profile),
                (area.h * 2 / 5).clamp(11, 20),
                mix(0xe6e6e6, INK, highlight),
                true,
                true,
            );
        }
    }
    fn avatar(&self, c: &Canvas, area: Area, profile: &Profile, ring: u32) {
        self.avatar_shape(c, area, profile, area.w as f32 / 2.0, 0.0);
        self.status(c, area, profile, ring);
    }
    /// Discord-style presence dot: shown when the profile's session is loaded in memory.
    fn status(&self, c: &Canvas, area: Area, profile: &Profile, ring: u32) {
        if !self.loaded.contains(&profile.id) {
            return;
        }
        if let Some(&count) = self.unread.get(&profile.id).filter(|count| **count > 0) {
            // Mention badge, like Discord's, in the monochrome palette.
            let text = if count > 99 {
                "99+".to_owned()
            } else {
                count.to_string()
            };
            let h = (area.h * 2 / 5).clamp(14, 18);
            let w = (h + (text.len() as i32 - 1) * h / 2).max(h);
            let badge = Area::new(area.right() - w + 3, area.bottom() - h + 3, w, h);
            c.fill_round(
                Area::new(badge.x - 3, badge.y - 3, badge.w + 6, badge.h + 6),
                ring,
                (badge.h + 6) as f32 / 2.0,
            );
            c.fill_round(badge, ACCENT, badge.h as f32 / 2.0);
            c.write(badge, &text, (h * 3 / 4).max(10), INK, Weight::Bold, Align::Center, false);
            return;
        }
        let d = (area.w / 4).clamp(7, 11);
        let dot = Area::new(area.right() - d + 1, area.bottom() - d + 1, d, d);
        c.circle(Area::new(dot.x - 2, dot.y - 2, d + 4, d + 4), ring);
        c.circle(dot, ACCENT);
    }
    fn rail_layout(&self) -> (i32, Area, i32, Area) {
        let size = self.rail_icon_size();
        let home = Area::new((self.rail - size) / 2, 8, size, size);
        let add = Area::new((self.rail - size) / 2, self.height - size - 10, size, size);
        (size, home, home.bottom() + 18, add)
    }
    fn rail(&mut self, c: &Canvas) {
        c.fill(Area::new(0, 0, self.rail, self.height), RAIL_BG);
        // Crisp hairline separating the rail from the content area.
        c.fill(Area::new(self.rail - 1, 0, 1, self.height), 0x151515);
        let (size, home, list_top, add) = self.rail_layout();
        let rail_mid = self.rail / 2;
        let separator = |c: &Canvas, y: i32| {
            let w = size * 2 / 3;
            c.fill_round(Area::new(rail_mid - w / 2, y, w, 2), 0x262626, 1.0);
        };
        // Home: the logo; becomes a squircle when hovered or when the home page is open.
        let home_on = self.page == Page::Home && self.active.is_none();
        let home_hover = self.hovered(&Action::Home, home);
        let t = self.animate("rail:home", if home_on || home_hover { 1.0 } else { 0.0 });
        let pill = self.animate(
            "pill:home",
            if home_on {
                1.0
            } else if home_hover {
                0.5
            } else {
                0.0
            },
        );
        self.pill(c, home, pill, false);
        // Rounded square, always: the rail reads as a row of tiles, not of bubbles.
        let radius = size as f32 * 0.32;
        if let Some(logo) = &self.logo {
            c.image(home, logo, radius);
        } else {
            c.fill_round(home, mix(0x262626, TEXT, t), radius);
            c.text(home, "A", 18, mix(TEXT, INK, t), true, true);
        }
        self.hits.push(Hit {
            area: home,
            action: Action::Home,
        });
        separator(c, home.bottom() + 9);
        separator(c, add.y - 11);
        let list = Area::new(0, list_top, self.rail, add.y - 15 - list_top);
        let profiles = self.sorted("");
        let groups = profiles.iter().map(category).collect::<HashSet<_>>().len() as i32;
        let total = profiles.len() as i32 * (size + RAIL_GAP) + groups * RAIL_GROUP;
        self.rail_scroll = self.rail_scroll.clamp(0, (total - list.h).max(0));
        let shown = self.smooth("scroll:rail", self.rail_scroll);
        let saved = c.clip(list);
        let mut y = list.y - shown;
        let mut previous = usize::MAX;
        for profile in profiles {
            let group = category(&profile);
            if group != previous {
                c.text(
                    Area::new(0, y, self.rail, RAIL_GROUP - 4),
                    SHORT_GROUPS[group],
                    10,
                    FAINT,
                    true,
                    true,
                );
                y += RAIL_GROUP;
                previous = group;
            }
            let area = Area::new((self.rail - size) / 2, y, size, size);
            y += size + RAIL_GAP;
            let visible = area.intersection(list);
            let action = Action::Open(profile.id.clone());
            let active = self.active.as_ref() == Some(&profile.id);
            let hovered = visible.h > 0 && self.hovered(&action, visible);
            let t = self.animate(
                &format!("rail:{}", profile.id),
                if active || hovered { 1.0 } else { 0.0 },
            );
            let pill = self.animate(
                &format!("pill:{}", profile.id),
                if active {
                    1.0
                } else if hovered {
                    0.55
                } else {
                    0.0
                },
            );
            if visible.h <= 0 {
                continue;
            }
            let unread = !active && self.unread.contains_key(&profile.id);
            self.pill(c, area, pill, unread);
            let radius = size as f32 * 0.32;
            let draw = |c: &Canvas| {
                self.avatar_shape(c, area, &profile, radius, t);
                self.status(c, area, &profile, RAIL_BG);
            };
            if t <= 0.001 {
                // A still avatar is drawn once, then copied while the page scrolls.
                let picture = profile.avatar.as_ref().is_some_and(|url| self.pictures.contains_key(url));
                let key = hash_of(&(
                    "rail",
                    &profile.id,
                    &profile.avatar,
                    picture,
                    Self::initial(&profile),
                    self.loaded.contains(&profile.id),
                    self.unread.get(&profile.id),
                    size,
                ));
                c.cached(key, area, 4, draw);
            } else {
                draw(c);
            }
            self.hits.push(Hit {
                area: visible,
                action,
            });
        }
        c.restore(saved);
        self.scrollbar(c, list, total, shown, self.rail - 5);
        // Add: a quiet circle that lights up like Discord's "Add a server".
        let can_add = !self.disabled(&Action::Add);
        let add_hover = can_add && self.hovered(&Action::Add, add);
        let t = self.animate("rail:add", if add_hover { 1.0 } else { 0.0 });
        let radius = size as f32 * 0.32;
        c.fill_round(add, mix(0x262116, ACCENT, t), radius);
        c.icon(
            add,
            Icon::Plus,
            if can_add {
                mix(ACCENT, INK, t)
            } else {
                FAINT
            },
        );
        self.hits.push(Hit {
            area: add,
            action: Action::Add,
        });
    }
    /// Marker behind a rail tile: a lighter rounded block that grows in as the item
    /// is hovered and stays for the open one. Unread keeps its own mark on the edge,
    /// so it never gets mixed up with the block fading in.
    fn pill(&self, c: &Canvas, item: Area, amount: f32, unread: bool) {
        if amount > 0.01 {
            let grow = amount.min(1.0);
            let pad = (5.0 * grow).round() as i32;
            let block = Area::new(item.x - pad, item.y - pad, item.w + pad * 2, item.h + pad * 2);
            c.fill_round(block, mix(RAIL_BG, BORDER, grow), block.h as f32 * 0.34);
            // Le filet doré ne marque que la page ouverte : le survol s'arrête
            // à la moitié, et ne l'allume donc pas.
            let active = ((grow - 0.5) * 2.0).clamp(0.0, 1.0);
            let h = (block.h as f32 * 0.52 * active).round() as i32;
            if h > 2 {
                c.fill_round(Area::new(-2, block.y + (block.h - h) / 2, 5, h), ACCENT, 2.5);
            }
        }
        if unread {
            let h = 8;
            c.fill_round(Area::new(-3, item.y + (item.h - h) / 2, 6, h), ACCENT, 3.0);
        }
    }
    /// Names the hovered rail item in a bubble beside the rail.
    fn tooltip(&mut self, c: &Canvas) {
        self.tooltip_area = None;
        if self.popup != Popup::None {
            return;
        }
        let Some(hit) = self
            .hover
            .clone()
            .filter(|hit| hit.area.x < self.rail || hit.action == Action::Manage)
        else {
            return;
        };
        let text = match &hit.action {
            Action::Manage => crate::lang::pick("Réglages du profil", "Profile settings").to_owned(),
            Action::Home => "Accueil".to_owned(),
            Action::Add if self.profiles.len() >= crate::profiles::LIMIT => {
                "Limite de 30 profils atteinte".to_owned()
            }
            Action::Add => "Ajouter un profil".to_owned(),
            Action::Open(id) => match self.profiles.iter().find(|p| &p.id == id) {
                Some(profile) => label(profile),
                None => return,
            },
            _ => return,
        };
        if hit.area.x >= self.rail {
            // L'infobulle du kit : une pastille d'or sous la commande, texte
            // sombre. Elle se cale dans la fenêtre si le bouton est au bord.
            let w = c.measure(&text, 13, Weight::Semibold) + 24;
            let x = (hit.area.x + hit.area.w / 2 - w / 2)
                .min(self.width - w - 10)
                .max(self.rail + 10);
            let area = Area::new(x, hit.area.bottom() + 8, w, 28);
            c.fill_round(area, ACCENT, 14.0);
            c.write(
                Area::new(area.x + 12, area.y, area.w - 20, area.h),
                &text,
                13,
                0x110f09,
                Weight::Semibold,
                Align::Left,
                false,
            );
            self.tooltip_area = Some(area);
            return;
        }
        let size = self.rail_icon_size();
        let center = if hit.area.h < size && hit.area.y <= self.rail_layout().2 {
            hit.area.bottom() - size / 2
        } else if hit.area.h < size {
            hit.area.y + size / 2
        } else {
            hit.area.y + hit.area.h / 2
        };
        let w = (c.measure(&text, 15, Weight::Semibold) + 24).min(self.width - self.rail - 20);
        let area = Area::new(self.rail + 10, center - 18, w, 36);
        c.fill_round(area, 0x1a1a1a, 11.0);
        c.outline(area, 0x282828, 11.0);
        c.write(
            Area::new(area.x + 12, area.y, area.w - 20, area.h),
            &text,
            15,
            TEXT,
            Weight::Semibold,
            Align::Left,
            false,
        );
        self.tooltip_area = Some(area);
    }
    /// Le + de l'accueil : fermé c'est une croix nette, ouvert il pivote d'un
    /// huitième de tour et quelques profils s'écartent autour de lui. Le
    /// sélecteur reste le seul chemin vers les trente.
    fn radial_shortcuts(&mut self, c: &Canvas, plus: Area, view: Area) {
        let t = self.animate("home:radial", if self.radial { 1.0 } else { 0.0 });
        let m = motion::sample(t, plus.w as f32, plus.h as f32, 0.0);
        if t > 0.004 {
            // Les profils d'abord, pour que le + reste au-dessus d'eux.
            let mut picks: Vec<Profile> = self
                .profiles
                .iter()
                .filter(|p| self.loaded.contains(&p.id))
                .cloned()
                .collect();
            for profile in &self.profiles {
                if picks.len() >= 4 {
                    break;
                }
                if !picks.iter().any(|q| q.id == profile.id) {
                    picks.push(profile.clone());
                }
            }
            picks.truncate(4);
            let side = 36;
            for (profile, (dx, dy)) in picks.into_iter().zip(m.shortcuts) {
                let x = plus.x + plus.w / 2 - side / 2 + dx.round() as i32;
                let y = plus.y + plus.h / 2 - side / 2 + dy.round() as i32;
                // Les boutons restent dans la page, jamais sous un bord.
                let spot = Area::new(
                    x.clamp(view.x + 4, view.right() - side - 4),
                    y.clamp(view.y + 4, view.bottom() - side - 4),
                    side,
                    side,
                );
                let action = Action::Open(profile.id.clone());
                let hovered = self.hovered(&action, spot);
                c.circle(spot, if hovered { ACCENT } else { 0x292720 });
                self.avatar(c, spot.inset(3), &profile, 0x292720);
                c.outline(
                    spot,
                    mix(ACCENT_DEEP, ACCENT_LIT, if hovered { 1.0 } else { t }),
                    spot.h as f32 / 2.0,
                );
                if t > 0.5 {
                    self.hits.push(Hit { area: spot, action });
                }
            }
        }
        let hovered = self.hovered(&Action::Radial, plus);
        c.circle(plus, if hovered || self.radial { ACCENT } else { 0x1b1b1b });
        c.outline(plus, mix(ACCENT_DEEP, ACCENT_LIT, t), plus.h as f32 / 2.0);
        let ink = if hovered || self.radial { 0xff141414 } else { 0xff000000 | ACCENT };
        let turn = (45.0 * t).to_radians();
        let (cx, cy) = (
            plus.x as f32 + plus.w as f32 / 2.0,
            plus.y as f32 + plus.h as f32 / 2.0,
        );
        for extra in [0.0, std::f32::consts::FRAC_PI_2] {
            let (sin, cos) = (turn + extra).sin_cos();
            let (half, thick) = (9.0, 1.2);
            c.polygon(
                &[
                    (cx - half * cos + thick * sin, cy - half * sin - thick * cos),
                    (cx + half * cos + thick * sin, cy + half * sin - thick * cos),
                    (cx + half * cos - thick * sin, cy + half * sin + thick * cos),
                    (cx - half * cos - thick * sin, cy - half * sin + thick * cos),
                ],
                ink,
            );
        }
        self.hits.push(Hit {
            area: plus,
            action: Action::Radial,
        });
    }
    /// Les trois traits de la fenêtre étroite, qui se croisent quand le menu
    /// est ouvert : le trait du milieu s'efface pendant que les deux autres
    /// pivotent et se rejoignent.
    fn burger_button(&mut self, c: &Canvas, area: Area) {
        let open = self.popup == Popup::Menu;
        let hovered = self.hovered(&Action::Menu, area);
        let t = self.animate("header:menu", if open { 1.0 } else { 0.0 });
        if open || hovered {
            c.fill_round(area, 0x232323, RADIUS);
        }
        let ink = mix(0xa6a6a6, ACCENT, t.max(if hovered { 0.5 } else { 0.0 }));
        let m = motion::sample(t, area.w as f32, area.h as f32, 0.0);
        let turn = m.menu_deg.to_radians();
        let (cx, cy) = (
            area.x as f32 + area.w as f32 / 2.0,
            area.y as f32 + area.h as f32 / 2.0,
        );
        let half = 9.0;
        let bar = |c: &Canvas, dy: f32, angle: f32, color: u32| {
            let (sin, cos) = angle.sin_cos();
            let (bx, by) = (cx, cy + dy);
            let thick = 1.1;
            c.polygon(
                &[
                    (bx - half * cos + thick * sin, by - half * sin - thick * cos),
                    (bx + half * cos + thick * sin, by + half * sin - thick * cos),
                    (bx + half * cos - thick * sin, by + half * sin + thick * cos),
                    (bx - half * cos - thick * sin, by - half * sin + thick * cos),
                ],
                color,
            );
        };
        let solid = 0xff000000 | ink;
        bar(c, -6.0 + m.menu_shift * 0.667, turn, solid);
        bar(c, 6.0 - m.menu_shift * 0.667, -turn, solid);
        let fade = (255.0 * m.middle_alpha) as u32;
        if fade > 0 {
            bar(c, 0.0, 0.0, (fade << 24) | ink);
        }
        self.hits.push(Hit {
            area,
            action: Action::Menu,
        });
    }
    /// La commande de réglages du kit : trois traits et leurs curseurs, qui
    /// glissent d'un bord à l'autre au survol. Elle ouvre le menu du profil.
    fn settings_button(&mut self, c: &Canvas, area: Area) {
        let open = self.popup == Popup::Manage;
        let hovered = self.hovered(&Action::Manage, area);
        let t = self.animate("header:settings", if open || hovered { 1.0 } else { 0.0 });
        if t > 0.01 {
            c.fill_round(area, mix(BG, 0x232323, t), RADIUS);
        }
        let ink = mix(0xa6a6a6, ACCENT, t);
        let scale = area.w as f32 / 46.0;
        let line_w = (34.0 * scale).round().max(12.0) as i32;
        let x0 = area.x + (area.w - line_w) / 2;
        let gap = (9.0 * scale).round().max(4.0) as i32;
        let dot = (7.0 * scale).round().max(3.0) as i32;
        let motion = motion::sample(t, area.w as f32, area.h as f32, 0.0);
        for (i, slide) in motion.sliders_x.iter().enumerate() {
            let ly = area.y + area.h / 2 - gap + gap * i as i32;
            c.fill_round(Area::new(x0, ly, line_w, 2), ink, 1.0);
            let cx = x0 + ((slide / 34.0) * line_w as f32).round() as i32 - dot / 2;
            let cx = cx.clamp(x0 - dot / 2, x0 + line_w - dot / 2);
            c.fill_round(Area::new(cx, ly - dot / 2 + 1, dot, dot), ink, dot as f32 / 2.0);
        }
        self.hits.push(Hit {
            area,
            action: Action::Manage,
        });
    }
    fn header(&mut self, c: &Canvas) {
        let bar = Area::new(self.rail, 0, self.width - self.rail, HEADER_HEIGHT);
        c.fill(bar, BG);
        c.fill(Area::new(bar.x, HEADER_HEIGHT - 1, bar.w, 1), 0x1f1f1f);
        let small = self.compact();
        let y = (HEADER_HEIGHT - 32) / 2;
        let mut right = self.width - 12;
        let mut find = None;
        if small {
            // La loupe du kit : au repos une pastille, puis elle s'étend vers
            // la gauche et montre ce qu'elle cherche. Le raccourci, les flèches
            // et Échap ne changent pas : seule la forme bouge.
            let open = self.popup == Popup::Picker;
            let probe = Area::new(right - 46, y, 46, 32);
            let on = open || self.hovered(&Action::Picker, probe);
            let t = self.animate("header:find", if on { 1.0 } else { 0.0 });
            let room = ((right - self.rail - 150) as f32).max(46.0);
            let w = motion::sample(t, 46.0, 32.0, room).search_width.round() as i32;
            let field = Area::new(right - w, y, w, 32);
            self.hits.push(Hit {
                area: field,
                action: Action::Picker,
            });
            // Elle se dessine en dernier, par-dessus le titre : sinon le titre
            // se redisposerait à chaque survol, et sauterait.
            find = Some((field, t));
            right -= 52;
        } else {
            // A quick-switcher field in the spirit of Discord's search box.
            let w = ((self.width - self.rail) / 4).clamp(210, 280);
            let field = Area::new(right - w, (HEADER_HEIGHT - 30) / 2, w, 30);
            let hovered = self.hovered(&Action::Picker, field);
            c.round(
                field,
                if hovered { 0x080808 } else { 0x0b0b0b },
                if hovered { 0x3a3a3a } else { 0x232323 },
                7,
            );
            c.icon(
                Area::new(field.x + 8, field.y + 7, 16, 16),
                Icon::Search,
                if hovered { SOFT } else { MUTED },
            );
            let keys = crate::lang::pick("Ctrl+Maj+K", "Ctrl+Shift+K");
            let keys_w = c.measure(keys, 11, Weight::Semibold) + 10;
            let show_keys = field.w >= 240;
            c.text(
                Area::new(
                    field.x + 31,
                    field.y,
                    field.w - 38 - if show_keys { keys_w + 6 } else { 0 },
                    field.h,
                ),
                "Changer de compte",
                14,
                if hovered { SOFT } else { MUTED },
                false,
                false,
            );
            if show_keys {
                let chip = Area::new(field.right() - keys_w - 6, field.y + 6, keys_w, 18);
                c.round(chip, 0x1c1c1c, 0x2c2c2c, 4);
                c.text(chip, keys, 11, MUTED, true, true);
            }
            self.hits.push(Hit {
                area: field,
                action: Action::Picker,
            });
            right = field.x - 10;
        }
        if self.active.is_some() {
            c.fill(Area::new(right, 14, 1, HEADER_HEIGHT - 28), 0x2a2a2a);
            right -= 8;
            self.settings_button(c, Area::new(right - 32, y, 32, 32));
            right -= 36;
            self.icon_button(
                c,
                Area::new(right - 32, y, 32, 32),
                Icon::Reload,
                Action::Reload,
                false,
            );
            right -= 40;
        }
        if let Some((version, status)) = self.update.clone() {
            right = self.update_button(c, right, &version, &status);
        }
        let mut x = self.rail + 16;
        if small {
            self.burger_button(c, Area::new(self.rail + 8, y, 32, 32));
            x = self.rail + 48;
        }
        let limit = right - 8;
        if let Some(profile) = self.current().cloned() {
            self.avatar(c, Area::new(x, (HEADER_HEIGHT - 26) / 2, 26, 26), &profile, BG);
            x += 36;
            let title = label(&profile);
            let title_w = c.measure(&title, 16, Weight::Semibold).min(limit - x);
            c.write(
                Area::new(x, 0, title_w, HEADER_HEIGHT),
                &title,
                16,
                TEXT,
                Weight::Semibold,
                Align::Left,
                false,
            );
            x += title_w + 10;
            if self.capturing && x + 80 < limit {
                let chip = Area::new(x, (HEADER_HEIGHT - 20) / 2, 74, 20);
                c.fill_round(chip, ACCENT, 10.0);
                c.text(chip, "EN DIRECT", 10, ACCENT_INK, true, true);
                x += 84;
            }
            let alias = profile
                .username
                .as_ref()
                .is_some_and(|u| !u.eq_ignore_ascii_case(&profile.name));
            if alias && x + 40 < limit {
                c.fill(Area::new(x, 16, 1, HEADER_HEIGHT - 32), 0x2a2a2a);
                c.text(
                    Area::new(x + 11, 0, limit - x - 11, HEADER_HEIGHT),
                    &profile.name,
                    14,
                    MUTED,
                    false,
                    false,
                );
            }
        } else {
            c.title(
                Area::new(x, 0, limit - x, HEADER_HEIGHT),
                "Allcords",
                18,
                ACCENT,
            );
        }
        if let Some((field, t)) = find {
            c.fill(Area::new(field.x - 10, 0, field.w + 10, HEADER_HEIGHT - 1), BG);
            c.round(
                field,
                mix(0x0b0b0b, 0x080808, t),
                mix(0x232323, ACCENT_DEEP, t),
                16,
            );
            c.icon(
                Area::new(field.x + 9, field.y + 8, 16, 16),
                Icon::Search,
                mix(MUTED, ACCENT, t),
            );
            if field.w > 118 {
                c.text(
                    Area::new(field.x + 32, field.y, field.w - 40, field.h),
                    "Changer de compte",
                    13,
                    mix(MUTED, SOFT, t),
                    false,
                    false,
                );
            }
        }
    }
    fn search(&mut self, c: &Canvas, area: Area, text: &str, placeholder: &str, icon: bool) {
        let focused = self.search_focus && (self.popup != Popup::None || self.page == Page::Home);
        let hovered = self.hovered(&Action::Search, area);
        c.round(
            area,
            0x121212,
            if focused {
                ACCENT
            } else if hovered {
                0x323232
            } else {
                0x222222
            },
            RADIUS as i32,
        );
        let mut left = area.x + 12;
        if icon {
            let side = 16;
            c.icon(
                Area::new(left, area.y + (area.h - side) / 2, side, side),
                Icon::Search,
                if focused { ACCENT } else { FAINT },
            );
            left += side + 9;
        }
        let size = if area.h >= 40 { 16 } else { 14 };
        let text_area = Area::new(left, area.y, area.right() - left - 12, area.h);
        if text.is_empty() {
            c.text(text_area, placeholder, size, FAINT, false, false);
        } else {
            let width = c.measure(text, size, Weight::Regular).min(text_area.w);
            if focused && self.select_all {
                c.fill_round(
                    Area::new(text_area.x - 2, area.y + 7, width + 2, area.h - 14),
                    0x3d3d3d,
                    3.0,
                );
            }
            c.text(text_area, text, size, TEXT, false, false);
        }
        if focused && !self.select_all {
            let width = if text.is_empty() {
                0
            } else {
                c.measure(text, size, Weight::Regular).min(text_area.w) - 3
            };
            c.fill(
                Area::new(text_area.x + width.max(0), area.y + 9, 1, area.h - 18),
                TEXT,
            );
        }
        self.hits.push(Hit {
            area,
            action: Action::Search,
        });
    }
    fn group_label(&self, c: &Canvas, area: Area, group: usize, count: usize) {
        c.text(
            area,
            &format!("{}  —  {count}", crate::lang::tr(FULL_GROUPS[group]).to_uppercase()),
            12,
            FAINT,
            true,
            false,
        );
    }
    fn picker_list(&mut self, c: &Canvas, area: Area, profiles: &[Profile]) {
        let mut rows = 0;
        let mut previous = usize::MAX;
        for profile in profiles {
            let group = category(profile);
            if group != previous {
                rows += GROUP_ROW;
                previous = group;
            }
            rows += PICKER_ROW;
        }
        self.picker_scroll = self.picker_scroll.clamp(0, (rows - area.h).max(0));
        let shown = self.smooth("scroll:picker", self.picker_scroll);
        let saved = c.clip(area);
        let mut y = area.y - shown;
        let mut previous = usize::MAX;
        for (index, profile) in profiles.iter().enumerate() {
            let group = category(profile);
            if group != previous {
                let count = profiles.iter().filter(|p| category(p) == group).count();
                self.group_label(
                    c,
                    Area::new(area.x + 10, y + 6, area.w - 20, GROUP_ROW - 8),
                    group,
                    count,
                );
                y += GROUP_ROW;
                previous = group;
            }
            let row = Area::new(area.x, y, area.w, PICKER_ROW - 2);
            y += PICKER_ROW;
            let visible = row.intersection(area);
            if visible.h <= 0 {
                continue;
            }
            let action = Action::Open(profile.id.clone());
            let selected = self.selected == index;
            let hovered = self.hovered(&action, visible);
            // The highlight glides between rows instead of jumping.
            let t = self.animate(
                &format!("pick:{}", profile.id),
                if selected { 2.0 } else if hovered { 1.0 } else { 0.0 },
            );
            let background = if t <= 1.0 { mix(SURFACE, 0x222222, t) } else { mix(0x222222, 0x2d2d2d, t - 1.0) };
            if t > 0.01 {
                c.fill_round(row, background, 10.0);
            }
            self.avatar(
                c,
                Area::new(row.x + 10, row.y + (row.h - 32) / 2, 32, 32),
                profile,
                background,
            );
            let title = label(profile);
            let mut x = row.x + 54;
            let right = row.right() - if selected { 74 } else { 12 };
            let title_w = c.measure(&title, 15, Weight::Semibold).min(right - x);
            c.write(
                Area::new(x, row.y, title_w, row.h),
                &title,
                15,
                TEXT,
                Weight::Semibold,
                Align::Left,
                false,
            );
            x += title_w + 8;
            let alias = profile
                .username
                .as_ref()
                .is_some_and(|u| !u.eq_ignore_ascii_case(&profile.name));
            let detail = if self.active.as_ref() == Some(&profile.id) {
                "Profil actuel".to_owned()
            } else if alias {
                profile.name.clone()
            } else {
                String::new()
            };
            if !detail.is_empty() && x + 30 < right {
                c.text(
                    Area::new(x, row.y, right - x, row.h),
                    &detail,
                    13,
                    MUTED,
                    false,
                    false,
                );
            }
            if selected {
                let chip = Area::new(row.right() - 66, row.y + (row.h - 22) / 2, 56, 22);
                c.round(chip, ACCENT, ACCENT, 6);
                c.text(chip, "Entrée", 11, INK, true, true);
            }
            self.hits.push(Hit {
                area: visible,
                action,
            });
        }
        if profiles.is_empty() {
            c.text(area, "Aucun profil trouvé.", 15, MUTED, false, true);
        }
        c.restore(saved);
        self.scrollbar(c, area, rows, shown, area.right() + 4);
    }
    /// Festive logo of the home banner: it floats gently (sub-pixel, every frame)
    /// in a soft halo. Returns the width it takes on the right of `hero`.
    fn festive_logo(&mut self, hero: Area, art: i32, view: Area) -> i32 {
        if art <= 0 {
            return 0;
        }
        self.festive_logo_spot = Some(((hero.right() - art - 28) as f32, hero.y as f32 + 22.0, art, view));
        art
    }
    /// The floating logo of the home banner, in a soft halo.
    fn draw_festive_logo(&self, c: &Canvas, t: f32) {
        let (Some((x, y, art, view)), Some(logo)) = (self.festive_logo_spot, &self.logo) else {
            return;
        };
        let saved = c.clip(view);
        // The logo and its halo are painted once for each quarter of a pixel, then only
        // copied: the floating stays smooth and costs almost nothing.
        let pad = 24.0;
        let side = c.px(art as f32 + 2.0 * pad).ceil() as i32 + 1;
        let top = c.px(y - pad + (t * 1.2).sin() * 3.5);
        let (whole, phase) = {
            let q = (top * 4.0).round() as i32;
            (q.div_euclid(4), q.rem_euclid(4))
        };
        let (pw, ph) = (c.px(art as f32).round() as i32, c.px(art as f32).round() as i32);
        let diameter = (22.0 * 4.0 * c.scale as f32).round() as i32;
        let Some(baked) = logo.baked(pw, ph, diameter) else {
            c.restore(saved);
            return;
        };
        let (left, inset) = (c.px(x - pad).round() as i32, c.px(pad));
        c.sprite(0x10_60 + phase as u64, side, side + 1, left, whole, |g| unsafe {
            let offset = phase as f32 / 4.0;
            let centre = (inset + pw as f32 / 2.0, inset + offset + ph as f32 / 2.0);
            let mut brush = std::ptr::null_mut();
            gp::GdipCreateSolidFill(0, &mut brush);
            for (grow, alpha) in [(20.0f32, 0x06u32), (12.0, 0x0c), (6.0, 0x12)] {
                let r = pw as f32 / 2.0 + grow * inset / pad;
                gp::GdipSetSolidFillColor(brush, (alpha << 24) | 0xffffff);
                gp::GdipFillEllipse(g, brush.cast(), centre.0 - r, centre.1 - r, 2.0 * r, 2.0 * r);
            }
            gp::GdipDeleteBrush(brush.cast());
            gp::GdipDrawImageRect(g, baked, inset, inset + offset, pw as f32, ph as f32);
        });
        c.restore(saved);
    }
    /// Falling snow over `area`: small sharp flakes and a few large soft ones in front.
    fn snow(&self, c: &Canvas, area: Area, t: f32) {
        let flakes = ((area.w as i64 * area.h as i64) / 16000).clamp(14, 120) as i32;
        let span = area.h as f32 + 20.0;
        let mut dots = Vec::with_capacity(flakes as usize + 16);
        for i in 0..flakes {
            let near = noise(i, 7) < 0.1;
            let speed = if near { 38.0 + noise(i, 2) * 22.0 } else { 14.0 + noise(i, 2) * 26.0 };
            let size = if near { 2.6 + noise(i, 3) * 1.6 } else { 0.8 + noise(i, 3) * 1.5 };
            let y = area.y as f32 - 10.0 + (noise(i, 4) * span + t * speed) % span;
            let sway = (t * (0.4 + noise(i, 5) * 0.8) + i as f32).sin() * (4.0 + noise(i, 8) * 10.0);
            let x = noise(i, 1) * area.w as f32 + sway + t * 3.0;
            let x = area.x as f32 + x.rem_euclid(area.w as f32);
            let alpha = if near { 0x38 } else { 0x55 + (noise(i, 6) * 0xa0 as f32) as u32 };
            if near {
                dots.push((x, y, size * 1.8, ((alpha / 3) << 24) | 0xffffff));
            }
            dots.push((x, y, size, (alpha << 24) | 0xffffff));
        }
        c.dots(&dots);
    }
    /// The decorated tree of the home page, with lights that twinkle and a shining star.
    fn christmas_tree(&self, c: &Canvas, x: f32, y: f32, w: i32, h: i32, t: f32) {
        let Some(tree) = &self.tree else {
            return;
        };
        let (fw, fh) = (w as f32, h as f32);
        let (pw, ph) = (c.px(fw).round() as i32, c.px(fh).round() as i32);
        if let Some(baked) = tree.baked(pw, ph, 0) {
            c.sprite(0x7_1ee, pw, ph, c.px(x).round() as i32, c.px(y).round() as i32, |g| unsafe {
                gp::GdipDrawImageRectI(g, baked, 0, 0, pw, ph);
            });
        }
        // The garland: bulbs light up in turn, colours chasing along the string.
        const BULBS: [u32; 4] = [0xff4a4a, 0xffd24a, 0x5ab8ff, 0x7dff8a];
        let mut bulbs = Vec::with_capacity(crate::christmas_lights::BULBS.len() * 3);
        let size = fw / 300.0;
        for (n, (bx, by)) in crate::christmas_lights::BULBS.iter().enumerate() {
            let (px, py) = (x + bx * fw, y + by * fh);
            let color = BULBS[(n + (t * 1.2) as usize) % 4];
            let glow = 0.55 + 0.45 * (t * 3.0 + n as f32 * 0.9).sin();
            bulbs.push((px, py, 7.0 * size * (0.8 + 0.4 * glow), ((((0x50 as f32) * glow) as u32).max(1)) << 24 | color));
            bulbs.push((px, py, 2.6 * size, mix(0x303030, color, 0.5 + 0.5 * glow) | 0xff000000));
            bulbs.push((px - 0.6 * size, py - 0.8 * size, 1.0 * size, ((((0xc0 as f32) * glow) as u32).max(1)) << 24 | 0xffffff));
        }
        c.dots(&bulbs);
        let mut glints = Vec::with_capacity(crate::christmas_lights::LIGHTS.len() * 2);
        for (n, (lx, ly)) in crate::christmas_lights::LIGHTS.iter().enumerate() {
            let (px, py) = (x + lx * fw, y + ly * fh);
            // Each bauble catches the light at its own pace.
            let glow = (0.5 + 0.5 * (t * (1.4 + noise(n as i32, 9) * 1.8) + n as f32 * 2.1).sin()).powf(3.0);
            if glow > 0.02 {
                glints.push((px, py, 2.0 + 3.0 * glow, ((((0x60 as f32) * glow) as u32).max(1)) << 24 | 0xffffff));
                glints.push((px, py, 1.2, ((((0xf0 as f32) * glow) as u32).max(1)) << 24 | 0xffffff));
            }
            if glow > 0.55 {
                let ray = 3.0 + 6.0 * glow;
                let a = ((((0xe0 as f32) * glow) as u32).max(1)) << 24 | 0xffffff;
                c.polygon(&[(px - ray, py), (px, py - 0.6), (px + ray, py), (px, py + 0.6)], a);
                c.polygon(&[(px, py - ray), (px + 0.6, py), (px, py + ray), (px - 0.6, py)], a);
            }
        }
        c.dots(&glints);
        let (sx, sy) = (x + crate::christmas_lights::STAR.0 * fw, y + crate::christmas_lights::STAR.1 * fh);
        let pulse = 0.5 + 0.5 * (t * 1.7).sin();
        let scale = fw / 300.0;
        for (radius, alpha) in [(40.0, 0x10), (26.0, 0x1c), (16.0, 0x2a)] {
            let a = (alpha as f32 * (0.55 + 0.6 * pulse)) as u32;
            c.dot(sx, sy, radius * scale * (0.9 + 0.15 * pulse), (a << 24) | 0xffd35a);
        }
        // Light rays turning slowly behind the star's glow.
        let turn = t * 0.6;
        for k in 0..4 {
            let angle = turn + k as f32 * std::f32::consts::FRAC_PI_4;
            let ray = (22.0 + 10.0 * pulse) * scale * if k % 2 == 0 { 1.0 } else { 0.65 };
            let (dx, dy) = (angle.cos() * ray, angle.sin() * ray);
            let (nx, ny) = (-angle.sin() * 1.1, angle.cos() * 1.1);
            let a = ((0x80 as f32) * (0.4 + 0.6 * pulse)) as u32;
            c.polygon(&[(sx - dx, sy - dy), (sx + nx, sy + ny), (sx + dx, sy + dy), (sx - nx, sy - ny)], (a << 24) | 0xfff4c8);
        }
    }
    /// A bank of snow in the bottom-right corner: it rises from `start` to the ground
    /// line at `top_at`, then runs flat to the window's right edge.
    fn snow_bank(c: &Canvas, start: f32, top_at: f32, right: f32, bottom: f32, ground: f32) {
        let mut pts = vec![(start, bottom + 2.0)];
        for i in 0..=24 {
            let f = i as f32 / 24.0;
            let ease = 0.5 - 0.5 * (f * std::f32::consts::PI).cos();
            pts.push((start + (top_at - start) * f, bottom - (bottom - ground) * ease));
        }
        let steps = ((right - top_at) / 14.0).max(1.0) as i32;
        for i in 1..=steps {
            let x = top_at + (right - top_at) * i as f32 / steps as f32;
            pts.push((x, ground - (x * 0.05).sin() * 2.0));
        }
        pts.push((right + 2.0, ground));
        pts.push((right + 2.0, bottom + 2.0));
        let shade: Vec<_> = pts.iter().map(|&(x, y)| (x, y - 3.0)).collect();
        c.polygon(&shade, 0xffc4d6ea);
        c.polygon(&pts, 0xfff3f7fd);
    }
    /// Christmas over the window, drawn on top of the cached scene every frame: on the
    /// home page the floating logo, the tree and snow everywhere; over Discord, snow on
    /// the rail and the header (Discord's own page has its own snow).
    /// La scène Golden Koi du site, en fond de l'accueil : l'eau, les poussières
    /// en suspension, le halo chaud, puis les deux carpes. Tout vient de
    /// `main.py` ; sans l'eau et le halo la robe dorée tourne au gris.
    fn draw_koi(&self, c: &Canvas, view: Area, t: f32) {
        // L'anneau doit tenir en entier dans la page, sinon on ne voit qu'une
        // tranche de poisson au lieu d'une carpe qui tourne.
        let radius = view.w.min(view.h) as f32 * 0.345;
        if radius < 60.0 {
            return;
        }
        let scale = radius / 286.0;
        let cx = view.x as f32 + view.w as f32 / 2.0;
        let cy = view.y as f32 + view.h as f32 * 0.50;
        let place = |p: (f32, f32)| (cx + p.0 * scale, cy + p.1 * scale);
        // L'eau d'abord : elle remplace le fond de la page sous l'accueil.

        let mut grains: Vec<(f32, f32, f32, u32)> = Vec::with_capacity(5120);

        koi::drift(&mut grains, view, t, scale);
        let spines = [koi::Spine::new(0, t), koi::Spine::new(1, t)];
        for spine in &spines {
            spine.glow(&mut grains, place, scale);
        }
        for spine in &spines {
            spine.wake(&mut grains, place, scale, 0xff);
            spine.stipple(&mut grains, place, scale, 0xff);
        }
        c.dots(&grains);
    }
    fn festive_overlay(&self, c: &Canvas) {
        let t = festive_time(self.festive_clock);
        // An open window stays clear: the snow and the tree go around it.
        if let Some(area) = self.popup_area() {
            let r = area.physical(self.scale);
            unsafe {
                gp::GdipSetClipRectI(c.graphics, r.left, r.top, r.right - r.left, r.bottom - r.top, gp::CombineModeExclude);
            }
        }
        let mut mark = std::time::Instant::now();
        let mut lap = |n: usize| {
            perf::section(n, mark.elapsed());
            mark = std::time::Instant::now();
        };
        // Elles continuent de nager quand une fenêtre est ouverte : le
        // découpage ci-dessus retire déjà le dialogue, et clip() intersecte,
        // donc rien ne passe par-dessus lui.
        if let Some(art) = self.koi_area {
            let saved = c.clip(art.intersection(Area::new(art.x, HEADER_HEIGHT, art.w, self.height - HEADER_HEIGHT)));
            self.draw_koi(c, art, t);
            c.restore(saved);
        }
        if self.page == Page::Home {
            self.draw_festive_logo(c, t);
        }
        if !self.festive {
            return;
        }
        if self.page == Page::Home {
            lap(0);
            let view = Area::new(self.rail, HEADER_HEIGHT, self.width - self.rail, self.height - HEADER_HEIGHT);
            // Keep seasonal artwork clear of interactive tiles.
            let th = 132;
            let tw = th * 300 / 420;
            if view.w >= 1410 {
                let saved = c.clip(view);
                let x = (view.right() - tw - 16) as f32;
                let ground = view.bottom() as f32 - 18.0;
                Self::snow_bank(c, x - 70.0, x + tw as f32 * 0.2, view.right() as f32, view.bottom() as f32, ground);
                lap(1);
                self.christmas_tree(c, x, ground + 5.0 - th as f32 * 0.955, tw, th, t);
                lap(2);
                c.restore(saved);
            }
            self.snow(c, Area::new(0, 0, self.width, self.height), t);
            lap(3);
        } else if self.page != Page::Ready {
            self.snow(c, Area::new(0, 0, self.width, self.height), t);
        } else {
            self.snow(c, Area::new(0, 0, self.rail, self.height), t);
            self.snow(c, Area::new(self.rail, 0, self.width - self.rail, HEADER_HEIGHT), t);
        }
    }
    fn home(&mut self, c: &Canvas) {
        let view = Area::new(
            self.rail,
            HEADER_HEIGHT,
            self.width - self.rail,
            self.height - HEADER_HEIGHT,
        );
        let pad = if view.w < 640 { 16 } else { 32 };
        let inner_w = (view.w - 2 * pad).min(1120);
        let left = view.x + (view.w - inner_w) / 2;
        let first_hit = self.hits.len();
        let saved = c.clip(view);
        let shown = self.smooth("scroll:home", self.home_scroll);
        let top = view.y + 12 - shown;
        let mut y = top;
        let narrow = inner_w < 640;
        let hero = Area::new(left, y, inner_w, if narrow { 176 } else { 236 });
        let tx = hero.x;
        let tw = if narrow { inner_w } else { 412 };
        if !narrow && hero.bottom() > view.y {
            let art = Area::new(tx + tw, hero.y, inner_w - tw, hero.h);
            self.koi_area = Some(art);
            // Le logo flotte au centre du médaillon, Noël ou pas.
            let center = Area::new(art.x + art.w / 2 - 22, art.y + art.h / 2 - 44, 72, 88);
            self.festive_logo(center, 44, view);
        }
        // Language switch: FR | EN.
        let switch = Area::new(tx + tw - 84, hero.y + 6, 84, 28);
        c.round(switch, 0x161616, 0x3a3a3a, 14);
        let english = crate::lang::english();
        for (index, (code, choice)) in [("FR", false), ("EN", true)].into_iter().enumerate() {
            let half = Area::new(switch.x + 3 + index as i32 * 39, switch.y + 3, 39, 22);
            let action = Action::Language(choice);
            let hovered = self.hovered(&action, half);
            if choice == english {
                c.fill_round(half, ACCENT, 11.0);
            } else if hovered {
                c.fill_round(half, 0x2c2c2c, 11.0);
            }
            c.text(half, code, 11, if choice == english { INK } else { SOFT }, true, true);
            self.hits.push(Hit { area: half, action });
        }
        // Proxy: one address for every account. A dot marks it as set.
        let on = !crate::network::address().is_empty();
        let pill = Area::new(switch.x - 94, switch.y, 86, 28);
        let pill_hover = self.hovered(&Action::Proxy, pill);
        c.round(pill, if pill_hover { 0x242424 } else { 0x161616 }, if on { 0x4a4a4a } else { 0x3a3a3a }, 14);
        c.text(
            Area::new(pill.x + if on { 10 } else { 0 }, pill.y, pill.w - if on { 10 } else { 0 }, pill.h),
            "PROXY",
            11,
            if on || pill_hover { TEXT } else { SOFT },
            true,
            true,
        );
        if on {
            c.fill_round(Area::new(pill.x + 12, pill.y + 12, 5, 5), TEXT, 2.5);
        }
        self.hits.push(Hit { area: pill, action: Action::Proxy });
        let count = self.profiles.len();
        let loaded = self.profiles.iter().filter(|p| self.loaded.contains(&p.id)).count();
        let summary = crate::lang::pick(
            format!("{count} / {} profils   ·   {loaded} en mémoire", crate::profiles::LIMIT),
            format!("{count} / {} profiles   ·   {loaded} loaded", crate::profiles::LIMIT),
        );
        c.text(Area::new(tx, hero.y + 6, tw - 184, 28), &summary, 13, SOFT, true, false);
        let head = crate::lang::pick("Vos comptes", "Your Discord");
        let tail = crate::lang::pick("Discord", "accounts");
        if narrow {
            let head_w = c.measure(head, 28, Weight::Bold) + 6;
            c.title(Area::new(tx, hero.y + 42, head_w, 46), head, 28, TEXT);
            c.title(Area::new(tx + head_w, hero.y + 42, tw - head_w, 46), tail, 28, ACCENT);
        } else {
            c.title(Area::new(tx, hero.y + 34, tw, 56), head, 44, TEXT);
            c.title(Area::new(tx, hero.y + 79, tw, 76), tail, 64, ACCENT);
        }
        let under = hero.bottom() - 52;
        // Credits for the extension engine (GPL-3.0): each name opens its project page.
        if inner_w >= 394 {
            let line = Area::new(tx, under + 20, tw, 20);
            let prefix = crate::lang::tr("Extensions basées sur");
            let mut x = line.x;
            let width = c.measure(&prefix, 12, Weight::Regular);
            c.text(Area::new(x, line.y, width, line.h), &prefix, 12, MUTED, false, false);
            x += width + 5;
            for (index, (name, _)) in crate::CREDITS.iter().enumerate() {
                let w = c.measure(name, 12, Weight::Semibold);
                let area = Area::new(x, line.y, w, line.h);
                let action = Action::Credit(index as u8);
                let hovered = self.hovered(&action, area);
                c.text(area, name, 12, if hovered { TEXT } else { SOFT }, true, false);
                if hovered {
                    c.fill(Area::new(x, line.y + line.h - 2, w, 1), TEXT);
                }
                self.hits.push(Hit { area, action });
                x += w;
                let separator = if index + 1 < crate::CREDITS.len() { " · " } else { "  (GPL-3.0)" };
                let sw = c.measure(separator, 12, Weight::Regular);
                c.text(Area::new(x, line.y, sw, line.h), separator, 12, MUTED, false, false);
                x += sw;
            }
        }
        let empty = self.profiles.is_empty();
        let by = hero.bottom() - 78;
        let first_w = if narrow { (tw - 8) / 2 } else { 196 };
        self.styled_button(
            c,
            Area::new(tx, by, first_w, 38),
            Some(if empty { Icon::Plus } else { Icon::Switch }),
            if empty {
                "Ajouter un profil"
            } else if narrow {
                "Changer"
            } else {
                "Changer de compte"
            },
            if empty { Action::Add } else { Action::Picker },
            Style::Primary,
        );
        if !empty {
            let second_w = if narrow { first_w } else { 136 };
            self.styled_button(
                c,
                Area::new(tx + first_w + 8, by, second_w, 38),
                Some(Icon::Plus),
                if narrow { "Ajouter" } else { "Ajouter un profil" },
                Action::Add,
                Style::OnLight,
            );
            if !narrow {
                self.radial_shortcuts(
                    c,
                    Area::new(tx + first_w + second_w + 18, by - 3, 44, 44),
                    view,
                );
            }
        }
        y = hero.bottom() + 14;
        // Bandeau du haut : le conseil à gauche, les Statistiques à droite —
        // toujours visibles, sans avoir à descendre jusqu'en bas.
        let stats_w = 300;
        let band_gap = 14;
        if inner_w >= 780 {
            let conseil_w = inner_w - stats_w - band_gap;
            let after = self.home_sponsor(c, left, y, conseil_w);
            if after > y {
                let band_h = after - 40 - y;
                self.home_stats(c, left + conseil_w + band_gap, y, stats_w, band_h);
                y = after;
            } else {
                self.home_stats(c, left + conseil_w + band_gap, y, stats_w, 132);
                y += 172;
            }
        } else {
            let after = self.home_sponsor(c, left, y, inner_w);
            let sy = if after > y { after } else { y };
            y = self.home_stats(c, left, sy, inner_w, 132) + 40;
        }
        if !empty {
            y = self.home_directory(c, view, left, y, inner_w);
        }
        y += 24;
        y = self.home_guide(c, left, y, inner_w);
        y += pad;
        c.restore(saved);
        for hit in &mut self.hits[first_hit..] {
            hit.area = hit.area.intersection(view);
        }
        self.hits.retain(|hit| hit.area.w > 0 && hit.area.h > 0);
        let content = y - top;
        let max = (content - view.h).max(0);
        if self.home_scroll > max {
            self.home_scroll = max;
            self.animating = true;
        }
        self.scrollbar(c, view, content, shown.min(max), view.right() - 7);
    }

    fn home_directory(&mut self, c: &Canvas, view: Area, left: i32, mut y: i32, inner_w: i32) -> i32 {
        let count = self.profiles.len();
        let loaded = self.profiles.iter().filter(|p| self.loaded.contains(&p.id)).count();
        let query = self.home_query.clone();
        let profiles = self.directory();
        let unread = self.profiles.iter().filter(|p| self.unread.contains_key(&p.id)).count();
        let mut x = left;
        for (filter, name, total) in [
            (DirectoryFilter::All, crate::lang::pick("Tous", "All"), count),
            (DirectoryFilter::Loaded, crate::lang::pick("Ouverts", "Open"), loaded),
            (DirectoryFilter::Unread, crate::lang::pick("Non lus", "Unread"), unread),
        ] {
            let caption = format!("{name}  {total}");
            let w = c.measure(&caption, 13, Weight::Semibold) + 26;
            let area = Area::new(x, y, w, 34);
            let active = self.filter == filter;
            let action = Action::Filter(filter);
            let hover = self.hovered(&action, area);
            c.fill_round(area, if active { ACCENT } else if hover { RAISED } else { SURFACE }, 8.0);
            c.text(area, &caption, 13, if active { INK } else { TEXT }, true, true);
            self.hits.push(Hit { area, action });
            x += w + 8;
        }
        let search_w = if inner_w < 600 {
            inner_w
        } else {
            (inner_w / 3).clamp(240, 320)
        };
        if inner_w < 600 {
            y += 42;
        }
        self.search(
            c,
            Area::new(left + inner_w - search_w, y, search_w, 34),
            &query,
            "Rechercher un profil",
            true,
        );
        y += 50;
        let gap = 18;
        let columns = ((inner_w + gap) / 176).clamp(2, 6);
        let card_w = (inner_w - (columns - 1) * gap) / columns;
        let card_h = card_w + 54;
        let mut col = 0;
        for profile in &profiles {
            let card = Area::new(left + col * (card_w + gap), y, card_w, card_h);
            col += 1;
            if col == columns {
                y += card_h + gap;
                col = 0;
            }
            let visible = card.intersection(view);
            if visible.h <= 0 {
                continue;
            }
            let action = Action::Open(profile.id.clone());
            let dots_area = Area::new(card.x + card.w - 38, card.y + 10, 28, 28);
            let dots_action = Action::CardMenu(profile.id.clone());
            // Les points font partie de la carte : sans eux ici, la carte se
            // croyait quittée, les points s'éteignaient, et ça clignotait.
            let hovered = self.hovered(&action, visible) || self.hovered(&dots_action, dots_area);
            let t = self.animate(
                &format!("card:{}", profile.id),
                if hovered { 1.0 } else { 0.0 },
            );
            let detail = self.card_detail(profile);
            // Les trois points de la carte : ils ouvrent les options de CE
            // profil, et tournent d'un quart de tour quand le menu est ouvert.
            let dots_on = self.hovered(&dots_action, dots_area)
                || (self.popup == Popup::Card
                    && self.menu_profile.as_deref() == Some(profile.id.as_str()));
            let spin = self.animate(
                &format!("dots:{}", profile.id),
                if dots_on { 1.0 } else { 0.0 },
            );
            let draw = |c: &Canvas| {
                let cover = Area::new(card.x, card.y, card.w, card.w);
                let radius = 14.0;
                if let Some(pic) = profile.avatar.as_ref().and_then(|url| self.pictures.get(url)) {
                    c.image(cover, pic, radius);
                } else {
                    // A distinct, stable cover for accounts without an avatar.
                    let seed = hash_of(&profile.id);
                    let base = [0x2b2b2b, 0x242323, 0x29251e, 0x1b1b1b][seed as usize % 4];
                    c.fill_round(cover, base, radius);
                    let offset = (seed % 35) as i32;
                    for i in 0..10 {
                        let inset = 9 + i * (cover.w / 32);
                        c.arc(cover.inset(inset), (offset + i * 7) as f32, 245.0,
                            mix(base, ACCENT, 0.07 + 0.012 * i as f32), 1.0);
                    }
                    c.write(cover, &Self::initial(profile), card.w / 3, ACCENT_LIT,
                        Weight::Bold, Align::Center, false);
                }
                c.outline(cover, mix(0x343434, ACCENT, t), radius);
                if t > 0.01 {
                    let side = 34;
                    let open = Area::new(cover.right() - 44, cover.bottom() - 44, side, side);
                    // Deux anneaux s'écartent du bouton, comme la commande
                    // Lecture du kit : ils disent qu'on peut appuyer.
                    let halo = motion::sample(t, side as f32, side as f32, 0.0).halo_scale;
                    for (gap, alpha) in [(9.0_f32, 0x44_u32), (16.0, 0x1a)] {
                        let grow = gap + (halo - 1.0) * side as f32 * 0.5;
                        let ring = open.inset(-(grow.round() as i32));
                        let fade = (alpha as f32 * t) as u32;
                        if fade > 0 {
                            c.outline(ring, (fade << 24) | ACCENT, ring.h as f32 / 2.0);
                        }
                    }
                    c.circle(open, ACCENT);
                    c.icon(open, Icon::Switch, INK);
                    // La ligne de points bascule de l'horizontale à la
                    // verticale : le quart de tour du kit.
                    let turn = motion::sample(spin, 28.0, 28.0, 0.0).dots_deg.to_radians();
                    let (cx, cy) = (
                        dots_area.x as f32 + 14.0,
                        dots_area.y as f32 + 14.0,
                    );
                    let veil = (0x7a as f32 * t * (0.45 + 0.55 * spin)) as u32;
                    if veil > 0 {
                        c.fill_round(dots_area, (veil << 24) | 0x000000, 14.0);
                    }
                    let ink = ((0xff * (t > 0.0) as u32) << 24) | mix(0xd4d4d4, ACCENT, spin);
                    for step in -1..=1 {
                        let reach = step as f32 * 7.0;
                        c.dot(
                            cx + reach * turn.cos(),
                            cy + reach * turn.sin(),
                            2.3,
                            ink,
                        );
                    }
                }
                let loaded = self.loaded.contains(&profile.id);
                let indent = if loaded { 15 } else { 0 };
                if loaded {
                    c.circle(Area::new(card.x, cover.bottom() + 16, 8, 8), ACCENT);
                }
                c.text(Area::new(card.x + indent, cover.bottom() + 8, card.w - indent, 23),
                    &label(profile), 16, mix(TEXT, ACCENT_LIT, t), true, false);
                let ink = if self.unread.contains_key(&profile.id) { ACCENT } else { MUTED };
                c.text(Area::new(card.x, cover.bottom() + 31, card.w, 20),
                    &detail, 13, ink, false, false);
            };
            if t <= 0.001 {
                let picture = profile.avatar.as_ref().is_some_and(|url| self.pictures.contains_key(url));
                let key = hash_of(&(
                    "card",
                    &profile.id,
                    label(profile),
                    &detail,
                    &profile.avatar,
                    picture,
                    self.loaded.contains(&profile.id),
                    self.unread.get(&profile.id),
                    card.w,
                    crate::lang::english(),
                ));
                c.cached(key, card, 12, draw);
            } else {
                draw(c);
            }
            self.hits.push(Hit {
                area: visible,
                action,
            });
            if t > 0.01 && dots_area.intersection(view).h > 0 {
                self.hits.push(Hit {
                    area: dots_area,
                    action: dots_action,
                });
            }
        }
        if col > 0 {
            y += card_h + gap;
        }
        if profiles.is_empty() {
            let message = if !query.is_empty() {
                "Aucun profil ne correspond à cette recherche."
            } else if self.filter == DirectoryFilter::Unread {
                crate::lang::pick("Aucun message non lu.", "No unread messages.")
            } else {
                crate::lang::pick("Aucune session ouverte.", "No open sessions.")
            };
            let empty = Area::new(left, y, inner_w, 112);
            c.round(empty, SURFACE, BORDER, 12);
            c.text(Area::new(left, y + 10, inner_w, 38), message, 14, SOFT, false, true);
            self.styled_button(c, Area::new(left + (inner_w - 184) / 2, y + 56, 184, 36),
                None, crate::lang::pick("Tout afficher", "Show all"),
                Action::ResetDirectory, Style::Secondary);
            y = empty.bottom();
        }
        y
    }
    /// Shared modal chrome: surface, title, optional subtitle and close button.
    fn modal(&mut self, c: &Canvas, area: Area, title: &str, subtitle: Option<&str>, close: bool) {
        // Flat surface, wide corners, a border that only closes the shape: the depth
        // comes from the dimmed page behind and from the cards inside.
        c.shadow(area, CARD_RADIUS, 1.0);
        c.fill_round(area, 0x131313, CARD_RADIUS);
        c.outline(area, 0x272727, CARD_RADIUS);
        c.title(
            Area::new(area.x + 24, area.y + 18, area.w - 84, 34),
            title,
            23,
            TEXT,
        );
        if let Some(subtitle) = subtitle {
            c.text(
                Area::new(area.x + 24, area.y + 53, area.w - 48, 22),
                subtitle,
                14,
                MUTED,
                false,
                false,
            );
        }
        if close {
            self.icon_button(
                c,
                Area::new(area.right() - 48, area.y + 17, 32, 32),
                Icon::Close,
                Action::Cancel,
                false,
            );
        }
    }
    /// Footer strip along the bottom edge of a modal, set off by a hairline only.
    fn modal_footer(&self, c: &Canvas, area: Area) -> Area {
        let footer = Area::new(area.x + 1, area.bottom() - 68, area.w - 2, 67);
        c.fill_round(footer, 0x101010, CARD_RADIUS - 1.0);
        c.fill(Area::new(footer.x, footer.y, footer.w, 20), 0x101010);
        c.fill(Area::new(footer.x, footer.y, footer.w, 1), 0x202020);
        footer
    }
    /// A card: the surface that groups rows, as in Liner's settings.
    fn card(&self, c: &Canvas, area: Area) {
        c.fill_round(area, SURFACE, CARD_RADIUS);
    }
    fn popup(&mut self, c: &Canvas) {
        let Some(area) = self.popup_area() else {
            return;
        };
        self.popup_body(c, area);
        // Le fondu d'ouverture : un voile de la couleur du fond qui s'efface.
        let open = self.animate("popup:open", 1.0);
        let veil = ((1.0 - open) * 255.0) as u32;
        if veil > 0 {
            c.fill_round(area.inset(-1), (veil << 24) | BG, CARD_RADIUS);
        }
    }
    /// L'onde d'un appui : un éclat bref sur la commande et un cercle d'or qui
    /// s'élargit depuis le point touché, puis s'efface.
    fn press_ripple(&mut self, c: &Canvas) {
        let Some((area, x, y, at)) = self.press else {
            return;
        };
        const LENGTH: f32 = 420.0;
        let ms = at.elapsed().as_secs_f32() * 1000.0;
        if ms >= LENGTH {
            self.press = None;
            return;
        }
        self.animating = true;
        let t = ms / LENGTH;
        let ease = 1.0 - (1.0 - t).powi(3);
        let fade = 1.0 - t;
        let saved = c.clip(area);
        let radius = (area.h as f32 / 2.0).min(14.0);
        let flash = ((0x1c as f32 * fade) as u32).max(1);
        c.fill_round(area, (flash << 24) | 0xffffff, radius);
        let span = ((area.w * area.w + area.h * area.h) as f32).sqrt();
        let r = (span * ease).max(2.0).round() as i32;
        let ring = ((0x46 as f32 * fade) as u32).max(1);
        c.circle(Area::new(x - r, y - r, r * 2, r * 2), (ring << 24) | ACCENT);
        c.restore(saved);
    }
    fn popup_body(&mut self, c: &Canvas, area: Area) {
        self.hits.clear();
        match self.popup {
            Popup::Share => self.share_popup(c, area),
            Popup::Permission => self.permission_popup(c, area),
            Popup::Picker => {
                self.modal(
                    c,
                    area,
                    "Changer de compte",
                    Some("↑ ↓ pour naviguer  ·  Entrée pour ouvrir  ·  Échap pour fermer"),
                    true,
                );
                let query = self.picker_query.clone();
                self.search(
                    c,
                    Area::new(area.x + 20, area.y + 86, area.w - 40, 44),
                    &query,
                    "Rechercher un @pseudo ou un nom",
                    true,
                );
                let profiles = self.sorted(&query);
                self.selected = self.selected.min(profiles.len().saturating_sub(1));
                let footer = self.modal_footer(c, area);
                self.picker_list(
                    c,
                    Area::new(area.x + 12, area.y + 140, area.w - 24, footer.y - area.y - 146),
                    &profiles,
                );
                let by = footer.y + (footer.h - 36) / 2;
                self.styled_button(
                    c,
                    Area::new(area.x + 18, by, 120, 36),
                    Some(Icon::Plus),
                    "Ajouter",
                    Action::Add,
                    Style::Secondary,
                );
                self.styled_button(
                    c,
                    Area::new(area.right() - 214, by, 92, 36),
                    None,
                    "Annuler",
                    Action::Cancel,
                    Style::Ghost,
                );
                self.styled_button(
                    c,
                    Area::new(area.right() - 114, by, 96, 36),
                    None,
                    "Ouvrir",
                    Action::Confirm,
                    Style::Primary,
                );
            }
            Popup::Manage => self.manage_menu(c, area),
            Popup::Rename => {
                self.modal(
                    c,
                    area,
                    "Renommer le profil",
                    Some("Ce nom est uniquement visible dans Allcords."),
                    true,
                );
                c.text(
                    Area::new(area.x + 22, area.y + 86, area.w - 44, 18),
                    "NOM DU PROFIL",
                    12,
                    MUTED,
                    true,
                    false,
                );
                let value = self.edit_name.clone();
                self.search(
                    c,
                    Area::new(area.x + 20, area.y + 108, area.w - 40, 42),
                    &value,
                    "Nom du profil",
                    false,
                );
                self.modal_footer(c, area);
                self.dialog_buttons(c, area, "Enregistrer");
            }
            Popup::Proxy => {
                self.modal(
                    c,
                    area,
                    "Proxy des comptes",
                    Some("La même adresse pour les 30 comptes : ils partagent un seul moteur."),
                    true,
                );
                c.text(
                    Area::new(area.x + 22, area.y + 86, area.w - 44, 18),
                    "ADRESSE",
                    12,
                    MUTED,
                    true,
                    false,
                );
                let value = self.edit_proxy.clone();
                self.search(
                    c,
                    Area::new(area.x + 20, area.y + 108, area.w - 40, 42),
                    &value,
                    "socks5://127.0.0.1:1080",
                    false,
                );
                let note = if self.proxy_error {
                    crate::lang::pick(
                        "Adresse refusée. Attendu : scheme://hôte:port, sans identifiants (http, https, socks4, socks5).",
                        "Address refused. Expected scheme://host:port, with no credentials (http, https, socks4, socks5).",
                    )
                } else {
                    crate::lang::pick(
                        "Laissez vide pour vous connecter en direct. Un proxy avec mot de passe n'est pas géré, et le changement prend effet au prochain démarrage.",
                        "Leave empty to connect directly. A proxy asking for a password is not supported, and the change takes effect on the next start.",
                    )
                };
                c.paragraph(
                    Area::new(area.x + 22, area.y + 158, area.w - 44, 56),
                    note,
                    12,
                    if self.proxy_error { DANGER } else { MUTED },
                );
                self.modal_footer(c, area);
                self.dialog_buttons(c, area, "Enregistrer");
            }
            Popup::Support => {
                let support = self.support.clone();
                self.modal(
                    c,
                    area,
                    crate::lang::pick("Aide — partager avec le support", "Help — share with support"),
                    Some(crate::lang::pick(
                        "Jamais ton mot de passe, ton token ni tes messages.",
                        "Never your password, your token or your messages.",
                    )),
                    true,
                );
                let pad = Area::new(area.x + 22, area.y + 84, area.w - 44, 68);
                match &support {
                    SupportUi::Idle | SupportUi::Failed(_) => {
                        c.paragraph(
                            pad,
                            crate::lang::pick(
                                "Crée un code et donne-le à l'équipe Allcords. Elle verra ta version, ton Windows, tes réglages et tes dernières erreurs — de quoi comprendre ton problème.",
                                "Create a code and give it to the Allcords team. They will see your version, your Windows, your settings and your recent errors — enough to understand your problem.",
                            ),
                            13,
                            SOFT,
                        );
                        if let SupportUi::Failed(message) = &support {
                            c.paragraph(Area::new(area.x + 22, area.y + 152, area.w - 44, 36), message, 12, DANGER);
                        }
                        self.styled_button(
                            c,
                            Area::new(area.x + 20, area.bottom() - 56, area.w - 40, 40),
                            Some(Icon::Window),
                            crate::lang::pick("Créer un code de support", "Create a support code"),
                            Action::SupportStart,
                            Style::Primary,
                        );
                    }
                    SupportUi::Starting => {
                        c.text(
                            pad,
                            crate::lang::pick("Création du code…", "Creating the code…"),
                            14,
                            TEXT,
                            false,
                            false,
                        );
                    }
                    SupportUi::Active(code) => {
                        let field = Area::new(area.x + 20, area.y + 86, area.w - 40, 54);
                        c.round(field, RAISED, 0x2f2f2f, 12);
                        c.text(field, code, 27, TEXT, true, true);
                        c.paragraph(
                            Area::new(area.x + 22, area.y + 150, area.w - 44, 60),
                            crate::lang::pick(
                                "Donne ce code à l'équipe Allcords. Tant que ce partage reste allumé, elle voit ton app en direct. Ferme Allcords ou appuie sur Arrêter pour tout couper.",
                                "Give this code to the Allcords team. While this share stays on, they see your app live. Close Allcords or press Stop to end it.",
                            ),
                            13,
                            SOFT,
                        );
                        self.styled_button(
                            c,
                            Area::new(area.x + 20, area.bottom() - 56, area.w - 40, 40),
                            Some(Icon::Stop),
                            crate::lang::pick("Arrêter le partage", "Stop sharing"),
                            Action::SupportStop,
                            Style::Secondary,
                        );
                    }
                }
            }
            Popup::Menu => {
                c.shadow(area, CARD_RADIUS, 1.0);
                c.fill_round(area, 0x131313, CARD_RADIUS);
                c.outline(area, 0x272727, CARD_RADIUS);
                let mut row = Area::new(area.x + 8, area.y + 8, area.w - 16, 40);
                for (icon, text, action) in [
                    (Icon::Switch, crate::lang::pick("Accueil", "Home"), Action::Home),
                    (
                        Icon::Search,
                        crate::lang::pick("Changer de compte", "Switch account"),
                        Action::Picker,
                    ),
                    (
                        Icon::Plus,
                        crate::lang::pick("Ajouter un profil", "Add a profile"),
                        Action::Add,
                    ),
                ] {
                    self.styled_button(c, row, Some(icon), text, action, Style::Ghost);
                    row.y += 46;
                }
            }
            Popup::Card => {
                self.modal(c, area, crate::lang::pick("Options du profil", "Profile options"), None, true);
                if let Some(profile) = self.menu_target().cloned() {
                    let card = Area::new(area.x + 20, area.y + 64, area.w - 40, 60);
                    c.round(card, 0x141414, 0x2a2a2a, 10);
                    self.avatar(c, Area::new(card.x + 12, card.y + 12, 36, 36), &profile, 0x141414);
                    c.write(
                        Area::new(card.x + 60, card.y + 9, card.w - 72, 22),
                        &label(&profile),
                        15,
                        TEXT,
                        Weight::Semibold,
                        Align::Left,
                        false,
                    );
                    c.text(
                        Area::new(card.x + 60, card.y + 31, card.w - 72, 20),
                        &profile.name,
                        13,
                        MUTED,
                        false,
                        false,
                    );
                    let mut row = Area::new(area.x + 20, card.bottom() + 12, area.w - 40, 38);
                    for (text, action, style) in [
                        (
                            crate::lang::pick("Ouvrir ce profil", "Open this profile"),
                            Action::Open(profile.id.clone()),
                            Style::Primary,
                        ),
                        (
                            crate::lang::pick("Renommer", "Rename"),
                            Action::Rename,
                            Style::Secondary,
                        ),
                        (
                            crate::lang::pick("Supprimer le profil…", "Delete profile…"),
                            Action::Remove,
                            Style::Ghost,
                        ),
                    ] {
                        self.styled_button(c, row, None, text, action, style);
                        row.y += 44;
                    }
                }
            }
            Popup::Remove => {
                self.modal(c, area, "Supprimer le profil", None, true);
                if let Some(profile) = self.menu_target().cloned() {
                    let card = Area::new(area.x + 20, area.y + 64, area.w - 40, 60);
                    c.round(card, 0x141414, 0x2a2a2a, 10);
                    self.avatar(c, Area::new(card.x + 12, card.y + 12, 36, 36), &profile, 0x141414);
                    c.write(
                        Area::new(card.x + 60, card.y + 9, card.w - 72, 22),
                        &label(&profile),
                        15,
                        TEXT,
                        Weight::Semibold,
                        Align::Left,
                        false,
                    );
                    c.text(
                        Area::new(card.x + 60, card.y + 31, card.w - 72, 20),
                        &profile.name,
                        13,
                        MUTED,
                        false,
                        false,
                    );
                }
                c.paragraph(
                    Area::new(area.x + 22, area.y + 136, area.w - 44, 44),
                    "Les cookies et données de connexion locales de ce profil seront effacés. \
                     Votre compte Discord n'est pas supprimé.",
                    14,
                    SOFT,
                );
                self.modal_footer(c, area);
                self.dialog_buttons(c, area, "Supprimer");
            }
            Popup::Notice => {
                let title = if self.notice_festive {
                    "Merry Christmas!"
                } else if self.notice_invite {
                    crate::lang::pick("Rejoins le Discord Allcords", "Join the Allcords Discord")
                } else {
                    "Allcords"
                };
                self.modal(c, area, title, None, true);
                let footer = self.modal_footer(c, area);
                let notice = self.notice.clone();
                c.paragraph(
                    Area::new(area.x + 22, area.y + 62, area.w - 44, footer.y - area.y - 70),
                    &notice,
                    14,
                    SOFT,
                );
                let by = footer.y + (footer.h - 36) / 2;
                if self.notice_invite {
                    self.styled_button(
                        c,
                        Area::new(area.right() - 322, by, 100, 36),
                        None,
                        crate::lang::pick("Plus tard", "Later"),
                        Action::Cancel,
                        Style::Ghost,
                    );
                    self.styled_button(
                        c,
                        Area::new(area.right() - 212, by, 192, 36),
                        None,
                        crate::lang::pick("Rejoindre le Discord", "Join the Discord"),
                        Action::JoinDiscord,
                        Style::Primary,
                    );
                } else {
                    self.button(
                        c,
                        Area::new(area.right() - 116, by, 96, 36),
                        if self.notice_festive { "Thanks!" } else { "Fermer" },
                        Action::Cancel,
                        true,
                    );
                }
            }
            Popup::None => {}
        }
    }
    /// The sponsor panel: one ad from the régie, or one of Allcords' own
    /// notices when it has nothing to show. Returns the y below it.
    ///
    /// The whole card is the link, so there is no small target to miss, and the
    /// source is always named: "SPONSORISÉ" for the régie, "ALLCORDS" for our
    /// own notices. Nothing from the régie is ever drawn as if Allcords wrote it.
    fn home_sponsor(&mut self, c: &Canvas, left: i32, y: i32, inner_w: i32) -> i32 {
        let Some(ad) = crate::ads::current() else {
            return y;
        };
        let narrow = inner_w < 560;
        let card = Area::new(left, y, inner_w, if narrow { 166 } else { 132 });
        let action = Action::Sponsor;
        let hovered = self.hovered(&action, card);
        c.fill_round(card, if hovered { 0x202020 } else { SURFACE }, CARD_RADIUS);
        c.outline(card, if hovered { 0x333333 } else { BORDER }, CARD_RADIUS);
        // Where this comes from, said plainly before anything else.
        let label = if ad.sponsored {
            crate::lang::pick("SPONSORISÉ", "SPONSORED")
        } else {
            "ALLCORDS"
        };
        let chip_w = c.measure(label, 10, Weight::Bold) + 22;
        let chip = Area::new(card.x + 18, card.y + 16, chip_w, 19);
        c.round(chip, 0x101010, 0x383838, 9);
        c.text(chip, label, 10, SOFT, true, true);
        // The advertiser's own words: a title, the ad, and what it asks for.
        let call = if narrow || ad.call.is_empty() {
            0
        } else {
            c.measure(&ad.call, 12, Weight::Semibold) + 30
        };
        let tx = card.x + 18;
        let tw = (card.right() - tx - 18 - call - if call > 0 { 14 } else { 0 }).max(60);
        let mut ty = card.y + 42;
        if !ad.headline.is_empty() {
            c.write(
                Area::new(tx, ty, tw, 20),
                &ad.headline,
                15,
                TEXT,
                Weight::Semibold,
                Align::Left,
                false,
            );
            ty += 24;
        }
        let bottom = card.bottom() - if ad.domain.is_empty() { 8 } else { 26 };
        c.paragraph(Area::new(tx, ty, tw, bottom - ty), &ad.body, 12, MUTED);
        // The destination, so a click is never a surprise.
        if !ad.domain.is_empty() {
            c.text(
                Area::new(tx, card.bottom() - 26, tw, 16),
                &ad.domain,
                10,
                SOFT,
                false,
                false,
            );
        }
        if call > 0 {
            let pill = Area::new(card.right() - call - 18, card.y + card.h / 2 - 15, call, 30);
            c.round(pill, if hovered { 0x2e2e2e } else { 0x1a1a1a }, 0x3e3e3e, 15);
            c.write(
                pill,
                &ad.call,
                12,
                if hovered { TEXT } else { SOFT },
                Weight::Semibold,
                Align::Center,
                false,
            );
        }
        self.hits.push(Hit { area: card, action });
        // The régie counts a view only once the panel has really been on screen.
        crate::ads::painted();
        card.bottom() + 40
    }

    /// Two cards on the home page that explain where stereo audio and the
    /// Allcords extensions are switched on. Returns the y below them.
    fn home_guide(&self, c: &Canvas, left: i32, y: i32, inner_w: i32) -> i32 {
        let pick = crate::lang::pick;
        c.display(Area::new(left, y, inner_w / 2, 36), "Guide", 26, TEXT);
        let title_w = c.measure("Guide", 26, Weight::Regular);
        c.text(
            Area::new(left + title_w + 12, y + 9, inner_w - title_w - 12, 18),
            pick("Deux réglages à activer, profil par profil", "Two settings to switch on, profile by profile"),
            12,
            MUTED,
            false,
            false,
        );
        let y = y + 48;
        let cards = [
            (
                Icon::Speaker,
                pick("Audio stéréo", "Stereo audio"),
                pick("Un son plus riche en appel et en partage d'écran.", "Richer sound in calls and screen shares."),
                pick("Audio stéréo", "Stereo audio"),
                pick("S'applique tout de suite à ce profil.", "Applies to that profile right away."),
            ),
            (
                Icon::Puzzle,
                pick("Extensions (Allcords)", "Extensions (Allcords)"),
                pick("Des plugins pour personnaliser Discord.", "Plugins to customize Discord."),
                "Extensions (Allcords)",
                pick(
                    "Puis Paramètres › Allcords Settings › Plugins.",
                    "Then Settings › Allcords Settings › Plugins.",
                ),
            ),
        ];
        let columns = if inner_w >= 620 { 2 } else { 1 };
        let gap = 12;
        let card_w = (inner_w - (columns - 1) * gap) / columns;
        let card_h = 226;
        let rows = (cards.len() as i32 + columns - 1) / columns;
        let block = Area::new(left, y, inner_w, rows * card_h + (rows - 1) * gap);
        let key = hash_of(&("guide", inner_w, crate::lang::english()));
        c.cached(key, block, 14, |c| {
        for (index, (icon, title, subtitle, option, note)) in cards.iter().enumerate() {
            let (col, row) = (index as i32 % columns, index as i32 / columns);
            let card = Area::new(left + col * (card_w + gap), y + row * (card_h + gap), card_w, card_h);
            c.fill_round(card, SURFACE, CARD_RADIUS);
            c.outline(card, BORDER, CARD_RADIUS);
            // Header: icon, title, one-line purpose.
            let badge = Area::new(card.x + 18, card.y + 18, 44, 44);
            c.fill_round(badge, RAISED, 14.0);
            c.icon(badge, *icon, TEXT);
            let tx = badge.right() + 14;
            let tw = card.right() - tx - 18;
            c.write(Area::new(tx, card.y + 19, tw, 22), title, 16, TEXT, Weight::Semibold, Align::Left, false);
            c.text(Area::new(tx, card.y + 43, tw, 18), subtitle, 12, MUTED, false, false);
            c.fill(Area::new(card.x + 18, card.y + 78, card.w - 36, 1), 0x2a2a2a);
            // Three numbered steps.
            let mut sy = card.y + 92;
            for step in 0..3 {
                let dot = Area::new(card.x + 18, sy, 24, 24);
                c.round(dot, 0x262626, 0x3c3c3c, 12);
                c.text(dot, &(step + 1).to_string(), 12, TEXT, true, true);
                let mut x = dot.right() + 12;
                let line = |x: i32, value: &str| {
                    let w = c.measure(value, 13, Weight::Regular);
                    c.text(Area::new(x, sy + 2, w + 4, 20), value, 13, SOFT, false, false);
                    x + w
                };
                match step {
                    0 => {
                        line(x, pick("Ouvrez un profil.", "Open a profile."));
                    }
                    1 => {
                        x = line(x, pick("Cliquez sur", "Click")) + 6;
                        let chip = Area::new(x, sy, 26, 24);
                        c.round(chip, 0x2a2a2a, 0x444444, 7);
                        c.icon(chip, Icon::Gear, TEXT);
                        line(chip.right() + 6, pick("en haut à droite.", "at the top right."));
                    }
                    _ => {
                        x = line(x, pick("Activez", "Switch on")) + 6;
                        let w = c.measure(option, 12, Weight::Semibold) + 18;
                        let chip = Area::new(x, sy, w, 24);
                        c.round(chip, 0xeeeeee, 0xeeeeee, 7);
                        c.text(chip, option, 12, INK, true, true);
                    }
                }
                sy += 32;
            }
            // Footnote.
            let foot = Area::new(card.x + 18, card.bottom() - 34, card.w - 36, 18);
            c.text(foot, note, 12, MUTED, false, false);
        }
        });
        y + rows * card_h + (rows - 1) * gap + 30
    }
    /// Carte Statistiques compacte, toujours visible en haut à droite de
    /// l'accueil : le total de comptes, une courbe d'ambiance, puis les comptes
    /// ouverts (chargés) et non lus. Noir et blanc, dans le style de l'image.
    /// Les chiffres sont des données réelles. Renvoie le bas de la carte.
    fn home_stats(&self, c: &Canvas, x: i32, y: i32, w: i32, h: i32) -> i32 {
        let pick = crate::lang::pick;
        let card = Area::new(x, y, w, h);
        c.fill_round(card, SURFACE, CARD_RADIUS);
        c.outline(card, BORDER, CARD_RADIUS);
        let pad = 16;
        let total = self.profiles.len();
        let open = self.profiles.iter().filter(|p| self.loaded.contains(&p.id)).count();
        let unread = self
            .profiles
            .iter()
            .filter(|p| self.unread.get(&p.id).is_some_and(|n| *n > 0))
            .count();
        // Titre « Statistiques » précédé d'un petit glyphe à barres.
        let gy = card.y + 14;
        for (i, (bh, off)) in [(7, 9), (11, 5), (14, 2)].into_iter().enumerate() {
            c.fill_round(Area::new(card.x + pad + i as i32 * 6, gy + off, 4, bh), TEXT, 1.5);
        }
        c.text(
            Area::new(card.x + pad + 24, card.y + 13, w - pad - 24, 20),
            pick("Statistiques", "Statistics"),
            15,
            TEXT,
            true,
            false,
        );
        // Grand nombre : le total de comptes, avec son libellé à côté.
        let number = total.to_string();
        let num_y = card.y + 34;
        c.title(Area::new(card.x + pad, num_y, w - 2 * pad, 36), &number, 30, TEXT);
        let num_w = c.measure(&number, 30, Weight::Bold);
        c.text(
            Area::new(card.x + pad + num_w + 8, num_y + 11, 70, 16),
            pick("comptes", "profiles"),
            12,
            MUTED,
            false,
            false,
        );
        // Courbe d'ambiance à droite du nombre : un dégradé de gris qui
        // s'éclaire vers la droite, comme sur l'image. Décor, pas des données.
        let wx = card.x + pad + num_w + 8 + 56;
        let chart = Area::new(wx, num_y + 1, card.right() - pad - wx, 28);
        if chart.w > 24 {
            let left = chart.x as f32;
            let width = chart.w as f32;
            let base = chart.bottom() as f32 - 1.0;
            let mid = chart.y as f32 + chart.h as f32 * 0.52;
            let amp = chart.h as f32 * 0.38;
            let wave = |t: f32| -> f32 {
                let p = t * std::f32::consts::TAU;
                mid - ((p * 0.9 - 0.6).sin() * 0.62 + (p * 1.9 + 0.4).sin() * 0.30) * amp
            };
            let steps = 40usize;
            let mut fill: Vec<(f32, f32)> = (0..=steps)
                .map(|i| {
                    let t = i as f32 / steps as f32;
                    (left + t * width, wave(t))
                })
                .collect();
            fill.push((chart.right() as f32, base));
            fill.push((left, base));
            c.polygon(&fill, 0x26ffffff);
            let dots: Vec<(f32, f32, f32, u32)> = (0..=steps)
                .map(|i| {
                    let t = i as f32 / steps as f32;
                    let s = (0x7a as f32 + t * (0xff - 0x7a) as f32) as u32;
                    (left + t * width, wave(t), 1.5, 0xff000000 | (s << 16) | (s << 8) | s)
                })
                .collect();
            c.dots(&dots);
        }
        // Deux tuiles en bas : comptes ouverts et non lus, avec leur icône.
        let tile_h = 40;
        let tiles_y = card.bottom() - pad - tile_h + 2;
        let tile_w = (w - 2 * pad - 10) / 2;
        for (i, (label, value)) in
            [(pick("ouvert", "open"), open), (pick("non lu", "unread"), unread)].iter().enumerate()
        {
            let t = Area::new(card.x + pad + i as i32 * (tile_w + 10), tiles_y, tile_w, tile_h);
            c.fill_round(t, RAISED, 10.0);
            // Un éclair pour « ouvert », une bulle pour « non lu » (dessinés).
            let gx = t.x as f32 + 12.0;
            let giy = t.y as f32 + 11.0;
            if i == 0 {
                let bolt = [
                    (gx + 7.0, giy),
                    (gx + 1.0, giy + 8.0),
                    (gx + 5.0, giy + 8.0),
                    (gx + 3.0, giy + 15.0),
                    (gx + 11.0, giy + 5.0),
                    (gx + 6.0, giy + 5.0),
                ];
                c.polygon(&bolt, 0xffdadada);
            } else {
                c.fill_round(Area::new(t.x + 11, t.y + 11, 14, 11), 0xdadada, 4.0);
                let tail = [(gx + 2.0, giy + 10.0), (gx + 2.0, giy + 15.0), (gx + 7.0, giy + 10.0)];
                c.polygon(&tail, 0xffdadada);
                c.fill_round(Area::new(t.x + 14, t.y + 15, 7, 2), INK, 1.0);
            }
            c.write(
                Area::new(t.x + 30, t.y + 6, t.w - 38, 22),
                &value.to_string(),
                17,
                TEXT,
                Weight::Semibold,
                Align::Left,
                false,
            );
            c.text(Area::new(t.x + 30, t.bottom() - 18, t.w - 38, 14), label, 11, MUTED, false, false);
        }
        y + h
    }
    /// The second line of a home profile card.
    fn card_detail(&self, profile: &Profile) -> String {
        let alias = profile
            .username
            .as_ref()
            .is_some_and(|u| !u.eq_ignore_ascii_case(&profile.name));
        if let Some(&count) = self.unread.get(&profile.id) {
            match count {
                0 => "Nouveaux messages".to_owned(),
                1 => "1 mention".to_owned(),
                n => format!("{n} mentions"),
            }
        } else if alias {
            profile.name.clone()
        } else if self.loaded.contains(&profile.id) {
            "Session ouverte".to_owned()
        } else if profile.needs_account_name {
            "Connexion à terminer".to_owned()
        } else {
            "En veille".to_owned()
        }
    }
    fn manage_items(&self) -> Vec<(Icon, &'static str, Action, Option<bool>)> {
        let mut items = vec![
            (Icon::Pencil, "Renommer le profil", Action::Rename, None),
            (Icon::Speaker, "Audio stéréo", Action::Stereo, Some(self.stereo)),
            (
                Icon::Monitor,
                "Partage natif (bêta)",
                Action::NativeCapture,
                Some(self.native_capture),
            ),
            (
                Icon::Monitor,
                "Caméra nette",
                Action::SharpCamera,
                Some(self.sharp_camera),
            ),
            (
                Icon::Puzzle,
                "Extensions (Allcords)",
                Action::Vencord,
                Some(self.vencord),
            ),
        ];
        if self.background {
            items.push((
                Icon::Monitor,
                "Changer le fond d’écran",
                Action::ChooseBackground,
                None,
            ));
            items.push((
                Icon::Trash,
                "Retirer le fond d’écran",
                Action::ClearBackground,
                None,
            ));
        } else {
            items.push((
                Icon::Monitor,
                "Fond d’écran…",
                Action::ChooseBackground,
                None,
            ));
        }
        if self.capturing {
            items.push((Icon::Stop, "Arrêter le partage", Action::CaptureStop, None));
        }
        items.push((
            Icon::Window,
            if matches!(self.support, SupportUi::Active(_)) {
                crate::lang::pick("Partage avec le support (en cours)", "Support share (on)")
            } else {
                crate::lang::pick("Aide — partager mon app", "Help — share my app")
            },
            Action::Support,
            None,
        ));
        items
    }
    fn manage_height(&self) -> i32 {
        let stereo_extra = if self.stereo { 16 } else { 0 };
        8 + 56 + 8 + (self.manage_items().len() as i32 * 38 + stereo_extra + 8) + 8 + 2 * 38 + 8
    }
    fn manage_menu(&mut self, c: &Canvas, area: Area) {
        c.shadow(area, CARD_RADIUS, 1.0);
        c.fill_round(area, 0x131313, CARD_RADIUS);
        c.outline(area, 0x272727, CARD_RADIUS);
        let x = area.x + 8;
        let w = area.w - 16;
        // The open account in a block of its own at the top, the way Liner pins it.
        let head = Area::new(x, area.y + 8, w, 56);
        if let Some(profile) = self.current().cloned() {
            c.fill_round(head, RAISED, 14.0);
            self.avatar(c, Area::new(head.x + 10, head.y + 10, 36, 36), &profile, RAISED);
            c.write(
                Area::new(head.x + 56, head.y + 8, head.w - 66, 22),
                &label(&profile),
                15,
                TEXT,
                Weight::Semibold,
                Align::Left,
                false,
            );
            c.text(
                Area::new(head.x + 56, head.y + 29, head.w - 66, 20),
                &profile.name,
                13,
                MUTED,
                false,
                false,
            );
        }
        let mut y = head.bottom() + 8;
        // Every switch grouped in a single card, like Liner's settings rows.
        let items = self.manage_items();
        let stereo_extra = if self.stereo { 16 } else { 0 };
        let group = Area::new(x, y, w, items.len() as i32 * 38 + stereo_extra + 8);
        self.card(c, group);
        y += 4;
        for (icon, text, action, toggle) in items {
            let tall = action == Action::Stereo && self.stereo;
            let row = Area::new(x + 4, y, w - 8, if tall { 52 } else { 36 });
            y += row.h + 2;
            let hovered = self.hovered(&action, row);
            if hovered {
                c.fill_round(row, 0x212121, 10.0);
            }
            let line_h = 36;
            c.icon(
                Area::new(row.x + 10, row.y + (line_h - 18) / 2, 18, 18),
                icon,
                if hovered { TEXT } else { SOFT },
            );
            c.text(
                Area::new(row.x + 38, row.y, row.w - 90, line_h),
                text,
                14,
                TEXT,
                false,
                false,
            );
            if tall {
                c.text(
                    Area::new(row.x + 38, row.y + 30, row.w - 50, 18),
                    &self
                        .audio_input
                        .map(|n| {
                            crate::lang::pick(
                                format!("Micro : {n} canal(aux) détecté(s)"),
                                format!("Mic: {n} channel(s) found"),
                            )
                        })
                        .unwrap_or_else(|| "Micro : à vérifier en vocal".into()),
                    12,
                    MUTED,
                    false,
                    false,
                );
            }
            if let Some(on) = toggle {
                let t = self.animate(&format!("toggle:{text}"), if on { 1.0 } else { 0.0 });
                self.toggle(c, Area::new(row.right() - 48, row.y + 8, 38, 20), t);
            }
            self.hits.push(Hit { area: row, action });
        }
        y = group.bottom() + 8;
        for (icon, text, action) in [
            (Icon::Power, "Fermer le profil", Action::Close),
            (Icon::Trash, "Supprimer le profil…", Action::Remove),
        ] {
            let row = Area::new(x, y, w, 36);
            y += 38;
            // Deleting is the only thing here that cannot be undone: it says so.
            let danger = action == Action::Remove;
            let hovered = self.hovered(&action, row);
            if hovered {
                c.fill_round(row, if danger { 0x2a1b1b } else { 0x212121 }, 10.0);
            }
            let ink = if danger {
                DANGER
            } else if hovered {
                TEXT
            } else {
                SOFT
            };
            c.icon(Area::new(row.x + 10, row.y + 9, 18, 18), icon, ink);
            c.text(
                Area::new(row.x + 38, row.y, row.w - 50, row.h),
                text,
                14,
                if danger { DANGER } else { TEXT },
                false,
                false,
            );
            self.hits.push(Hit { area: row, action });
        }
    }
    fn permission_popup(&mut self, c: &Canvas, area: Area) {
        let camera = self.permission_kind == Some(crate::permissions::Kind::Camera);
        let kind = if camera { "la caméra" } else { "le microphone" };
        let title = if camera {
            "Accès à la caméra"
        } else {
            "Accès au microphone"
        };
        c.shadow(area, CARD_RADIUS, 1.0);
        c.fill_round(area, 0x131313, CARD_RADIUS);
        c.outline(area, 0x272727, CARD_RADIUS);
        let badge = Area::new(area.x + 22, area.y + 22, 48, 48);
        c.circle(badge, 0x2a2a2a);
        c.icon(badge, if camera { Icon::Camera } else { Icon::Mic }, TEXT);
        c.title(
            Area::new(badge.right() + 14, area.y + 20, area.w - 120, 30),
            title,
            20,
            TEXT,
        );
        c.text(
            Area::new(badge.right() + 14, area.y + 48, area.w - 120, 22),
            &format!("Discord  ·  {}", self.permission_profile),
            14,
            MUTED,
            false,
            false,
        );
        c.text(
            Area::new(area.x + 22, area.y + 88, area.w - 44, 24),
            &crate::lang::pick(
                format!("Autoriser Discord à utiliser {kind} ?"),
                format!("Allow Discord to use the {} ?", if camera { "camera" } else { "microphone" })
                    .replace(" ?", "?"),
            ),
            15,
            TEXT,
            false,
            false,
        );
        let check = Area::new(area.x + 22, area.y + 128, 20, 20);
        let row = Area::new(check.x - 4, check.y - 6, area.w - 36, 32);
        let hovered = self.hovered(&Action::PermissionRemember, row);
        if self.permission_remember {
            c.fill_round(check, TEXT, 5.0);
            c.icon(check, Icon::Check, INK);
        } else {
            c.round(
                check,
                0x111111,
                if hovered { 0x7a7a7a } else { 0x4a4a4a },
                5,
            );
        }
        c.text(
            Area::new(check.right() + 10, row.y, row.w - 40, row.h),
            "Mémoriser ce choix pour ce profil",
            14,
            if hovered { TEXT } else { SOFT },
            false,
            false,
        );
        self.hits.push(Hit {
            area: row,
            action: Action::PermissionRemember,
        });
        let footer = self.modal_footer(c, area);
        let by = footer.y + (footer.h - 36) / 2;
        self.button(
            c,
            Area::new(area.right() - 218, by, 96, 36),
            "Refuser",
            Action::PermissionDeny,
            false,
        );
        self.button(
            c,
            Area::new(area.right() - 114, by, 96, 36),
            "Autoriser",
            Action::PermissionAllow,
            true,
        );
    }

    /// Sources in display order: screens first, then application windows.
    fn share_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.share_sources.len()).collect();
        order.sort_by_key(|&i| !self.share_sources[i].monitor);
        order
    }
    fn quality_label(&self) -> String {
        let mode = match (self.share_quality.height, self.share_quality.fps) {
            (720, 30) => "Équilibré",
            (720, 60) => "Fluidité",
            (1080, 15) => "Texte",
            (1080, 60) => "Qualité max",
            _ => "Personnalisé",
        };
        format!(
            "{} · {}p · {} {}",
            crate::lang::tr(mode),
            self.share_quality.height,
            self.share_quality.fps,
            crate::lang::pick("i/s", "fps")
        )
    }
    /// Draws a source thumbnail (or a placeholder while its preview is captured).
    fn share_thumbnail(&self, c: &Canvas, area: Area, index: usize, radius: f32) {
        c.fill_round(area, 0x080808, radius);
        if let Some(picture) = self.share_previews.get(&index) {
            let scale = (f64::from(area.w) / f64::from(picture.width))
                .min(f64::from(area.h) / f64::from(picture.height));
            let width = (f64::from(picture.width) * scale).round() as i32;
            let height = (f64::from(picture.height) * scale).round() as i32;
            c.image(
                Area::new(
                    area.x + (area.w - width) / 2,
                    area.y + (area.h - height) / 2,
                    width,
                    height,
                ),
                picture,
                (radius - 2.0).max(2.0),
            );
        } else {
            let size = (area.h / 3).clamp(14, 28);
            let monitor = self.share_sources.get(index).is_some_and(|s| s.monitor);
            c.icon(
                Area::new(area.x + (area.w - size) / 2, area.y + (area.h - size) / 2, size, size),
                if monitor { Icon::Monitor } else { Icon::Window },
                FAINT,
            );
        }
    }
    fn share_popup(&mut self, c: &Canvas, area: Area) {
        if self.share_replacing {
            self.share_quick(c, area);
        } else {
            self.share_simple(c, area);
        }
    }
    /// Starting a stream: one grid of every source, one click shares it.
    fn share_simple(&mut self, c: &Canvas, area: Area) {
        self.modal(
            c,
            area,
            "Partager l'écran",
            Some(if self.share_settings {
                "Qualité du partage. Discord applique ses propres limites."
            } else {
                "Clique sur ce que tu veux partager."
            }),
            true,
        );
        let footer_y = area.bottom() - 68;
        let content = Area::new(area.x + 20, area.y + 88, area.w - 40, footer_y - area.y - 100);
        if self.share_settings {
            self.share_configuration(c, content);
        } else {
            let order = self.share_order();
            let columns = if content.w >= 760 { 3 } else { 2 };
            let gap = 14;
            let card_width = (content.w - (columns - 1) * gap) / columns;
            let preview_height = (card_width * 9 / 16).clamp(70, 170);
            let card_height = preview_height + 44;
            let rows = (order.len() as i32 + columns - 1) / columns;
            self.share_scroll = self
                .share_scroll
                .clamp(0, (rows * (card_height + gap) - gap - content.h).max(0));
            let saved = c.clip(content);
            for (position, &index) in order.iter().enumerate() {
                let row = position as i32 / columns;
                let col = position as i32 % columns;
                let card = Area::new(
                    content.x + col * (card_width + gap),
                    content.y + row * (card_height + gap) - self.share_scroll,
                    card_width,
                    card_height,
                );
                let visible = card.intersection(content);
                if visible.h <= 0 {
                    continue;
                }
                let action = Action::CaptureSource(index);
                let hovered = self.hovered(&action, visible);
                c.round(
                    card,
                    if hovered { 0x222222 } else { 0x151515 },
                    if hovered { TEXT } else { 0x262626 },
                    12,
                );
                let preview = Area::new(card.x + 6, card.y + 6, card.w - 12, preview_height);
                self.share_thumbnail(c, preview, index, 8.0);
                if hovered {
                    let pill_text = "Partager";
                    let pw = c.measure(pill_text, 13, Weight::Semibold) + 24;
                    let pill = Area::new(
                        preview.x + (preview.w - pw) / 2,
                        preview.y + (preview.h - 30) / 2,
                        pw,
                        30,
                    );
                    c.fill_round(pill, TEXT, 15.0);
                    c.text(pill, pill_text, 13, INK, true, true);
                }
                let source = &self.share_sources[index];
                c.icon(
                    Area::new(card.x + 12, card.bottom() - 29, 16, 16),
                    if source.monitor { Icon::Monitor } else { Icon::Window },
                    if hovered { TEXT } else { MUTED },
                );
                c.write(
                    Area::new(card.x + 36, card.bottom() - 37, card.w - 48, 32),
                    &source.title,
                    14,
                    if hovered { TEXT } else { SOFT },
                    Weight::Semibold,
                    Align::Left,
                    false,
                );
                self.hits.push(Hit {
                    area: visible,
                    action,
                });
            }
            if order.is_empty() {
                c.text(content, "Aucune source disponible", 16, MUTED, false, true);
            }
            c.restore(saved);
        }
        let footer = self.modal_footer(c, area);
        let by = footer.y + (footer.h - 36) / 2;
        // Quality summary doubles as the settings toggle.
        let label = if self.share_settings {
            "Retour aux sources".to_owned()
        } else {
            self.quality_label()
        };
        let lw = (c.measure(&label, 13, Weight::Semibold) + 52).min(area.w / 2);
        self.styled_button(
            c,
            Area::new(area.x + 18, by, lw, 36),
            Some(if self.share_settings { Icon::Window } else { Icon::Gear }),
            &label,
            Action::CaptureSettings,
            Style::Secondary,
        );
        // Audio switch: the PC's sound goes with the picture (never Allcords or the call).
        let audio_label = if self.share_audio { "Audio activé" } else { "Audio coupé" };
        let aw = c.measure(audio_label, 13, Weight::Semibold) + 52;
        if area.w - lw - 120 - aw > 60 {
            self.styled_button(
                c,
                Area::new(area.right() - 120 - aw - 8, by, aw, 36),
                Some(Icon::Speaker),
                audio_label,
                Action::CaptureAudio,
                if self.share_audio { Style::Secondary } else { Style::Ghost },
            );
        }
        self.styled_button(
            c,
            Area::new(area.right() - 120, by, 102, 36),
            None,
            "Annuler",
            Action::Cancel,
            Style::Ghost,
        );
    }
    /// Changing an ongoing stream: a compact list, one click switches.
    fn share_quick(&mut self, c: &Canvas, area: Area) {
        self.modal(c, area, "Changer de stream", Some("Clique sur la nouvelle source."), true);
        let footer_y = area.bottom() - 68;
        let content = Area::new(area.x + 12, area.y + 84, area.w - 24, footer_y - area.y - 92);
        let order = self.share_order();
        let row_h = 64;
        self.share_scroll = self
            .share_scroll
            .clamp(0, (order.len() as i32 * row_h - content.h).max(0));
        let saved = c.clip(content);
        let mut y = content.y - self.share_scroll;
        for &index in &order {
            let source = &self.share_sources[index];
            let row = Area::new(content.x, y, content.w, row_h - 4);
            y += row_h;
            let visible = row.intersection(content);
            if visible.h <= 0 {
                continue;
            }
            let action = Action::CaptureSource(index);
            let hovered = self.hovered(&action, visible);
            if hovered {
                c.fill_round(row, 0x262626, 10.0);
            }
            let thumb = Area::new(row.x + 8, row.y + 6, 86, row.h - 12);
            self.share_thumbnail(c, thumb, index, 6.0);
            c.write(
                Area::new(thumb.right() + 14, row.y + 8, row.w - 150, 22),
                &source.title,
                14,
                TEXT,
                Weight::Semibold,
                Align::Left,
                false,
            );
            c.text(
                Area::new(thumb.right() + 14, row.y + 30, row.w - 150, 18),
                if source.monitor { "Écran" } else { "Application" },
                12,
                MUTED,
                false,
                false,
            );
            if hovered {
                c.icon(Area::new(row.right() - 30, row.y + (row.h - 18) / 2, 18, 18), Icon::Check, TEXT);
            }
            self.hits.push(Hit {
                area: visible,
                action,
            });
        }
        if order.is_empty() {
            c.text(content, "Aucune source disponible", 15, MUTED, false, true);
        }
        c.restore(saved);
        let footer = self.modal_footer(c, area);
        let by = footer.y + (footer.h - 36) / 2;
        self.styled_button(
            c,
            Area::new(area.x + 18, by, 178, 36),
            Some(Icon::Stop),
            "Arrêter le partage",
            Action::CaptureStop,
            Style::Secondary,
        );
        self.styled_button(
            c,
            Area::new(area.right() - 120, by, 102, 36),
            None,
            "Annuler",
            Action::Cancel,
            Style::Ghost,
        );
    }
    fn share_configuration(&mut self, c: &Canvas, area: Area) {
        c.round(area, 0x151515, 0x262626, 12);
        let inner = area.inset(16);
        self.share_scroll = self.share_scroll.clamp(0, (230 - inner.h).max(0));
        let top = inner.y - self.share_scroll;
        let first_hit = self.hits.len();
        let saved = c.clip(inner);
        let width = (inner.w - 16) / 3;
        let section = |c: &Canvas, y: i32, title: &str| {
            c.text(
                Area::new(inner.x, y, inner.w, 20),
                &title.to_uppercase(),
                12,
                MUTED,
                true,
                false,
            );
        };
        section(c, top, "Mode de streaming");
        let presets = [
            ("Équilibré", 0, crate::capture::Quality::default()),
            (
                "Fluidité",
                1,
                crate::capture::Quality {
                    height: 720,
                    fps: 60,
                },
            ),
            (
                "Texte",
                2,
                crate::capture::Quality {
                    height: 1080,
                    fps: 15,
                },
            ),
            (
                "Qualité max",
                3,
                crate::capture::Quality {
                    height: 1080,
                    fps: 60,
                },
            ),
        ];
        let preset_width = (inner.w - 24) / 4;
        for (index, (name, preset, quality)) in presets.into_iter().enumerate() {
            self.button(
                c,
                Area::new(inner.x + index as i32 * (preset_width + 8), top + 26, preset_width, 36),
                name,
                Action::CapturePreset(preset),
                self.share_quality == quality,
            );
        }
        let second = top + 78;
        section(c, second, "Résolution maximale");
        for (index, height) in [480, 720, 1080].into_iter().enumerate() {
            self.button(
                c,
                Area::new(inner.x + index as i32 * (width + 8), second + 26, width, 36),
                &format!("{height}p"),
                Action::CaptureResolution(height),
                self.share_quality.height == height,
            );
        }
        let third = second + 78;
        section(c, third, "Fréquence maximale");
        for (index, fps) in [15, 30, 60].into_iter().enumerate() {
            self.button(
                c,
                Area::new(inner.x + index as i32 * (width + 8), third + 26, width, 36),
                &format!("{fps} {}", crate::lang::pick("i/s", "fps")),
                Action::CaptureFps(fps),
                self.share_quality.fps == fps,
            );
        }
        c.restore(saved);
        for hit in &mut self.hits[first_hit..] {
            hit.area = hit.area.intersection(inner);
        }
    }

    fn dialog_buttons(&mut self, c: &Canvas, area: Area, confirm: &str) {
        let by = area.bottom() - 68 + (68 - 36) / 2;
        self.styled_button(
            c,
            Area::new(area.right() - 236, by, 92, 36),
            None,
            "Annuler",
            Action::Cancel,
            Style::Ghost,
        );
        self.button(
            c,
            Area::new(area.right() - 136, by, 118, 36),
            confirm,
            Action::Confirm,
            true,
        );
    }
    fn loading(&mut self, c: &Canvas) {
        let area = Area::new(
            self.rail,
            HEADER_HEIGHT,
            self.width - self.rail,
            self.height - HEADER_HEIGHT,
        );
        c.fill(area, BG);
        let cy = area.y + area.h / 2 - 40;
        let side = 72;
        let avatar = Area::new(area.x + (area.w - side) / 2, cy - side / 2, side, side);
        if let Some(profile) = self.current().cloned() {
            self.avatar_shape(c, avatar, &profile, side as f32 / 2.0, 0.0);
        } else if let Some(logo) = &self.logo {
            c.image(avatar, logo, side as f32 / 2.0);
        }
        let ring = Area::new(avatar.x - 9, avatar.y - 9, side + 18, side + 18);
        let error = self.page == Page::Error;
        if error {
            c.outline(ring, 0x3a3a3a, ring.w as f32 / 2.0);
        } else {
            c.arc(ring, 0.0, 360.0, 0x232323, 3.0);
            c.arc(ring, self.spinner, 100.0, TEXT, 3.0);
            self.spinner_area = Some(ring.inset(-4));
        }
        c.write(
            Area::new(area.x + 16, ring.bottom() + 18, area.w - 32, 30),
            if error {
                "Discord ne s'est pas ouvert"
            } else if self.busy {
                "Suppression du profil"
            } else {
                "Ouverture de Discord…"
            },
            20,
            TEXT,
            Weight::Bold,
            Align::Center,
            false,
        );
        let detail = if self.detail.is_empty() {
            "Connexion à discord.com".to_owned()
        } else {
            self.detail.clone()
        };
        c.text(
            Area::new(area.x + 16, ring.bottom() + 52, area.w - 32, 22),
            &detail,
            14,
            MUTED,
            false,
            true,
        );
        if error {
            self.styled_button(
                c,
                Area::new(area.x + (area.w - 140) / 2, ring.bottom() + 90, 140, 38),
                Some(Icon::Reload),
                "Réessayer",
                Action::Reload,
                Style::Primary,
            );
        }
    }
    /// Physical area to repaint: only the open popup once it has been drawn in full,
    /// so scrolling or hovering in it does not redraw the whole window every frame.
    fn repaint_area(&self) -> Option<RECT> {
        if self.popup == Popup::None
            || self.painted_popup != self.popup
            || self.tooltip_area.is_some()
            || self.press.is_some()
        {
            return None;
        }
        let r = self.popup_area()?.physical(self.scale);
        Some(RECT {
            left: r.left - 2,
            top: r.top - 2,
            right: r.right + 2,
            bottom: r.bottom + 2,
        })
    }
    fn draw(&mut self, c: &Canvas, dirty: &RECT) {
        self.animating = false;
        self.spinner_area = None;
        // Inside the open popup only: the rest of the back buffer is still current.
        if let Some(area) = self.repaint_area()
            && dirty.left >= area.left
            && dirty.top >= area.top
            && dirty.right <= area.right
            && dirty.bottom <= area.bottom
        {
            self.popup(c);
            self.press_ripple(c);
            self.publish_overlay();
            return;
        }
        self.painted_popup = self.popup;
        self.hits.clear();
        // The home banner sets it again if it still shows.
        self.festive_logo_spot = None;
        self.koi_area = None;
        let t0 = std::time::Instant::now();
        c.fill(Area::new(0, 0, self.width, self.height), BG);
        self.rail(c);
        let t1 = std::time::Instant::now();
        self.header(c);
        let t2 = std::time::Instant::now();
        if self.page == Page::Home {
            self.home(c);
        } else if self.page != Page::Ready {
            self.loading(c);
        }
        let t3 = std::time::Instant::now();
        perf::parts("rail / en-tete / page", &[t1 - t0, t2 - t1, t3 - t2]);
        self.popup(c);
        self.tooltip(c);
        self.press_ripple(c);
        self.publish_overlay();
        // La couche animée tourne même sous une fenêtre : sinon les carpes se
        // figent dès qu'un dialogue s'ouvre, ce qui se voit tout de suite.
        self.festive_live = (self.festive || self.koi_area.is_some()).then_some(true);
    }
    fn click(&mut self, x: i32, y: i32) {
        let found = self
            .hits
            .iter()
            .rev()
            .find(|hit| hit.area.contains(x, y))
            .map(|hit| (hit.area, hit.action.clone()));
        if let Some((area, _)) = found {
            self.press = Some((area, x, y, std::time::Instant::now()));
        }
        let action = found.map(|(_, action)| action);
        if let Some(action) = action {
            if action != Action::Radial {
                self.radial = false;
            }
            self.search_focus = action == Action::Search;
            self.select_all = false;
            self.activate(action);
        } else if self.popup != Popup::None
            && self.popup_area().is_some_and(|area| !area.contains(x, y))
        {
            self.dismiss_popup();
        } else {
            self.radial = false;
            self.search_focus = false;
        }
    }
    fn key(&mut self, key: u32) {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
        if ctrl && shift && key == u32::from(b'K') {
            if matches!(self.popup, Popup::Share | Popup::Permission) {
                self.dismiss_popup();
            }
            self.set_popup(Popup::Picker);
            return;
        }
        if key == 27 {
            self.radial = false;
            self.dismiss_popup();
            return;
        }
        if key == 13 {
            if self.popup != Popup::None {
                self.activate(Action::Confirm);
            } else if self.search_focus
                && let Some(p) = self.directory().first()
            {
                self.activate(Action::Open(p.id.clone()));
            }
            return;
        }
        if self.popup == Popup::Picker && matches!(key, 38 | 40) {
            let results = self.sorted(&self.picker_query);
            self.selected = if key == 38 {
                self.selected.saturating_sub(1)
            } else {
                (self.selected + 1).min(results.len().saturating_sub(1))
            };
            let groups = results
                .iter()
                .take(self.selected + 1)
                .map(category)
                .collect::<HashSet<_>>()
                .len() as i32;
            self.picker_scroll =
                (self.selected as i32 * PICKER_ROW + groups * GROUP_ROW - 120).max(0);
        }
        if ctrl && key == u32::from(b'A') && self.search_focus {
            self.select_all = true;
        }
        if ctrl
            && key == u32::from(b'V')
            && self.search_focus
            && let Some(text) = clipboard_text()
        {
            for character in text.chars().filter(|c| !c.is_control()).take(120) {
                self.modify_query(Some(character), false);
            }
        }
    }
    fn modify_query(&mut self, character: Option<char>, clear: bool) {
        if !self.search_focus {
            return;
        }
        let query = match self.popup {
            Popup::Picker => &mut self.picker_query,
            Popup::Rename => &mut self.edit_name,
            Popup::Proxy => &mut self.edit_proxy,
            Popup::None if self.page == Page::Home => &mut self.home_query,
            _ => return,
        };
        if self.select_all {
            query.clear();
            self.select_all = false;
            if character.is_none() {
                return;
            }
        }
        if clear {
            query.clear();
        } else if let Some(character) = character {
            if !character.is_control() && query.encode_utf16().count() < 120 {
                query.push(character);
            }
        } else {
            query.pop();
        }
        self.home_scroll = 0;
        self.picker_scroll = 0;
        self.selected = 0;
    }
    fn character(&mut self, unit: u16) {
        if unit == 8 {
            self.modify_query(None, false);
            return;
        }
        if matches!(unit, 0xd800..=0xdbff) {
            self.typing_surrogate = Some(unit);
            return;
        }
        let ch = if let Some(high) = self.typing_surrogate.take() {
            String::from_utf16(&[high, unit])
                .ok()
                .and_then(|s| s.chars().next())
        } else {
            char::from_u32(u32::from(unit))
        };
        if let Some(ch) = ch {
            if !ch.is_control() {
                self.modify_query(Some(ch), false);
            }
        }
    }
    fn scroll(&mut self, x: i32, delta: i32) {
        self.hover = None;
        let offset = if self.popup == Popup::Share {
            &mut self.share_scroll
        } else if self.popup == Popup::Picker {
            &mut self.picker_scroll
        } else if self.popup != Popup::None {
            return;
        } else if x < self.rail {
            &mut self.rail_scroll
        } else if self.page == Page::Home {
            &mut self.home_scroll
        } else {
            return;
        };
        *offset = (*offset - delta / 2).max(0);
    }
}

pub struct NativeShell {
    hwnd: HWND,
    state: Box<RefCell<Ui>>,
    _graphics: GdiPlus,
}
impl NativeShell {
    pub fn new(window: &Window, directory: PathBuf, proxy: EventLoopProxy<Event>) -> Result<Self> {
        let graphics = GdiPlus::start()?;
        let (requests, receiver) = mpsc::channel();
        let worker_proxy = proxy.clone();
        std::thread::spawn(move || avatar_worker(directory, worker_proxy, receiver));
        let scale = window.scale_factor();
        let size = window.inner_size().to_logical::<i32>(scale);
        let festive = christmas_season();
        let state = Box::new(RefCell::new(Ui {
            proxy,
            requests,
            pictures: HashMap::new(),
            requested: HashSet::new(),
            logo: Picture::decode(if festive { crate::LOGO_CHRISTMAS } else { crate::LOGO }, 256),
            profiles: Vec::new(),
            active: None,
            page: Page::Home,
            detail: String::new(),
            stereo: false,
            background: false,
            audio_input: None,
            busy: false,
            native_capture: true,
            sharp_camera: false,
            vencord: false,
            capturing: false,
            update: None,
            share_sources: Vec::new(),
            share_replacing: false,
            share_previews: HashMap::new(),
            share_settings: false,
            share_quality: crate::capture::Quality::default(),
            share_audio: true,
            share_selected: None,
            share_scroll: 0,
            permission_kind: None,
            permission_profile: String::new(),
            permission_request: String::new(),
            permission_remember: false,
            width: size.width,
            height: size.height,
            scale,
            rail: rail_width(f64::from(size.width)),
            popup: Popup::None,
            home_query: String::new(),
            filter: DirectoryFilter::All,
            koi_area: None,
            menu_profile: None,
            radial: false,
            press: None,
            picker_query: String::new(),
            edit_name: String::new(),
            edit_proxy: String::new(),
            proxy_error: false,
            support: SupportUi::Idle,
            search_focus: false,
            select_all: false,
            typing_surrogate: None,
            notice: String::new(),
            notice_festive: false,
            notice_invite: false,
            rail_scroll: 0,
            home_scroll: 0,
            picker_scroll: 0,
            selected: 0,
            hits: Vec::new(),
            hover: None,
            last_cutout: None,
            painted_popup: Popup::None,
            loaded: HashSet::new(),
            unread: HashMap::new(),
            animations: HashMap::new(),
            animating: false,
            last_step: None,
            spinner: 0.0,
            tooltip_area: None,
            spinner_area: None,
            festive,
            festive_clock: std::time::Instant::now(),
            tree: festive.then(|| Picture::decode(crate::CHRISTMAS_TREE, 840)).flatten(),
            festive_live: None,
            festive_logo_spot: None,
        }));
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: w!("AllcordsNativeShell"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassW(&class);
            let actual = window.inner_size();
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class.lpszClassName,
                w!("Allcords"),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                0,
                0,
                actual.width as i32,
                actual.height as i32,
                Some(HWND(window.hwnd() as _)),
                None,
                Some(instance),
                Some((&*state as *const RefCell<Ui>).cast()),
            )
            .context("Impossible de créer l'interface Windows native.")?;
            Ok(Self {
                hwnd,
                state,
                _graphics: graphics,
            })
        }
    }
    fn invalidate(&self) {
        SCENE_STALE.set(true);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
    pub fn update(&self, snapshot: ShellState<'_>) {
        let Ok(mut ui) = self.state.try_borrow_mut() else {
            return;
        };
        let active_changed = ui.active.as_deref() != snapshot.active;
        ui.profiles = snapshot.profiles.to_vec();
        if ui.profiles.is_empty() {
            ui.filter = DirectoryFilter::All;
            ui.home_query.clear();
        }
        ui.active = snapshot.active.map(str::to_owned);
        ui.page = snapshot.page;
        ui.detail = snapshot.detail.into();
        ui.stereo = snapshot.stereo.unwrap_or(false);
        ui.audio_input = snapshot.audio_input;
        ui.busy = snapshot.busy;
        ui.native_capture = snapshot.native_capture;
        ui.sharp_camera = snapshot.sharp_camera;
        ui.vencord = snapshot.vencord;
        ui.background = snapshot.background;
        ui.capturing = snapshot.capturing;
        ui.update = snapshot.update;
        ui.loaded = snapshot.loaded.into_iter().collect();
        ui.unread = snapshot.unread.into_iter().collect();
        if active_changed {
            ui.show_active_in_rail();
        }
        let urls: Vec<_> = ui
            .profiles
            .iter()
            .filter_map(|p| p.avatar.clone())
            .collect();
        for url in urls {
            if ui.requested.insert(url.clone()) {
                let _ = ui.requests.send(url);
            }
        }
        drop(ui);
        self.invalidate();
    }
    pub fn resize(&self, window: &Window) {
        let scale = window.scale_factor();
        let actual = window.inner_size();
        let size = actual.to_logical::<i32>(scale);
        {
            let Ok(mut ui) = self.state.try_borrow_mut() else {
            return;
        };
            ui.hover = None;
            ui.width = size.width;
            ui.height = size.height;
            ui.scale = scale;
            ui.rail = rail_width(f64::from(size.width));
            ui.publish_overlay();
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                actual.width as i32,
                actual.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.invalidate();
    }
    pub fn picker(&self) {
        let Ok(mut ui) = self.state.try_borrow_mut() else {
            return;
        };
        if matches!(ui.popup, Popup::Share | Popup::Permission) {
            ui.dismiss_popup();
        }
        ui.set_popup(Popup::Picker);
        drop(ui);
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        self.invalidate();
    }
    pub fn share_picker(
        &self,
        sources: Vec<crate::capture::Source>,
        replacing: bool,
        quality: Option<crate::capture::Quality>,
    ) {
        let Ok(mut ui) = self.state.try_borrow_mut() else {
            return;
        };
        ui.share_sources = sources;
        ui.share_replacing = replacing;
        if let Some(quality) = quality {
            ui.share_quality = quality;
        }
        ui.share_previews.clear();
        ui.share_settings = false;
        ui.share_selected = None;
        ui.share_scroll = 0;
        ui.set_popup(Popup::Share);
        drop(ui);
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        self.invalidate();
    }
    pub fn share_preview(&self, index: usize, frame: crate::capture::Frame) {
        let Ok(mut ui) = self.state.try_borrow_mut() else {
            return;
        };
        if ui.popup == Popup::Share && index < ui.share_sources.len() {
            ui.share_previews.insert(
                index,
                Picture {
                    width: frame.width as i32,
                    height: frame.height as i32,
                    bits: frame.pixels,
                    baked: RefCell::new(Vec::new()),
                },
            );
            drop(ui);
            self.invalidate();
        }
    }
    pub fn permission_dialog(
        &self,
        kind: crate::permissions::Kind,
        profile: String,
        request: String,
    ) {
        let Ok(mut ui) = self.state.try_borrow_mut() else {
            return;
        };
        ui.permission_kind = Some(kind);
        ui.permission_profile = profile;
        ui.permission_request = request;
        ui.permission_remember = false;
        ui.set_popup(Popup::Permission);
        drop(ui);
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        self.invalidate();
    }
    pub fn close_overlays(&self) {
        let Ok(mut ui) = self.state.try_borrow_mut() else {
            return;
        };
        // The app cleared its cutout: forget ours so a remaining tooltip is cut out again.
        ui.last_cutout = None;
        ui.dismiss_popup();
        drop(ui);
        self.invalidate();
    }
    /// The Christmas greeting, in English, shown once after an update in the season.
    pub fn festive_notice(&self, message: String) {
        self.notice(message);
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.notice_festive = true;
        }
        self.invalidate();
    }
    pub fn notice(&self, message: String) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        if matches!(state.popup, Popup::Permission | Popup::Share) {
            state.dismiss_popup();
        }
        state.notice_festive = false;
        state.notice_invite = false;
        state.notice = message;
        state.set_popup(Popup::Notice);
        drop(state);
        self.invalidate();
    }
    /// Invites the member to join the Allcords Discord, with a Join button beside Later.
    /// Shown once, the first time extensions are turned on.
    pub fn invite_notice(&self, message: String) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        if matches!(state.popup, Popup::Permission | Popup::Share) {
            state.dismiss_popup();
        }
        state.notice_festive = false;
        state.notice_invite = true;
        state.notice = message;
        state.set_popup(Popup::Notice);
        drop(state);
        self.invalidate();
    }
    /// The support share got its code (or could not start): shown in the support panel.
    pub fn support_result(&self, result: std::result::Result<String, String>) {
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.support = match result {
                Ok(code) => SupportUi::Active(code),
                Err(message) => SupportUi::Failed(message),
            };
        }
        self.invalidate();
    }
    /// The share ended: back to the starting point.
    pub fn support_idle(&self) {
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.support = SupportUi::Idle;
        }
        self.invalidate();
    }
    pub fn avatar_ready(&self, url: String, picture: Option<Picture>) {
        if let Some(picture) = picture {
            if let Ok(mut ui) = self.state.try_borrow_mut() {
                ui.pictures.insert(url, picture);
            }
            self.invalidate();
        }
    }
}
impl Drop for NativeShell {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        return LRESULT(1);
    }
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Ui>;
    if state.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let state = &*state;
    let invalidate = || {
        SCENE_STALE.set(true);
        let area = state.try_borrow().ok().and_then(|ui| ui.repaint_area());
        let _ = InvalidateRect(Some(hwnd), area.as_ref().map(|r| r as *const RECT), false);
    };
    let point = || {
        let scale = state.try_borrow().map_or(1.0, |ui| ui.scale);
        (
            ((lparam.0 as u16 as i16) as f64 / scale).round() as i32,
            (((lparam.0 >> 16) as u16 as i16) as f64 / scale).round() as i32,
        )
    };
    match message {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            if rect.right > 0 && rect.bottom > 0 {
                let buffer = back_buffer(dc, rect.right, rect.bottom);
                let (w, h) = (rect.right, rect.bottom);
                if let Some(buffer) = buffer {
                    let tick = FESTIVE_TICK.replace(false);
                    let mut blit = paint.rcPaint;
                    if let Ok(mut ui) = state.try_borrow_mut()
                        && let Some(canvas) = Canvas::new(buffer, ui.scale)
                    {
                        let scene = if ui.page == Page::Home || ui.festive { scene_buffer(dc, w, h) } else { None };
                        let started = std::time::Instant::now();
                        let dirty = paint.rcPaint;
                        if tick && !SCENE_STALE.get() && SCENE_READY.get() && ui.festive_live.is_some()
                            && let Some(scene) = scene
                        {
                            // Christmas frame: the still scene, then the moving layer on top.
                            if ui.page != Page::Ready {
                                let copy = std::time::Instant::now();
                                let _ = BitBlt(buffer, 0, 0, w, h, Some(scene), 0, 0, SRCCOPY);
                                perf::section(4, copy.elapsed());
                                ui.festive_overlay(&canvas);
                                blit = rect;
                            } else {
                                // Over Discord only the rail and the header show.
                                let rail = Area::new(0, 0, ui.rail, ui.height).physical(ui.scale);
                                let header = Area::new(ui.rail, 0, ui.width - ui.rail, HEADER_HEIGHT).physical(ui.scale);
                                for r in [rail, header] {
                                    let _ = BitBlt(buffer, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(scene), r.left, r.top, SRCCOPY);
                                }
                                ui.festive_overlay(&canvas);
                                let r = rail;
                                let _ = BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(buffer), r.left, r.top, SRCCOPY);
                                blit = header;
                            }
                        } else {
                            gp::GdipSetClipRectI(
                                canvas.graphics,
                                dirty.left,
                                dirty.top,
                                dirty.right - dirty.left,
                                dirty.bottom - dirty.top,
                                gp::CombineModeReplace,
                            );
                            ui.draw(&canvas, &dirty);
                            SCENE_STALE.set(false);
                            if ui.festive_live.is_some()
                                && let Some(scene) = scene
                            {
                                let (x, y) = (dirty.left, dirty.top);
                                let (dw, dh) = (dirty.right - dirty.left, dirty.bottom - dirty.top);
                                let full = dw >= w && dh >= h;
                                if full || SCENE_READY.get() {
                                    let _ = BitBlt(scene, x, y, dw, dh, Some(buffer), x, y, SRCCOPY);
                                    SCENE_READY.set(true);
                                    // Whole frame again: the snow must not be cut at the
                                    // edge of the part that changed.
                                    if !full {
                                        let _ = BitBlt(buffer, 0, 0, w, h, Some(scene), 0, 0, SRCCOPY);
                                    }
                                    gp::GdipResetClip(canvas.graphics);
                                    ui.festive_overlay(&canvas);
                                    blit = rect;
                                } else {
                                    // No still copy yet: paint everything next time.
                                    let _ = InvalidateRect(Some(hwnd), None, false);
                                }
                            } else {
                                SCENE_READY.set(false);
                            }
                        }
                        perf::record(started.elapsed(), &dirty);
                        if !ui.animating {
                            perf::animation_frame(false);
                        }
                        if ui.animating || ui.festive_live == Some(true) {
                            // L'orbe de l'accueil tourne à la cadence régulière de
                            // l'interface (≈72 i/s) : capée à 30 elle paraissait
                            // saccadée sur un écran haute fréquence. La neige des
                            // pages Discord garde ses 30 i/s, discrète et économe.
                            let capped = !ui.animating && ui.koi_area.is_none();
                            frames::start(hwnd, capped);
                            let _ = KillTimer(Some(hwnd), ANIMATION_TIMER);
                            let _ = KillTimer(Some(hwnd), FESTIVE_TIMER);
                        } else if ui.spinner_area.is_some() {
                            frames::stop();
                            let _ = KillTimer(Some(hwnd), FESTIVE_TIMER);
                            SetTimer(Some(hwnd), ANIMATION_TIMER, 33, None);
                        } else if ui.festive_live.is_some() {
                            frames::stop();
                            let _ = KillTimer(Some(hwnd), ANIMATION_TIMER);
                            SetTimer(Some(hwnd), FESTIVE_TIMER, 33, None);
                        } else {
                            frames::stop();
                            let _ = KillTimer(Some(hwnd), ANIMATION_TIMER);
                            let _ = KillTimer(Some(hwnd), FESTIVE_TIMER);
                        }
                    }
                    let _ = BitBlt(
                        dc,
                        blit.left,
                        blit.top,
                        blit.right - blit.left,
                        blit.bottom - blit.top,
                        Some(buffer),
                        blit.left,
                        blit.top,
                        SRCCOPY,
                    );
                }
            }
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = SetFocus(Some(hwnd));
            let (x, y) = point();
            if let Ok(mut ui) = state.try_borrow_mut() {
                ui.click(x, y);
            }
            invalidate();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = point();
            let Ok(mut ui) = state.try_borrow_mut() else {
                return LRESULT(0);
            };
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
            let hover = ui
                .hits
                .iter()
                .rev()
                .find(|hit| hit.area.contains(x, y))
                .cloned();
            if ui.hover != hover {
                ui.hover = hover;
                invalidate();
            }
            LRESULT(0)
        }
        WM_MOUSE_LEAVE => {
            if let Ok(mut ui) = state.try_borrow_mut()
                && ui.hover.take().is_some()
            {
                invalidate();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let mut pt = windows::Win32::Foundation::POINT {
                x: lparam.0 as u16 as i16 as i32,
                y: (lparam.0 >> 16) as u16 as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            if let Ok(mut ui) = state.try_borrow_mut() {
                let scale = ui.scale;
                ui.scroll(
                    (f64::from(pt.x) / scale) as i32,
                    (wparam.0 >> 16) as u16 as i16 as i32,
                );
            }
            invalidate();
            LRESULT(0)
        }
        WM_FRAME => {
            frames::taken();
            FRAME_TIME.set(Some(std::time::Instant::now()));
            let festive_only = match state.try_borrow_mut() {
                Ok(mut ui) => {
                    let moved = ui.step_animations();
                    let still = !moved && !ui.animating && ui.spinner_area.is_none();
                    // Rien d'autre ne bouge : la page en cache, puis seulement
                    // la couche animée par-dessus (carpes, neige). L'accueil
                    // n'a plus à se redessiner entier à chaque image, ce qui
                    // le limitait à quinze images par seconde.
                    still && ui.festive_live.is_some()
                }
                Err(_) => false,
            };
            perf::animation_frame(true);
            if festive_only {
                if IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                    // Minimized or in the tray: no frames until the window paints again.
                    frames::stop();
                } else {
                    FESTIVE_TICK.set(true);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    let _ = UpdateWindow(hwnd);
                }
            } else {
                invalidate();
            }
            // Draw now, right after the refresh, so the frame makes the next one.
            let _ = UpdateWindow(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == FESTIVE_TIMER => {
            if IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                let _ = KillTimer(Some(hwnd), FESTIVE_TIMER);
            } else {
                FESTIVE_TICK.set(true);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ANIMATION_TIMER => {
            let spinner_only = match state.try_borrow_mut() {
                Ok(mut ui) => {
                    let moved = ui.step_animations() || ui.animating;
                    (!moved).then(|| ui.spinner_area.map(|a| a.physical(ui.scale))).flatten()
                }
                Err(_) => None,
            };
            match spinner_only {
                Some(rect) => {
                    let _ = InvalidateRect(Some(hwnd), Some(&rect), false);
                }
                None => invalidate(),
            }
            LRESULT(0)
        }
        WM_SETCURSOR if (lparam.0 & 0xffff) as u32 == HTCLIENT => {
            let mut pt = windows::Win32::Foundation::POINT::default();
            let cursor = if GetCursorPos(&mut pt).is_ok()
                && ScreenToClient(hwnd, &mut pt).as_bool()
                && let Ok(ui) = state.try_borrow()
            {
                let (x, y) = (
                    (f64::from(pt.x) / ui.scale).round() as i32,
                    (f64::from(pt.y) / ui.scale).round() as i32,
                );
                match ui.hits.iter().rev().find(|hit| hit.area.contains(x, y)) {
                    Some(hit) if hit.action == Action::Search => IDC_IBEAM,
                    Some(_) => IDC_HAND,
                    None => IDC_ARROW,
                }
            } else {
                IDC_ARROW
            };
            if let Ok(cursor) = LoadCursorW(None, cursor) {
                SetCursor(Some(cursor));
            }
            LRESULT(1)
        }
        WM_KEYDOWN => {
            if let Ok(mut ui) = state.try_borrow_mut() {
                ui.key(wparam.0 as u32);
            }
            invalidate();
            LRESULT(0)
        }
        WM_CHAR => {
            if let Ok(mut ui) = state.try_borrow_mut() {
                ui.character(wparam.0 as u16);
            }
            invalidate();
            LRESULT(0)
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}
