//! Native, explicitly selected Windows Graphics Capture sessions.
#![allow(unsafe_op_in_unsafe_fn)]

use crate::Event;
use anyhow::{Context, Result, ensure};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tao::event_loop::EventLoopProxy;
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, RECT},
        Graphics::Dxgi::Common::{
            DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
        },
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Dxgi::IDXGIDevice,
            Gdi::{self as gdi, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
        },
        Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
            GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible,
        },
    },
    core::{BOOL, Interface, factory},
};

#[derive(Clone, Debug)]
pub struct Source {
    pub title: String,
    pub monitor: bool,
    handle: isize,
    process: u32,
}

impl Source {
    pub fn surface(&self) -> &'static str {
        if self.monitor { "monitor" } else { "window" }
    }
}

pub fn sources() -> Vec<Source> {
    unsafe extern "system" fn window(hwnd: HWND, data: LPARAM) -> BOOL {
        let result = &mut *(data.0 as *mut Vec<Source>);
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }
        let length = GetWindowTextLengthW(hwnd);
        if length > 0 {
            let mut text = vec![0u16; length.min(512) as usize + 1];
            let copied = GetWindowTextW(hwnd, &mut text);
            let title = String::from_utf16_lossy(&text[..copied.max(0) as usize]);
            if !title.trim().is_empty() {
                result.push(Source {
                    title,
                    monitor: false,
                    handle: hwnd.0 as isize,
                    process: {
                        let mut process = 0;
                        GetWindowThreadProcessId(hwnd, Some(&mut process));
                        process
                    },
                });
            }
        }
        BOOL(1)
    }
    unsafe extern "system" fn monitor(
        handle: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let result = &mut *(data.0 as *mut Vec<Source>);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(handle, &mut info).as_bool() {
            let number = result.len() + 1;
            let r = info.rcMonitor;
            result.push(Source {
                title: format!(
                    "Écran {number}  •  {} × {}",
                    r.right - r.left,
                    r.bottom - r.top
                ),
                monitor: true,
                handle: handle.0 as isize,
                process: 0,
            });
        }
        BOOL(1)
    }
    let mut displays: Vec<Source> = Vec::new();
    let mut windows: Vec<Source> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(monitor),
            LPARAM((&mut displays as *mut Vec<Source>) as isize),
        );
        let _ = EnumWindows(
            Some(window),
            LPARAM((&mut windows as *mut Vec<Source>) as isize),
        );
    }
    windows.sort_by_key(|s| s.title.to_lowercase());
    displays.extend(windows);
    displays
}

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// NV12 (Y plane then interleaved UV, 1.5 bytes a pixel) instead of BGRA.
    pub nv12: bool,
}

