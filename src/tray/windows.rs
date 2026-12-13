// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The notification-area icon on Windows. It runs on its own thread, with a hidden window that
//! receives the icon's messages. "Start with Windows" is the `vcam` value of
//! HKCU\Software\Microsoft\Windows\CurrentVersion\Run, which the installer also sets.

use std::sync::atomic::Ordering;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW,
    RegGetValueW, RegSetKeyValueW,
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

use crate::i18n::{self, Text};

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
    let tip: Vec<u16> = i18n::tr(Text::ToolTip).encode_utf16().collect();
    let n = tip.len().min(data.szTip.len() - 1);
    data.szTip[..n].copy_from_slice(&tip[..n]);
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
                NIN_SELECT | NIN_KEYSELECT => open_settings_from_tray(),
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
        // Built each time it opens: it follows the language setting.
        let label = |t: Text| HSTRING::from(i18n::tr(t));
        let _ = AppendMenuW(menu, grayed, ID_SETTINGS, &label(Text::OpenSettings));
        let checked = if starts_with_windows() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(menu, checked, ID_STARTUP, &label(Text::StartWithWindows));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, &label(Text::Exit));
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
            ID_SETTINGS => open_settings_from_tray(),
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

/// The settings page, from the tray (Edge, which comes with Windows, opens it as an app).
fn open_settings_from_tray() {
    if let Some(url) = STATE.with_borrow(|s| s.as_ref().and_then(|s| s.settings_url.clone())) {
        open_settings(&url);
    }
}

/// Opens `url` as an app, in a Chromium-based browser if one is installed, else in the default
/// browser.
pub fn open_settings(url: &str) {
    if let Some(browser) = app_browser() {
        // vcam stopping doesn't stop the browser on Windows.
        match std::process::Command::new(&browser)
            .args([&format!("--app={url}"), super::APP_WINDOW_SIZE])
            .spawn()
        {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
                return;
            }
            Err(e) => log::warn!("opening {url} in {}: {e}", browser.display()),
        }
    }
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

/// Chromium-based browsers' executables, by family, as registered in "App Paths".
const APP_BROWSER_EXES: &[(&str, &str)] = &[
    ("chrome", "chrome.exe"),
    ("edge", "msedge.exe"),
    ("brave", "brave.exe"),
    ("vivaldi", "vivaldi.exe"),
];

/// A Chromium-based browser, preferably the default one.
fn app_browser() -> Option<std::path::PathBuf> {
    let installed = APP_BROWSER_EXES
        .iter()
        .filter_map(|(family, exe)| {
            let key = format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{exe}");
            let path = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
                .into_iter()
                .find_map(|root| reg_string(root, &key, None))
                .map(|p| std::path::PathBuf::from(p.trim_matches('"')))
                .filter(|p| p.is_file())?;
            Some((*family, path))
        })
        .collect();
    // The default browser's ProgId, e.g. "ChromeHTML", "MSEdgeHTM", "FirefoxURL-308046B0AF4A39CB".
    let default = reg_string(
        HKEY_CURRENT_USER,
        "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice",
        Some("ProgId"),
    );
    super::pick_app_browser(installed, default.as_deref())
}

/// A string value from the registry (`None` for the key's default value).
fn reg_string(root: HKEY, key: &str, value: Option<&str>) -> Option<String> {
    let key = HSTRING::from(key);
    let value = value.map(HSTRING::from);
    let value = value
        .as_ref()
        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            root,
            &key,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let len = (size as usize / 2).saturating_sub(1).min(buf.len()); // without the final NUL
    Some(String::from_utf16_lossy(&buf[..len]))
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
    // Premultiplied BGRA.
    let pixels: Vec<u32> = super::camera_alpha(size as usize)
        .into_iter()
        .map(|a| {
            let a = a as u32;
            let (r, g, b) = super::COLOR;
            (a << 24)
                | ((r as u32 * a / 255) << 16)
                | ((g as u32 * a / 255) << 8)
                | (b as u32 * a / 255)
        })
        .collect();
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
