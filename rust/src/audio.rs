//! Sound for native screen sharing, captured application by application (like OBS's
//! "application audio capture") and mixed. Left out: Allcords itself (the Discord call
//! plays in its WebView2 processes), the Discord apps, and programs that replay other
//! programs' sound (Voicemeeter, Sonar ...), which would bring the call back as an echo.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use windows::core::{implement, Interface, HRESULT};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eRender, ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    DEVICE_STATE_ACTIVE, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
    VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IAgileObject, IAgileObject_Impl, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

pub const RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
/// Samples per chunk sent to the page: 20 ms.
const CHUNK_FRAMES: usize = (RATE / 50) as usize;
const CHUNK: usize = CHUNK_FRAMES * CHANNELS as usize;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
/// Programs whose sound is never shared: Discord apps (their sound is a call) and audio
/// routers that replay every other program's sound, the call included.
const LEFT_OUT: &[&str] = &[
    "discord", "discordptb", "discordcanary", "steelseriessonar", "sonar", "audiorelay",
    "obs64", "obs32", "audiodg", "svchost",
];

fn left_out(name: &str) -> bool {
    LEFT_OUT.contains(&name) || name.starts_with("voicemeeter")
}

/// Captures the shared sound until dropped and hands 20 ms stereo f32 chunks to `deliver`.
pub struct Loopback {
    stop: Arc<AtomicBool>,
}
impl Loopback {
    pub fn start(deliver: impl Fn(Vec<f32>) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let worker = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("allcords-audio".into())
            .spawn(move || {
                if let Err(error) = mix(&worker, &deliver) {
                    crate::capture::stream_log(&format!("audio: {error:#}"));
                }
            });
        if spawned.is_err() {
            crate::capture::stream_log("audio: thread non démarré");
        }
        Self { stop }
    }
}
impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

struct Com;
impl Com {
    fn start() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

type Processes = HashMap<u32, (u32, String)>;

/// Running processes: id -> (parent id, lower-case name without ".exe").
fn processes() -> Processes {
    let mut list = HashMap::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return list;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let length = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..length]).to_lowercase();
            let name = name.strip_suffix(".exe").unwrap_or(&name).to_owned();
            list.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    list
}

/// True when `id` is `root` or one of its descendants.
fn descends(list: &Processes, mut id: u32, root: u32) -> bool {
    for _ in 0..64 {
        if id == root {
            return true;
        }
        match list.get(&id) {
            Some(&(parent, _)) if parent != id && parent != 0 => id = parent,
            _ => return false,
        }
    }
    false
}

/// Whether a program's sound may be shared.
fn shareable(list: &Processes, id: u32) -> bool {
    id != 0
        && !descends(list, id, std::process::id())
        && list.get(&id).is_some_and(|(_, name)| !left_out(name))
}

/// Programs to capture: every process with an audio session on an active output device,
/// except the ones left out, and without children of an already captured program.
fn players(list: &Processes) -> HashSet<u32> {
    let mut found = HashSet::new();
    let sessions = |found: &mut HashSet<u32>| -> Result<()> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let endpoints = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for index in 0..endpoints.GetCount()? {
                let Ok(device) = endpoints.Item(index) else { continue };
                let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                let Ok(all) = manager.GetSessionEnumerator() else { continue };
                for session in 0..all.GetCount().unwrap_or(0) {
                    let Ok(control) = all.GetSession(session) else { continue };
                    let Ok(control) = control.cast::<IAudioSessionControl2>() else { continue };
                    if let Ok(id) = control.GetProcessId() {
                        found.insert(id);
                    }
                }
            }
        }
        Ok(())
    };
    let _ = sessions(&mut found);
    found.retain(|&id| shareable(list, id));
    let all: Vec<u32> = found.iter().copied().collect();
    found.retain(|&id| !all.iter().any(|&other| other != id && descends(list, id, other)));
    found
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct Activated(mpsc::Sender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(
        &self,
        _operation: windows::core::Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}
impl IAgileObject_Impl for Activated_Impl {}

/// PROPVARIANT holding a VT_BLOB, laid out like the Windows structure (24 bytes on x64).
#[repr(C)]
struct BlobVariant {
    vt: u16,
    reserved: [u16; 3],
    size: u32,
    padding: u32,
    data: *const u8,
}
const VT_BLOB: u16 = 65;

/// Opens Windows' loopback of one program (and its child processes), on every device.
fn program_client(id: u32) -> Result<IAudioClient> {
    unsafe {
        let params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: id,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        let blob = BlobVariant {
            vt: VT_BLOB,
            reserved: [0; 3],
            size: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            padding: 0,
            data: (&raw const params).cast(),
        };
        let (sender, receiver) = mpsc::channel();
        let handler: IActivateAudioInterfaceCompletionHandler = Activated(sender).into();
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some((&raw const blob).cast::<PROPVARIANT>()),
            &handler,
        )?;
        receiver
            .recv_timeout(Duration::from_secs(5))
            .context("Windows n'a pas ouvert la capture du son.")?;
        let mut result = HRESULT(0);
        let mut interface = None;
        operation.GetActivateResult(&mut result, &mut interface)?;
        result.ok()?;
        interface
            .context("Capture du son indisponible.")?
            .cast::<IAudioClient>()
            .map_err(Into::into)
    }
}

type Queue = Arc<Mutex<VecDeque<f32>>>;