/// Thumbnails are generated locally and retained only while the chooser is open.
pub struct PreviewJob(Arc<AtomicBool>);
impl Drop for PreviewJob {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
pub fn previews(sources: Vec<Source>, key: Key, proxy: EventLoopProxy<Event>) -> PreviewJob {
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker = cancelled.clone();
    let _ = std::thread::Builder::new().name("allcords-previews".into()).spawn(move || {
        for (index, source) in sources.into_iter().take(40).enumerate() {
            if worker.load(Ordering::Acquire) {
                break;
            }
            if let Some(frame) = unsafe { preview(&source) } {
                if worker.load(Ordering::Acquire) {
                    break;
                }
                let _ = proxy.send_event(Event::CapturePreview(key.clone(), index, frame));
            }
        }
    });
    PreviewJob(cancelled)
}

struct Dib {
    dc: HDC,
    bitmap: gdi::HBITMAP,
    old: gdi::HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}
impl Dib {
    unsafe fn new(screen: HDC, width: i32, height: i32) -> Option<Self> {
        if width < 2
            || height < 2
            || width > 8192
            || height > 8192
            || i64::from(width) * i64::from(height) > 20_000_000
        {
            return None;
        }
        let dc = gdi::CreateCompatibleDC(Some(screen));
        if dc.0.is_null() {
            return None;
        }
        let info = gdi::BITMAPINFO {
            bmiHeader: gdi::BITMAPINFOHEADER {
                biSize: size_of::<gdi::BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: gdi::BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = match gdi::CreateDIBSection(
            Some(screen),
            &info,
            gdi::DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        ) {
            Ok(bitmap) => bitmap,
            Err(_) => {
                let _ = gdi::DeleteDC(dc);
                return None;
            }
        };
        let old = gdi::SelectObject(dc, bitmap.into());
        Some(Self {
            dc,
            bitmap,
            old,
            bits: bits.cast(),
            width,
            height,
        })
    }
    unsafe fn frame(&self) -> Option<Frame> {
        let bytes =
            std::slice::from_raw_parts(self.bits, self.width as usize * self.height as usize * 4);
        let mut rgba = bytes.to_vec();
        if !rgba
            .chunks_exact(4)
            .any(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
        {
            return None;
        }
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let image = image::RgbaImage::from_raw(self.width as u32, self.height as u32, rgba)?;
        let image = image::DynamicImage::ImageRgba8(image)
            .resize(360, 220, image::imageops::FilterType::Triangle)
            .to_rgba8();
        let (width, height) = image.dimensions();
        let mut pixels = image.into_raw();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Some(Frame {
            width,
            height,
            pixels,
            nv12: false,
        })
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            gdi::SelectObject(self.dc, self.old);
            let _ = gdi::DeleteObject(self.bitmap.into());
            let _ = gdi::DeleteDC(self.dc);
        }
    }
}
unsafe fn preview(source: &Source) -> Option<Frame> {
    let screen = gdi::GetDC(None);
    if screen.0.is_null() {
        return None;
    }
    let result = (|| {
        if source.monitor {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(HMONITOR(source.handle as *mut _), &mut info).as_bool() {
                return None;
            }
            let r = info.rcMonitor;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if w <= 0 || h <= 0 {
                return None;
            }
            let scale = (360.0 / f64::from(w)).min(220.0 / f64::from(h)).min(1.0);
            let dest = Dib::new(
                screen,
                (f64::from(w) * scale) as i32,
                (f64::from(h) * scale) as i32,
            )?;
            gdi::SetStretchBltMode(dest.dc, gdi::HALFTONE);
            let _ = gdi::SetBrushOrgEx(dest.dc, 0, 0, None);
            if gdi::StretchBlt(
                dest.dc,
                0,
                0,
                dest.width,
                dest.height,
                Some(screen),
                r.left,
                r.top,
                w,
                h,
                gdi::SRCCOPY,
            )
            .as_bool()
            {
                dest.frame()
            } else {
                None
            }
        } else {
            let hwnd = HWND(source.handle as *mut _);
            let mut process = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut process));
            // No thumbnail of Allcords' own window: rendering its WebView2 content from
            // this worker thread is unsafe. The window stays selectable.
            if process != source.process
                || process == windows::Win32::System::Threading::GetCurrentProcessId()
                || !IsWindowVisible(hwnd).as_bool()
                || IsHungAppWindow(hwnd).as_bool()
            {
                return None;
            }
            let mut r = RECT::default();
            GetWindowRect(hwnd, &mut r).ok()?;
            let dib = Dib::new(screen, r.right - r.left, r.bottom - r.top)?;
            if PrintWindow(hwnd, dib.dc, PRINT_WINDOW_FLAGS(2)).as_bool() {
                dib.frame()
            } else {
                None
            }
        }
    })();
    gdi::ReleaseDC(None, screen);
    result
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    pub height: u32,
    pub fps: u32,
}
impl Default for Quality {
    fn default() -> Self {
        Self {
            height: 720,
            fps: 30,
        }
    }
}
impl Quality {
    pub fn valid(self) -> bool {
        matches!(self.height, 480 | 720 | 1080) && matches!(self.fps, 15 | 30 | 60)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub profile: String,
    pub generation: u64,
    pub request: String,
}

/// Appends one diagnostic line to %LOCALAPPDATA%\\Allcords\\stream.log (local only,
/// never uploaded). The file restarts once it passes 2 MB.
pub fn stream_log(line: &str) {
    let Some(folder) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let path = std::path::PathBuf::from(folder).join("Allcords").join("stream.log");
    let restart = std::fs::metadata(&path).is_ok_and(|m| m.len() > 2 * 1024 * 1024);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_millis())
        .unwrap_or_default();
    let mut options = std::fs::OpenOptions::new();
    options.create(true);
    if restart {
        options.write(true).truncate(true);
    } else {
        options.append(true);
    }
    if let Ok(mut file) = options.open(path) {
        use std::io::Write;
        // One single write: the capture, audio and interface threads all log here,
        // and `writeln!` would cut the line into several writes that interleave.
        let _ = file.write_all(format!("[{stamp}] {line}\n").as_bytes());
    }
}

/// Wakes the capture thread when a frame arrives or Discord takes the last one.
type Signal = Arc<(Mutex<bool>, Condvar)>;

fn wake(signal: &Signal) {
    let (flag, condvar) = &**signal;
    if let Ok(mut set) = flag.lock() {
        *set = true;
    }
    condvar.notify_one();
}

pub struct Capture {
    stop: Arc<AtomicBool>,
    waiting: Arc<AtomicBool>,
    signal: Signal,
    /// Highest output height Discord's bitrate allows right now (0: no limit).
    height_limit: Arc<std::sync::atomic::AtomicU32>,
    /// Highest frame rate Discord sends right now (0: no limit).
    fps_limit: Arc<std::sync::atomic::AtomicU32>,
}
impl Capture {
    pub fn start(source: Source, key: Key, quality: Quality, proxy: EventLoopProxy<Event>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let waiting = Arc::new(AtomicBool::new(false));
        let signal: Signal = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_stop = stop.clone();
        let worker_waiting = waiting.clone();
        let worker_signal = signal.clone();
        let height_limit = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let worker_limit = height_limit.clone();
        let fps_limit = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let worker_fps = fps_limit.clone();
        let spawned = std::thread::Builder::new().name("allcords-capture".into()).spawn(move || {
            let result = run(
                &source,
                &key,
                quality,
                &proxy,
                &worker_stop,
                &worker_waiting,
                &worker_signal,
                &worker_limit,
                &worker_fps,
            );
            let _ = proxy.send_event(Event::CaptureEnded(
                key,
                result.err().map(|e| e.to_string()),
            ));
        });
        if spawned.is_err() {
            stream_log("capture: thread non démarré");
        }
        Self {
            stop,
            waiting,
            signal,
            height_limit,
            fps_limit,
        }
    }
    pub fn limit(&self, height: u32, fps: u32) {
        self.height_limit.store(height, Ordering::Release);
        self.fps_limit.store(fps, Ordering::Release);
    }
    pub fn acknowledge(&self) {
        self.waiting.store(false, Ordering::Release);
        wake(&self.signal);
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        wake(&self.signal);
    }
}

struct Apartment;
impl Apartment {
    fn start() -> Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

fn target_size(width: u32, height: u32, quality: Quality) -> (u32, u32) {
    let scale = (f64::from(quality.height * 16 / 9) / f64::from(width))
        .min(f64::from(quality.height) / f64::from(height))
        .min(1.0);
    (
        ((f64::from(width) * scale) as u32).max(2) & !1,
        ((f64::from(height) * scale) as u32).max(2) & !1,
    )
}

/// For each output column (or row): the two source samples and the weight of the
/// second one, out of 256 — a bilinear filter sampling at pixel centers.
fn taps(source: u32, output: u32) -> Vec<(usize, usize, u32)> {
    let ratio = f64::from(source) / f64::from(output);
    (0..output)
        .map(|index| {
            let position = ((f64::from(index) + 0.5) * ratio - 0.5).max(0.0);
            let first = (position.floor() as u32).min(source - 1);
            let second = (first + 1).min(source - 1);
            let weight = ((position - f64::from(first)) * 256.0).round().clamp(0.0, 256.0) as u32;
            (first as usize, second as usize, weight)
        })
        .collect()
}

/// Resizes a BGRA image with bilinear filtering (smooth text and edges, unlike
/// picking the nearest pixel). Copies rows as they are when no resize is needed.
fn scale_bgra(source: &[u8], pitch: usize, width: u32, height: u32, out_w: u32, out_h: u32) -> Vec<u8> {
    let row_bytes = out_w as usize * 4;
    let mut pixels = vec![0u8; row_bytes * out_h as usize];
    if out_w == width && out_h == height {
        for (y, dst) in pixels.chunks_exact_mut(row_bytes).enumerate() {
            dst.copy_from_slice(&source[y * pitch..y * pitch + row_bytes]);
        }
        return pixels;
    }
    let columns = taps(width, out_w);
    let rows = taps(height, out_h);
    for (dst, &(top, bottom, wy)) in pixels.chunks_exact_mut(row_bytes).zip(rows.iter()) {
        let upper = &source[top * pitch..];
        let lower = &source[bottom * pitch..];
        for (pixel, &(left, right, wx)) in dst.chunks_exact_mut(4).zip(columns.iter()) {
            let (l, r) = (left * 4, right * 4);
            for c in 0..4 {
                let a = u32::from(upper[l + c]) * (256 - wx) + u32::from(upper[r + c]) * wx;
                let b = u32::from(lower[l + c]) * (256 - wx) + u32::from(lower[r + c]) * wx;
                pixel[c] = ((a * (256 - wy) + b * wy + 32768) >> 16) as u8;
            }
        }
    }
    pixels
}

/// Scales a captured frame and converts it to NV12 on the graphics card, with the
/// Direct3D 11 video processor that every GPU driver provides (NVIDIA, AMD, Intel).
/// NV12 is 2.7 times smaller than BGRA and is what the H.264 encoder consumes.
struct GpuConverter {
    source: (u32, u32),
    output: (u32, u32),
    video_context: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    input: ID3D11Texture2D,
    input_view: ID3D11VideoProcessorInputView,
    output_view: ID3D11VideoProcessorOutputView,
    target: ID3D11Texture2D,
    staging: ID3D11Texture2D,
}

impl GpuConverter {
    unsafe fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        source: (u32, u32),
        output: (u32, u32),
        fps: u32,
    ) -> Result<Self> {
        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext = context.cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: source.0,
            InputHeight: source.1,
            OutputFrameRate: rate,
            OutputWidth: output.0,
            OutputHeight: output.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
        };
        let enumerator = video_device.CreateVideoProcessorEnumerator(&content)?;
        let output_support = enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_NV12)?;
        let input_support = enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM)?;
        ensure!(
            output_support & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32 != 0
                && input_support & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32 != 0,
            "Conversion vidéo non prise en charge par la carte graphique."
        );
        let processor = video_device.CreateVideoProcessor(&enumerator, 0)?;
        let texture = |width: u32, height: u32, format, usage, bind: u32, cpu: u32| -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: usage,
                BindFlags: bind,
                CPUAccessFlags: cpu,
                MiscFlags: 0,
            };
            let mut texture = None;
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            texture.context("Texture vidéo indisponible.")
        };
        let input = texture(
            source.0,
            source.1,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            0,
        )?;
        let target = texture(
            output.0,
            output.1,
            DXGI_FORMAT_NV12,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET.0 as u32,
            0,
        )?;
        let staging = texture(
            output.0,
            output.1,
            DXGI_FORMAT_NV12,
            D3D11_USAGE_STAGING,
            0,
            D3D11_CPU_ACCESS_READ.0 as u32,
        )?;
        let input_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let mut input_view = None;
        video_device.CreateVideoProcessorInputView(&input, &enumerator, &input_desc, Some(&mut input_view))?;
        let output_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let mut output_view = None;
        video_device.CreateVideoProcessorOutputView(&target, &enumerator, &output_desc, Some(&mut output_view))?;
        // Screen pixels are full-range sRGB; H.264 expects studio-range BT.709.
        if let Ok(context1) = video_context.cast::<ID3D11VideoContext1>() {
            context1.VideoProcessorSetStreamColorSpace1(&processor, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            context1.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
        }
        video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
        video_context.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        let full = RECT {
            left: 0,
            top: 0,
            right: output.0 as i32,
            bottom: output.1 as i32,
        };
        video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&full));
        video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&full));
        Ok(Self {
            source,
            output,
            video_context,
            processor,
            input,
            input_view: input_view.context("Vue d'entrée indisponible.")?,
            output_view: output_view.context("Vue de sortie indisponible.")?,
            target,
            staging,
        })
    }

    /// `width` x `height` is the content inside the (possibly larger) texture.
    unsafe fn convert(
        &self,
        context: &ID3D11DeviceContext,
        texture: &ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<Frame> {
        context.CopyResource(&self.input, texture);
        let content = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        self.video_context
            .VideoProcessorSetStreamSourceRect(&self.processor, 0, true, Some(&content));
        let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: std::mem::ManuallyDrop::new(Some(self.input_view.clone())),
            ..Default::default()
        }];
        let blt = self
            .video_context
            .VideoProcessorBlt(&self.processor, &self.output_view, 0, &streams);
        std::mem::ManuallyDrop::drop(&mut streams[0].pInputSurface);
        blt?;
        context.CopyResource(&self.staging, &self.target);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let (w, h) = (self.output.0 as usize, self.output.1 as usize);
        let pitch = mapped.RowPitch as usize;
        let base = mapped.pData as *const u8;
        let mut pixels = vec![0u8; w * h * 3 / 2];
        let (luma, chroma) = pixels.split_at_mut(w * h);
        for (y, row) in luma.chunks_exact_mut(w).enumerate() {
            row.copy_from_slice(std::slice::from_raw_parts(base.add(y * pitch), w));
        }
        // The UV plane follows the Y plane, one row of UV for every two rows of Y.
        let uv = base.add(pitch * h);
        for (y, row) in chroma.chunks_exact_mut(w).enumerate() {
            row.copy_from_slice(std::slice::from_raw_parts(uv.add(y * pitch), w));
        }
        context.Unmap(&self.staging, 0);
        Ok(Frame {
            width: self.output.0,
            height: self.output.1,
            pixels,
            nv12: true,
        })
    }
}

