// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tray icon on Linux: a StatusNotifierItem over D-Bus (the `ksni` crate, no GTK).
//!
//! "Start at login" is the systemd user service that `install.sh --service` installs: the item
//! only shows when that service is installed, and turns it on or off with `systemctl --user`.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;

use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, StandardItem};
use ksni::{Icon, MenuItem, ToolTip};

use crate::i18n::{self, Text};

const UNIT: &str = "vcam.service";

/// The tray icon: removed when dropped.
pub struct Tray(ksni::blocking::Handle<VcamTray>);

impl Drop for Tray {
    fn drop(&mut self) {
        self.0.shutdown().wait();
    }
}

/// Shows the tray icon. `settings_url` is the web UI's address (None without the web UI).
pub fn spawn(settings_url: Option<String>) -> anyhow::Result<Tray> {
    let tray = VcamTray {
        settings_url,
        icons: [16, 22, 24, 32, 48, 64].map(icon).to_vec(),
    };
    // At login the service may start before the desktop's tray host: the icon then shows up
    // when it appears.
    let handle = tray.assume_sni_available(true).spawn()?;
    // The menu follows the language setting: rebuilt when it changes.
    let watched = handle.clone();
    std::thread::spawn(move || {
        let mut shown = i18n::current();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let now = i18n::current();
            if now != shown {
                shown = now;
                if watched.update(|_| {}).is_none() {
                    break; // the tray is gone
                }
            }
            if watched.is_closed() {
                break;
            }
        }
    });
    Ok(Tray(handle))
}

pub struct VcamTray {
    settings_url: Option<String>,
    icons: Vec<Icon>,
}

impl ksni::Tray for VcamTray {
    fn id(&self) -> String {
        "vcam".into()
    }

    fn title(&self) -> String {
        "vcam".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: i18n::tr(Text::ToolTip).into(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.open_settings();
    }

    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        log::debug!("no tray host for now: {reason:?}");
        true // wait for one
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let unit = unit_dir();
        vec![
            StandardItem {
                label: i18n::tr(Text::OpenSettings).into(),
                enabled: self.settings_url.is_some(),
                activate: Box::new(|this: &mut Self| this.open_settings()),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: i18n::tr(Text::StartAtLogin).into(),
                checked: unit.as_ref().is_some_and(|d| enabled(d)),
                // Without the service, starting at login is up to the user.
                visible: unit.as_ref().is_some_and(|d| d.join(UNIT).exists()),
                activate: Box::new(|_: &mut Self| toggle_startup()),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: i18n::tr(Text::Exit).into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|_: &mut Self| exit()),
                ..Default::default()
            }
            .into(),
        ]
    }
}

impl VcamTray {
    /// As an app, in a Chromium-based browser if one is installed, else in the default browser.
    fn open_settings(&self) {
        let Some(url) = self.settings_url.clone() else {
            return;
        };
        std::thread::spawn(move || open_settings(&url));
    }
}

/// Opens `url` as an app, in a Chromium-based browser if one is installed, else in the default
/// browser.
pub fn open_settings(url: &str) {
    if let Some(browser) = app_browser() {
        match launch_app(&browser, url) {
            Ok(()) => return,
            Err(e) => log::warn!("opening {url} in {}: {e:#}", browser.display()),
        }
    }
    if let Err(e) = open_in_browser(url) {
        log::warn!("opening {url}: {e:#}");
    }
}

/// Chromium-based browsers' commands, by family: native packages, snaps (in /snap/bin) and
/// flatpaks (in the flatpak export folders).
const APP_BROWSER_COMMANDS: &[(&str, &str)] = &[
    ("chrome", "google-chrome-stable"),
    ("chrome", "google-chrome"),
    ("chrome", "com.google.Chrome"),
    ("chromium", "chromium"),
    ("chromium", "chromium-browser"),
    ("chromium", "org.chromium.Chromium"),
    ("edge", "microsoft-edge-stable"),
    ("edge", "microsoft-edge"),
    ("edge", "com.microsoft.Edge"),
    ("brave", "brave-browser"),
    ("brave", "brave"),
    ("brave", "com.brave.Browser"),
    ("vivaldi", "vivaldi-stable"),
    ("vivaldi", "vivaldi"),
    ("vivaldi", "com.vivaldi.Vivaldi"),
];

