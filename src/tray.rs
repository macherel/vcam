//! The notification-area (tray) icon on Windows: a menu to open the settings page, to start vcam
//! when Windows starts, and to quit.
//!
//! It runs on its own thread, with a hidden window that receives the icon's messages. "Start with
//! Windows" is the `vcam` value of HKCU\Software\Microsoft\Windows\CurrentVersion\Run, which the
//! installer also sets.

use std::sync::atomic::Ordering;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NIN_SELECT, NINF_KEY,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    HICON, ICONINFO, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SW_SHOWNORMAL,
    SetForegroundWindow, SetMenuDefaultItem, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_NULL, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, PCWSTR, w};

/// The icon's messages to the window.
const WM_TRAY: u32 = WM_APP + 1;
/// Enter or space on the focused icon.
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const ID_SETTINGS: usize = 1;
const ID_STARTUP: usize = 2;
const ID_EXIT: usize = 3;

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("vcam");

/// The tray icon: removed when dropped.
pub struct Tray {
    hwnd: isize,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What the window procedure needs (it runs on the tray thread only).
struct State {
    settings_url: Option<String>,
    icon: HICON,
    /// Sent by Explorer when the taskbar is (re)created: the icon must then be added again.
    taskbar_created: u32,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<State>> = const { std::cell::RefCell::new(None) };
}

/// Shows the tray icon. `settings_url` is the web UI's address (None without the web UI).
pub fn spawn(settings_url: Option<String>) -> anyhow::Result<Tray> {
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || run(settings_url, tx))?;
    match rx.recv() {
        Ok(Ok(hwnd)) => Ok(Tray {
            hwnd,
            thread: Some(thread),
        }),
        Ok(Err(e)) => Err(e),
        Err(_) => anyhow::bail!("the tray thread ended"),
    }
}

fn run(settings_url: Option<String>, ready: std::sync::mpsc::Sender<anyhow::Result<isize>>) {
    let hwnd = match create_window() {
        Ok(hwnd) => hwnd,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let icon = make_icon().unwrap_or_default();
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    STATE.with_borrow_mut(|s| {
        *s = Some(State {
            settings_url,
            icon,
            taskbar_created,
        })
    });
    add_icon(hwnd, icon);
    let _ = ready.send(Ok(hwnd.0 as isize));

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        if !icon.is_invalid() {
            let _ = DestroyIcon(icon);
        }
    }
}

fn create_window() -> anyhow::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: w!("vcam-tray"),
            ..Default::default()
        };
        RegisterClassW(&class);
        // A top-level window that is never shown (a message-only one wouldn't get
        // "TaskbarCreated", which is broadcast).
        Ok(CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("vcam-tray"),
            w!("vcam"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?)
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

fn add_icon(hwnd: HWND, icon: HICON) {
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    data.hIcon = icon;
    let tip: Vec<u16> = "vcam virtual camera".encode_utf16().collect();
    data.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            log::warn!("couldn't add the tray icon");
            return;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            // NOTIFYICON_VERSION_4: the event is in the low word of lParam.
            match lp.0 as u32 & 0xffff {
                WM_CONTEXTMENU => show_menu(hwnd),
                NIN_SELECT | NIN_KEYSELECT => open_settings(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => {
            let recreated = STATE.with_borrow(|s| {
                s.as_ref()
                    .filter(|s| s.taskbar_created != 0 && s.taskbar_created == msg)
                    .map(|s| s.icon)
            });
            match recreated {
                Some(icon) => {
                    add_icon(hwnd, icon);
                    LRESULT(0)
                }
                None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
            }
        }
    }
}

fn show_menu(hwnd: HWND) {
    let has_settings = STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.settings_url.is_some()));
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let grayed = if has_settings {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        let _ = AppendMenuW(menu, grayed, ID_SETTINGS, w!("Open settings"));
        let checked = if starts_with_windows() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(menu, checked, ID_STARTUP, w!("Start with Windows"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("Exit"));
        if has_settings {
            let _ = SetMenuDefaultItem(menu, ID_SETTINGS as u32, 0);
        }

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Without this, the menu doesn't close when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        )
        .0 as usize;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        match cmd {
            ID_SETTINGS => open_settings(),
            ID_STARTUP => {
                let enable = !starts_with_windows();
                if let Err(e) = set_start_with_windows(enable) {
                    log::warn!("changing \"Start with Windows\": {e:#}");
                }
            }
            ID_EXIT => {
                log::info!("exit from the tray icon");
                crate::STOP.store(true, Ordering::Release);
            }
            _ => {}
        }
    }
}

fn open_settings() {
    let Some(url) = STATE.with_borrow(|s| s.as_ref().and_then(|s| s.settings_url.clone())) else {
        return;
    };
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Whether vcam starts at login (the Run value exists).
fn starts_with_windows() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
        .is_ok()
    }
}

/// The command that starts vcam at login: with no window through vcam-background.cmd (next to
/// vcam.exe in a release), which also keeps the log; else vcam.exe itself.
fn startup_command() -> anyhow::Result<String> {
    let exe = std::env::current_exe()?;
    let script = exe.with_file_name("vcam-background.cmd");
    Ok(if script.exists() {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        format!(
            "\"{windir}\\System32\\conhost.exe\" --headless \"{}\"",
            script.display()
        )
    } else {
        format!("\"{}\"", exe.display())
    })
}

fn set_start_with_windows(enable: bool) -> anyhow::Result<()> {
    unsafe {
        if enable {
            let cmd: Vec<u16> = startup_command()?.encode_utf16().chain([0]).collect();
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(cmd.as_ptr().cast()),
                (cmd.len() * 2) as u32,
            )
            .ok()?;
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE).ok()?;
        }
    }
    log::info!(
        "vcam {} start with Windows",
        if enable { "will" } else { "won't" }
    );
    Ok(())
}

/// The web UI's camera icon (a blue camera), drawn at the small-icon size.
fn make_icon() -> anyhow::Result<HICON> {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let pixels = camera_pixels(size as usize);
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());
        // The mask is unused with an alpha channel, but must be there.
        let mask = CreateBitmap(size, size, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        Ok(icon?)
    }
}

/// Premultiplied BGRA pixels of the camera (from the web UI's 32×32 favicon), 4×4 supersampled.
fn camera_pixels(size: usize) -> Vec<u32> {
    let inside = |x: f32, y: f32| {
        // Body: a rounded rectangle (2, 8)-(22, 24), radius 4.
        let (cx, cy) = (x.clamp(6.0, 18.0), y.clamp(12.0, 20.0));
        let body = (2.0..=22.0).contains(&x)
            && (8.0..=24.0).contains(&y)
            && (x - cx).powi(2) + (y - cy).powi(2) <= 16.0;
        // Lens: the trapezoid (22, 14) (30, 10) (30, 22) (22, 18).
        let t = (x - 22.0) / 8.0;
        let lens = (0.0..=1.0).contains(&t) && y >= 14.0 - 4.0 * t && y <= 18.0 + 4.0 * t;
        body || lens
    };
    let (r, g, b) = (0x3bu32, 0x82u32, 0xf6u32);
    let scale = 32.0 / size as f32;
    let mut out = Vec::with_capacity(size * size);
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (px as f32 + (sx as f32 + 0.5) / 4.0) * scale;
                    let y = (py as f32 + (sy as f32 + 0.5) / 4.0) * scale;
                    hits += inside(x, y) as u32;
                }
            }
            let a = hits * 255 / 16;
            out.push((a << 24) | ((r * a / 255) << 16) | ((g * a / 255) << 8) | (b * a / 255));
        }
    }
    out
}