/// The GPU path while it works; the CPU path from the first failure on.
#[derive(Default)]
struct Converter {
    gpu: Option<GpuConverter>,
    failed: bool,
}

/// Reads a captured texture as a frame of the chosen quality: NV12 from the GPU
/// when the video processor is available, otherwise BGRA scaled on the CPU.
unsafe fn convert_frame(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    width: u32,
    height: u32,
    staging: &mut Option<(u32, u32, ID3D11Texture2D)>,
    converter: &mut Converter,
    quality: Quality,
) -> Result<Frame> {
    if !converter.failed {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        let (width, height) = (width.min(desc.Width), height.min(desc.Height));
        let output = target_size(width, height, quality);
        let source = (desc.Width, desc.Height);
        if converter
            .gpu
            .as_ref()
            .is_none_or(|gpu| gpu.source != source || gpu.output != output)
        {
            converter.gpu = None;
            match GpuConverter::new(device, context, source, output, quality.fps) {
                Ok(gpu) => converter.gpu = Some(gpu),
                Err(error) => {
                    stream_log(&format!("capture: conversion GPU indisponible ({error}), passage au processeur"));
                    converter.failed = true;
                }
            }
        }
        if let Some(gpu) = converter.gpu.as_ref() {
            match gpu.convert(context, texture, width, height) {
                Ok(frame) => return Ok(frame),
                Err(error) => {
                    stream_log(&format!("capture: conversion GPU en échec ({error}), passage au processeur"));
                    converter.gpu = None;
                    converter.failed = true;
                }
            }
        }
    }
    read_frame(device, context, texture, width, height, staging, quality)
}