/// A Chromium-based browser, preferably the default one.
fn app_browser() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.push("/snap/bin".into());
    dirs.push("/var/lib/flatpak/exports/bin".into());
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/flatpak/exports/bin"));
    }
    let installed = APP_BROWSER_COMMANDS
        .iter()
        .filter_map(|(family, cmd)| {
            let path = dirs
                .iter()
                .map(|d| d.join(cmd))
                .find(|p| is_executable(p))?;
            Some((*family, path))
        })
        .collect();
    // E.g. "google-chrome.desktop", "firefox_firefox.desktop".
    let default = Command::new("xdg-settings")
        .args(["get", "default-web-browser"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    super::pick_app_browser(installed, default.as_deref())
}

fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Starts the browser with the page as an app. As the service, in a unit of its own: systemd
/// would otherwise stop the browser with vcam (it stops all of a service's processes), and the
/// new unit gets the session's environment (DISPLAY, WAYLAND_DISPLAY), which the service may
/// have started without. Otherwise in its own process group, so that Ctrl+C on vcam leaves it.
fn launch_app(browser: &std::path::Path, url: &str) -> anyhow::Result<()> {
    let app = format!("--app={url}");
    if running_as_service() {
        return run(Command::new("systemd-run")
            .args(["--user", "--quiet", "--collect", "--"])
            .arg(browser)
            .args([&app, super::APP_WINDOW_SIZE]));
    }
    use std::os::unix::process::CommandExt;
    let mut child = Command::new(browser)
        .args([&app, super::APP_WINDOW_SIZE])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    // A browser already running opens the window and returns right away; else this one stays.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// In the default browser: through the desktop portal (D-Bus), which works from the service too,
/// where DISPLAY and WAYLAND_DISPLAY may be missing; else xdg-open.
fn open_in_browser(url: &str) -> anyhow::Result<()> {
    run(Command::new("gdbus").args([
        "call",
        "--session",
        "--dest=org.freedesktop.portal.Desktop",
        "--object-path=/org/freedesktop/portal/desktop",
        "--method=org.freedesktop.portal.OpenURI.OpenURI",
        "",
        url,
        "{}",
    ]))
    .or_else(|_| run(Command::new("xdg-open").arg(url)))
}

/// Where systemd looks for the user's own units.
fn unit_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("systemd/user"))
}

/// Whether the service is enabled: the link `systemctl enable` makes for its WantedBy target.
fn enabled(units: &std::path::Path) -> bool {
    units
        .join("default.target.wants")
        .join(UNIT)
        .symlink_metadata()
        .is_ok()
}

fn toggle_startup() {
    let enable = !unit_dir().is_some_and(|d| enabled(&d));
    let verb = if enable { "enable" } else { "disable" };
    match run(Command::new("systemctl").args(["--user", verb, UNIT])) {
        Ok(()) => log::info!(
            "vcam {} start at login",
            if enable { "will" } else { "won't" }
        ),
        Err(e) => log::warn!("systemctl --user {verb} {UNIT}: {e:#}"),
    }
}

/// Whether vcam runs as the systemd service (rather than started by hand).
fn running_as_service() -> bool {
    std::fs::read_to_string("/proc/self/cgroup")
        .is_ok_and(|c| c.lines().any(|l| l.ends_with(&format!("/{UNIT}"))))
}

/// Stops vcam cleanly. The service is stopped through systemd, so that it knows (it then sends
/// SIGTERM, which stops vcam like Ctrl+C).
fn exit() {
    log::info!("exit from the tray icon");
    if running_as_service()
        && run(Command::new("systemctl").args(["--user", "stop", "--no-block", UNIT])).is_ok()
    {
        return;
    }
    crate::STOP.store(true, Ordering::Release);
}

/// Runs a command to its end, its output discarded.
fn run(cmd: &mut Command) -> anyhow::Result<()> {
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    anyhow::ensure!(status.success(), "{status}");
    Ok(())
}

/// The camera at `size`×`size`, in ARGB32 (big-endian, not premultiplied).
fn icon(size: usize) -> Icon {
    let (r, g, b) = super::COLOR;
    let data = super::camera_alpha(size)
        .into_iter()
        .flat_map(|a| [a, r, g, b])
        .collect();
    Icon {
        width: size as i32,
        height: size as i32,
        data,
    }
}
