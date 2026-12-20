//! Allcords keeps running in the background when its window is closed, like Discord:
//! an icon in the notification area reopens it (click) or quits it (right-click menu).
//! Native Win32: a message-only window receives the icon's clicks on the UI thread.

use std::cell::RefCell;
use std::path::Path;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, GetCursorPos,
    HICON, HWND_MESSAGE, IDI_APPLICATION, LoadIconW, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CONTEXTMENU, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};
use windows::core::{PCWSTR, w};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Open,
    Quit,
}

const CALLBACK: u32 = WM_APP + 41;
const ID_OPEN: usize = 1;
const ID_QUIT: usize = 2;

thread_local! {
    static HANDLER: RefCell<Option<Box<dyn Fn(Action)>>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub struct Tray {
    window: HWND,
    icon: HICON,
}

impl Tray {
    /// Adds the icon; `handler` runs on the UI thread for each click.
    pub fn new(handler: impl Fn(Action) + 'static) -> windows::core::Result<Tray> {
        HANDLER.with(|slot| *slot.borrow_mut() = Some(Box::new(handler)));
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                lpszClassName: w!("Allcords.Tray"),
                ..Default::default()
            };
            RegisterClassW(&class);
            TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0), w!("Allcords.Tray"), w!("Allcords"), WINDOW_STYLE(0),
                0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(instance.into()), None,
            )?;
            // Resource 1 is the Allcords icon embedded in the exe.
            let icon = LoadIconW(Some(instance.into()), PCWSTR(1 as _))
                .or_else(|_| LoadIconW(None, IDI_APPLICATION))?;
            let tray = Tray { window, icon };
            tray.add();
            Ok(tray)
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: CALLBACK,
            hIcon: self.icon,
            ..Default::default()
        };
        copy(&mut data.szTip, "Allcords");
        data
    }

    fn add(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.data());
        }
    }

    /// A small notification next to the icon.
    pub fn balloon(&self, title: &str, text: &str) {
        let mut data = self.data();
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_INFO;
        copy(&mut data.szInfoTitle, title);
        copy(&mut data.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            let _ = DestroyWindow(self.window);
        }
        HANDLER.with(|slot| *slot.borrow_mut() = None);
    }
}

fn copy(target: &mut [u16], text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
    target[..units.len()].copy_from_slice(&units);
    target[units.len()] = 0;
}

fn run(action: Action) {
    HANDLER.with(|slot| {
        if let Some(handler) = slot.borrow().as_ref() {
            handler(action);
        }
    });
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if message == CALLBACK {
            match (lparam.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => run(Action::Open),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(window),
                _ => {}
            }
            return LRESULT(0);
        }
        // Explorer restarted: the notification area is new, put the icon back.
        if message != 0 && message == TASKBAR_CREATED.with(|c| c.get()) {
            let mut data = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: CALLBACK,
                hIcon: GetModuleHandleW(None)
                    .ok()
                    .and_then(|m| LoadIconW(Some(m.into()), PCWSTR(1 as _)).ok())
                    .unwrap_or_default(),
                ..Default::default()
            };
            copy(&mut data.szTip, "Allcords");
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
            return LRESULT(0);
        }
        DefWindowProcW(window, message, wparam, lparam)
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn menu(window: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let open = wide(crate::lang::tr("Ouvrir Allcords"));
        let quit = wide(crate::lang::tr("Quitter Allcords"));
        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN, PCWSTR(open.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, PCWSTR(quit.as_ptr()));
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, point.x, point.y, None, window, None);
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match chosen.0 as usize {
            ID_OPEN => run(Action::Open),
            ID_QUIT => run(Action::Quit),
            _ => {}
        }
    }
}

/// Once per installation: an "Allcords" shortcut on the desktop, pointing to this exe.
/// A marker file remembers it was done, so a shortcut the user deleted is not recreated.
pub fn desktop_shortcut_once(directory: &Path) {
    let marker = directory.join("desktop-shortcut");
    if marker.exists() {
        return;
    }
    let (Ok(exe), Some(desktop)) = (std::env::current_exe(), desktop_folder()) else {
        return;
    };
    let link = desktop.join("Allcords.lnk");
    if link.exists() || create_shortcut(&exe, &link).is_ok() {
        let _ = std::fs::write(&marker, link.to_string_lossy().as_bytes());
    }
}

fn desktop_folder() -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as _));
        text.map(Into::into)
    }
}

pub fn create_shortcut(target: &Path, link: &Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};
    unsafe {
        // Already initialized on the UI thread (WebView2): S_FALSE or a mode change is fine.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(folder) = target.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
        }
        shell.SetDescription(w!("Tous tes comptes Discord dans une seule app"))?;
        shell.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
        shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_to_the_exe_is_written() {
        let dir = std::env::temp_dir().join(format!("allcords-shortcut-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let link = dir.join("Allcords.lnk");
        let target = std::env::current_exe().unwrap();
        create_shortcut(&target, &link).unwrap();
        let bytes = std::fs::read(&link).unwrap();
        assert!(bytes.len() > 76 && bytes[0] == 0x4C, "fichier .lnk valide");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_shortcut_is_made_only_once() {
        let dir = std::env::temp_dir().join(format!("allcords-marker-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("desktop-shortcut"), "x").unwrap();
        desktop_shortcut_once(&dir); // marker present: nothing happens
        assert_eq!(std::fs::read_to_string(dir.join("desktop-shortcut")).unwrap(), "x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn long_texts_are_cut_and_terminated() {
        let mut buffer = [1u16; 8];
        copy(&mut buffer, "Allcords en arrière-plan");
        assert_eq!(buffer[7], 0);
        assert_eq!(String::from_utf16_lossy(&buffer[..7]), "Allcord");
    }
}