/// Reads one program's sound into `queue` until `stop`.
fn record(id: u32, stop: &AtomicBool, queue: &Queue) -> Result<()> {
    let _com = Com::start()?;
    unsafe {
        let client = program_client(id)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * CHANNELS * 4,
            nBlockAlign: (CHANNELS * 4) as u16,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            200_000,
            0,
            &format,
            None,
        )?;
        struct Event(HANDLE);
        impl Drop for Event {
            fn drop(&mut self) {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
        let event = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        while !stop.load(Ordering::Acquire) {
            if WaitForSingleObject(event.0, 100) != WAIT_OBJECT_0 {
                continue;
            }
            while capture.GetNextPacketSize()? != 0 {
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let count = frames as usize * CHANNELS as usize;
                if let Ok(mut queue) = queue.lock() {
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        queue.extend(std::iter::repeat_n(0.0, count));
                    } else {
                        queue.extend(std::slice::from_raw_parts(data.cast::<f32>(), count));
                    }
                    // Never keep more than 200 ms: late sound is worse than a skip.
                    let excess = queue.len().saturating_sub(10 * CHUNK);
                    queue.drain(..excess);
                }
                capture.ReleaseBuffer(frames)?;
            }
        }
        let _ = client.Stop();
    }
    Ok(())
}

struct Program {
    stop: Arc<AtomicBool>,
    queue: Queue,
    /// Plays out once 40 ms are buffered (absorbs packet jitter).
    primed: bool,
    name: String,
}
impl Drop for Program {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn follow(id: u32, name: String) -> Program {
    let stop = Arc::new(AtomicBool::new(false));
    let queue: Queue = Arc::new(Mutex::new(VecDeque::new()));
    let (worker_stop, worker_queue) = (stop.clone(), queue.clone());
    let label = name.clone();
    let _ = std::thread::Builder::new()
        .name("allcords-audio-app".into())
        .spawn(move || {
            if let Err(error) = record(id, &worker_stop, &worker_queue) {
                crate::capture::stream_log(&format!("audio: {label} ({id}) : {error:#}"));
            }
        });
    Program {
        stop,
        queue,
        primed: false,
        name,
    }
}

/// Every 20 ms, mixes what each captured program played and delivers it; every 2 s,
/// picks up programs that started or stopped playing.
fn mix(stop: &AtomicBool, deliver: &dyn Fn(Vec<f32>)) -> Result<()> {
    let _com = Com::start()?;
    let mut programs: HashMap<u32, Program> = HashMap::new();
    let start = Instant::now();
    let mut chunk_index: u64 = 0;
    let mut next_scan = start;
    while !stop.load(Ordering::Acquire) {
        if Instant::now() >= next_scan {
            next_scan = Instant::now() + Duration::from_secs(2);
            let list = processes();
            let wanted = players(&list);
            let before = programs.len();
            programs.retain(|id, _| wanted.contains(id));
            let mut changed = programs.len() != before;
            for id in wanted {
                if let std::collections::hash_map::Entry::Vacant(slot) = programs.entry(id) {
                    let name = list.get(&id).map(|(_, n)| n.clone()).unwrap_or_default();
                    slot.insert(follow(id, name));
                    changed = true;
                }
            }
            if changed {
                let mut names: Vec<&str> = programs.values().map(|p| p.name.as_str()).collect();
                names.sort_unstable();
                crate::capture::stream_log(&format!("audio: applications partagées : {}", names.join(", ")));
            }
        }
        let mut out = vec![0.0f32; CHUNK];
        for program in programs.values_mut() {
            let Ok(mut queue) = program.queue.lock() else { continue };
            if !program.primed {
                if queue.len() < 2 * CHUNK {
                    continue;
                }
                program.primed = true;
            }
            if queue.len() < CHUNK {
                // Ran dry: wait for 40 ms again rather than crackle.
                program.primed = false;
            }
            let take = CHUNK.min(queue.len());
            for (sample, value) in out.iter_mut().zip(queue.drain(..take)) {
                *sample += value;
            }
        }
        for sample in &mut out {
            *sample = sample.clamp(-1.0, 1.0);
        }
        deliver(out);
        chunk_index += 1;
        let due = start + Duration::from_millis(20 * chunk_index);
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        } else if now - due > Duration::from_millis(200) {
            // Far behind (the PC was busy): skip ahead instead of bursting.
            chunk_index = (now - start).as_millis() as u64 / 20;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allcords_discord_and_audio_routers_are_never_captured() {
        let own = std::process::id();
        let mut list = Processes::new();
        list.insert(own, (1, "allcords".to_owned()));
        list.insert(50, (own, "msedgewebview2".to_owned()));
        list.insert(51, (50, "msedgewebview2".to_owned()));
        list.insert(60, (1, "voicemeeterpro".to_owned()));
        list.insert(61, (1, "discord".to_owned()));
        list.insert(70, (1, "chrome".to_owned()));
        list.insert(71, (70, "chrome".to_owned()));
        assert!(!shareable(&list, 51));
        assert!(!shareable(&list, 60));
        assert!(!shareable(&list, 61));
        assert!(shareable(&list, 70));
        assert!(descends(&list, 71, 70));
    }

    #[test]
    fn the_shared_sound_starts_and_stops() {
        let (sender, receiver) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = stop.clone();
        let thread = std::thread::spawn(move || {
            let result = mix(&worker, &move |samples: Vec<f32>| {
                assert_eq!(samples.len(), CHUNK);
            });
            let _ = sender.send(result.map_err(|e| e.to_string()));
        });
        std::thread::sleep(Duration::from_millis(700));
        stop.store(true, Ordering::Release);
        let result = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("audio thread ended");
        thread.join().unwrap();
        assert_eq!(result, Ok(()));
        let list = processes();
        let names: Vec<_> = players(&list)
            .iter()
            .filter_map(|id| list.get(id).map(|p| p.1.clone()))
            .collect();
        println!("programmes captés : {names:?}");
    }
}