unsafe fn read_frame(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    width: u32,
    height: u32,
    staging: &mut Option<(u32, u32, ID3D11Texture2D)>,
    quality: Quality,
) -> Result<Frame> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    texture.GetDesc(&mut desc);
    let width = width.min(desc.Width);
    let height = height.min(desc.Height);
    ensure!(
        width >= 2 && height >= 2 && width <= 16384 && height <= 16384,
        "Dimensions de capture invalides."
    );
    if staging
        .as_ref()
        .is_none_or(|(w, h, _)| *w != desc.Width || *h != desc.Height)
    {
        let mut copy = desc;
        copy.Usage = D3D11_USAGE_STAGING;
        copy.BindFlags = 0;
        copy.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        copy.MiscFlags = 0;
        let mut buffer = None;
        device.CreateTexture2D(&copy, None, Some(&mut buffer))?;
        *staging = Some((
            desc.Width,
            desc.Height,
            buffer.context("Texture de lecture indisponible.")?,
        ));
    }
    let buffer = &staging.as_ref().expect("staging allocated").2;
    context.CopyResource(buffer, texture);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    context.Map(buffer, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
    let (out_w, out_h) = target_size(width, height, quality);
    let pitch = mapped.RowPitch as usize;
    let source = std::slice::from_raw_parts(
        mapped.pData as *const u8,
        pitch * (height as usize - 1) + width as usize * 4,
    );
    let pixels = scale_bgra(source, pitch, width, height, out_w, out_h);
    context.Unmap(buffer, 0);
    Ok(Frame {
        width: out_w,
        height: out_h,
        pixels,
        nv12: false,
    })
}

