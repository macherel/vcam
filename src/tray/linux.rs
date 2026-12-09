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
            title: "vcam virtual camera".into(),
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
                label: "Open settings".into(),
                enabled: self.settings_url.is_some(),
                activate: Box::new(|this: &mut Self| this.open_settings()),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Start at login".into(),
                checked: unit.as_ref().is_some_and(|d| enabled(d)),
                // Without the service, starting at login is up to the user.
                visible: unit.as_ref().is_some_and(|d| d.join(UNIT).exists()),
                activate: Box::new(|_: &mut Self| toggle_startup()),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Exit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|_: &mut Self| exit()),
                ..Default::default()
            }
            .into(),
        ]
    }
}

impl VcamTray {
    /// In the default browser: through the desktop portal (D-Bus), which works from the service
    /// too, where DISPLAY and WAYLAND_DISPLAY may be missing; else xdg-open.
    fn open_settings(&self) {
        let Some(url) = self.settings_url.clone() else {
            return;
        };
        std::thread::spawn(move || {
            let portal = run(Command::new("gdbus").args([
                "call",
                "--session",
                "--dest=org.freedesktop.portal.Desktop",
                "--object-path=/org/freedesktop/portal/desktop",
                "--method=org.freedesktop.portal.OpenURI.OpenURI",
                "",
                &url,
                "{}",
            ]));
            if let Err(e) = portal.or_else(|_| run(Command::new("xdg-open").arg(&url))) {
                log::warn!("opening {url}: {e:#}");
            }
        });
    }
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