/// Time between frames: the chosen rate, or Discord's lower limit (0: none).
fn pace(chosen: u32, limit: u32) -> Duration {
    let rate = if limit == 0 { chosen } else { chosen.min(limit) }.max(1);
    Duration::from_micros(1_000_000 / u64::from(rate))
}

fn run(
    source: &Source,
    key: &Key,
    quality: Quality,
    proxy: &EventLoopProxy<Event>,
    stop: &Arc<AtomicBool>,
    waiting: &AtomicBool,
    signal: &Signal,
    height_limit: &std::sync::atomic::AtomicU32,
    fps_limit: &std::sync::atomic::AtomicU32,
) -> Result<()> {
    let _apartment = Apartment::start()?;
    ensure!(quality.valid(), "Qualité de capture invalide.");
    ensure!(
        GraphicsCaptureSession::IsSupported()?,
        "Capture native non prise en charge."
    );
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let item: GraphicsCaptureItem = unsafe {
        if source.monitor {
            interop.CreateForMonitor(HMONITOR(source.handle as *mut _))?
        } else {
            let hwnd = HWND(source.handle as *mut _);
            let mut process = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut process));
            ensure!(
                IsWindow(Some(hwnd)).as_bool()
                    && IsWindowVisible(hwnd).as_bool()
                    && source.process == process,
                "Cette fenêtre n'est plus disponible."
            );
            interop.CreateForWindow(hwnd)?
        }
    };
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    let device = device.context("Périphérique graphique indisponible.")?;
    let context = context.context("Contexte graphique indisponible.")?;
    let dxgi = device.cast::<IDXGIDevice>()?;
    let direct: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
    let mut size = item.Size()?;
    ensure!(
        size.Width >= 2 && size.Height >= 2,
        "La source de capture est trop petite."
    );
    let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&direct, format, 3, size)?;
    let session = pool.CreateCaptureSession(&item)?;
    let closed = stop.clone();
    let token = item.Closed(&TypedEventHandler::new(move |_, _| {
        closed.store(true, Ordering::Release);
        Ok(())
    }))?;
    let arrived = signal.clone();
    let arrivals = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counted = arrivals.clone();
    let frame_token = pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
        counted.fetch_add(1, Ordering::Relaxed);
        wake(&arrived);
        Ok(())
    }))?;
    stream_log(&format!(
        "capture: début {} {}x{} -> {}p {} i/s",
        source.surface(),
        size.Width,
        size.Height,
        quality.height,
        quality.fps
    ));
    session.StartCapture()?;
    let result = (|| -> Result<()> {
        let mut staging = None;
        let mut converter = Converter::default();
        let mut interval;
        // Accept a frame slightly early so a source at the same rate is not halved.
        let slack = Duration::from_millis(3);
        let mut next = Instant::now();
        let mut blocked = None;
        let started = Instant::now();
        let mut sent = false;
        let mut held: Option<Direct3D11CaptureFrame> = None;
        // Diagnostics, written to stream.log every two seconds.
        let mut report = Instant::now();
        let (mut sent_count, mut read_total, mut ack_total, mut acks) = (0u32, Duration::ZERO, Duration::ZERO, 0u32);
        let mut sent_at: Option<Instant> = None;
        let mut last_size = (0u32, 0u32);
        while !stop.load(Ordering::Acquire) {
            if let Some(at) = sent_at
                && !waiting.load(Ordering::Acquire)
            {
                ack_total += at.elapsed();
                acks += 1;
                sent_at = None;
            }
            if report.elapsed() >= Duration::from_secs(2) {
                let seconds = report.elapsed().as_secs_f64();
                let arrived = arrivals.swap(0, Ordering::Relaxed);
                stream_log(&format!(
                    "capture: windows {:.0} i/s, envoyées {:.0} i/s, sortie {}x{} {}, lecture {:.1} ms, confirmation page {:.1} ms",
                    f64::from(arrived) / seconds,
                    f64::from(sent_count) / seconds,
                    last_size.0,
                    last_size.1,
                    if converter.gpu.is_some() { "NV12 (GPU)" } else { "BGRA (CPU)" },
                    read_total.as_secs_f64() * 1000.0 / f64::from(sent_count.max(1)),
                    ack_total.as_secs_f64() * 1000.0 / f64::from(acks.max(1)),
                ));
                report = Instant::now();
                (sent_count, read_total, ack_total, acks) = (0, Duration::ZERO, Duration::ZERO, 0);
            }
            ensure!(
                sent || started.elapsed() < Duration::from_secs(12),
                "Aucune image reçue de la source choisie."
            );
            if waiting.load(Ordering::Acquire) {
                let since = blocked.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(10) {
                    break;
                }
            } else {
                blocked = None;
            }
            interval = pace(quality.fps, fps_limit.load(Ordering::Acquire));
            // Keep only the newest frame: an older one would add latency.
            while let Ok(frame) = pool.TryGetNextFrame() {
                if let Some(old) = held.replace(frame) {
                    let _ = old.Close();
                }
            }
            let now = Instant::now();
            let mut ready = false;
            if let Some(frame) = held.as_ref() {
                let actual = frame.ContentSize()?;
                if actual.Width != size.Width || actual.Height != size.Height {
                    if let Some(old) = held.take() {
                        let _ = old.Close();
                    }
                    if actual.Width >= 2 && actual.Height >= 2 {
                        size = actual;
                        pool.Recreate(&direct, format, 3, size)?;
                    }
                    continue;
                }
                ready = !waiting.load(Ordering::Acquire) && now + slack >= next;
            }
            if ready {
                let frame = held.take().expect("frame held");
                let surface = frame.Surface()?;
                let texture: ID3D11Texture2D = unsafe {
                    surface
                        .cast::<IDirect3DDxgiInterfaceAccess>()?
                        .GetInterface()?
                };
                let reading = Instant::now();
                let limit = height_limit.load(Ordering::Acquire);
                let effective = Quality {
                    height: if limit == 0 { quality.height } else { quality.height.min(limit) },
                    fps: quality.fps,
                };
                let frame_data = unsafe {
                    convert_frame(
                        &device,
                        &context,
                        &texture,
                        size.Width as u32,
                        size.Height as u32,
                        &mut staging,
                        &mut converter,
                        effective,
                    )
                };
                let _ = frame.Close();
                let frame_data = frame_data?;
                read_total += reading.elapsed();
                last_size = (frame_data.width, frame_data.height);
                waiting.store(true, Ordering::Release);
                if proxy
                    .send_event(Event::CaptureFrame(key.clone(), frame_data))
                    .is_err()
                {
                    break;
                }
                sent = true;
                sent_count += 1;
                sent_at = Some(Instant::now());
                // Fixed cadence; restart it when it fell more than a frame behind.
                next = if now.saturating_duration_since(next) > interval {
                    now + interval
                } else {
                    next + interval
                };
                continue;
            }
            // Sleep until a new frame, Discord's acknowledgement, or the next slot.
            let timeout = if held.is_some() && !waiting.load(Ordering::Acquire) {
                next.saturating_duration_since(now).max(Duration::from_millis(1))
            } else {
                Duration::from_millis(100)
            };
            let (flag, condvar) = &**signal;
            let mut set = flag.lock().unwrap_or_else(|e| e.into_inner());
            if !*set {
                set = condvar
                    .wait_timeout(set, timeout)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            *set = false;
        }
        if let Some(frame) = held.take() {
            let _ = frame.Close();
        }
        Ok(())
    })();
    // Unhook FrameArrived while the pool is still open: removing it from a closed
    // pool makes Windows throw inside a noexcept call, which aborts the process.
    let _ = pool.RemoveFrameArrived(frame_token);
    let _ = session.Close();
    let _ = pool.Close();
    stream_log(&format!(
        "capture: fin ({})",
        match &result {
            Ok(()) => "normale".to_string(),
            Err(error) => error.to_string(),
        }
    ));
    let _ = item.RemoveClosed(token);
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_capture_follows_the_rate_discord_sends() {
        use std::time::Duration;
        assert_eq!(super::pace(60, 0), Duration::from_micros(16_666));
        assert_eq!(super::pace(60, 30), Duration::from_micros(33_333));
        // A limit above the chosen rate does not speed the capture up.
        assert_eq!(super::pace(30, 60), Duration::from_micros(33_333));
    }
    use super::*;
    #[test]
    fn gpu_converter_produces_studio_range_nv12() {
        unsafe {
            let mut device = None;
            let mut context = None;
            if D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .is_err()
            {
                eprintln!("pas de carte graphique: test ignoré");
                return;
            }
            let (device, context) = (device.unwrap(), context.unwrap());
            // 64x32 source: top half white, bottom-left red, bottom-right black (BGRA).
            let (sw, sh) = (64u32, 32u32);
            let mut pixels = vec![0u8; (sw * sh * 4) as usize];
            for y in 0..sh {
                for x in 0..sw {
                    let i = ((y * sw + x) * 4) as usize;
                    let color = if y < sh / 2 {
                        [255, 255, 255, 255]
                    } else if x < sw / 2 {
                        [0, 0, 255, 255]
                    } else {
                        [0, 0, 0, 255]
                    };
                    pixels[i..i + 4].copy_from_slice(&color);
                }
            }
            let desc = D3D11_TEXTURE2D_DESC {
                Width: sw,
                Height: sh,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let data = D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: sw * 4,
                SysMemSlicePitch: 0,
            };
            let mut texture = None;
            device
                .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
                .unwrap();
            let texture = texture.unwrap();
            let gpu = GpuConverter::new(&device, &context, (sw, sh), (32, 16), 30)
                .expect("processeur vidéo");
            let frame = gpu.convert(&context, &texture, sw, sh).unwrap();
            assert!(frame.nv12);
            assert_eq!((frame.width, frame.height), (32, 16));
            assert_eq!(frame.pixels.len(), 32 * 16 * 3 / 2);
            let y = |x: usize, row: usize| frame.pixels[row * 32 + x] as i32;
            let uv = |x: usize, row: usize| {
                let i = 32 * 16 + (row / 2) * 32 + (x & !1);
                (frame.pixels[i] as i32, frame.pixels[i + 1] as i32)
            };
            let near = |value: i32, expected: i32| (value - expected).abs() <= 6;
            // White: Y 235, U/V 128. Black: Y 16. Red (BT.709): Y 63, U 102, V 240.
            assert!(near(y(16, 2), 235), "blanc Y={}", y(16, 2));
            assert!(near(uv(16, 2).0, 128) && near(uv(16, 2).1, 128), "blanc UV={:?}", uv(16, 2));
            assert!(near(y(28, 13), 16), "noir Y={}", y(28, 13));
            assert!(near(y(4, 13), 63), "rouge Y={}", y(4, 13));
            assert!(near(uv(4, 13).0, 102) && near(uv(4, 13).1, 240), "rouge UV={:?}", uv(4, 13));
        }
    }

    #[test]
    fn scaling_is_smooth_and_keeps_size() {
        // 4x1 black/white stripes shrunk to 2x1 average to grey instead of aliasing.
        let source = [0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255];
        let out = scale_bgra(&source, 16, 4, 1, 2, 1);
        assert_eq!(out.len(), 8);
        assert!(out[0] > 60 && out[0] < 200, "gris lissé: {}", out[0]);
        // Same size: copied as is, row pitch respected.
        let padded = [1, 2, 3, 4, 9, 9, 5, 6, 7, 8, 9, 9];
        assert_eq!(scale_bgra(&padded, 6, 1, 2, 1, 2), vec![1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn capture_sizes_preserve_aspect_ratio_and_bounds() {
        assert_eq!(target_size(1920, 1080, Quality::default()), (1280, 720));
        assert_eq!(target_size(1080, 1920, Quality::default()), (404, 720));
        assert_eq!(target_size(640, 480, Quality::default()), (640, 480));
        assert_eq!(
            target_size(
                2560,
                1440,
                Quality {
                    height: 1080,
                    fps: 30
                }
            ),
            (1920, 1080)
        );
    }
}
