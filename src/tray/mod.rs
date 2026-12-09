// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tray icon: a menu to open the settings page, to start vcam at login, and to quit.
//!
//! On Windows it sits in the notification area. On Linux it is a StatusNotifierItem (D-Bus),
//! shown by KDE, most other desktops, and GNOME with the AppIndicator extension (built into
//! Ubuntu).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{open_settings, spawn};
#[cfg(windows)]
pub use windows::{open_settings, spawn};

/// The web UI's address for the browser, None without the web UI.
pub fn settings_url(http: Option<std::net::SocketAddr>) -> Option<String> {
    let mut addr = http?;
    if addr.ip().is_unspecified() {
        addr.set_ip(match addr {
            std::net::SocketAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
            std::net::SocketAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
        });
    }
    Some(format!("http://{addr}/"))
}

/// Browsers that open a page as an app, in a window of its own with no tabs or address bar
/// (`--app=URL`): the Chromium-based ones. Firefox can't anymore.
const APP_BROWSERS: &[&str] = &["chrome", "chromium", "edge", "brave", "vivaldi"];

/// The settings' app window size at launch, frame included: about the page's full width (1280 px)
/// and its height down to the maneki-neko settings. A first guess (frames differ: GNOME's take
/// about 80×100 px, Windows' about 16×40), which the page then corrects (`fitAppWindow`), keeping it within
/// 90% of the screen.
#[cfg(target_os = "linux")]
const APP_WINDOW_SIZE: &str = "--window-size=1380,1150";
#[cfg(windows)]
const APP_WINDOW_SIZE: &str = "--window-size=1312,1090";

/// The browser to open the settings in as an app, from those installed (with their family from
/// [`APP_BROWSERS`], in order of preference): the default browser if it is one of them, else the
/// first.
fn pick_app_browser<T>(installed: Vec<(&str, T)>, default: Option<&str>) -> Option<T> {
    let default = default.map(str::to_lowercase).unwrap_or_default();
    // "chrome" doesn't match "chromium" ids, but check the longest family names first anyway.
    let mut families = APP_BROWSERS.to_vec();
    families.sort_by_key(|f| std::cmp::Reverse(f.len()));
    let default_family = families.into_iter().find(|f| default.contains(f));
    let mut installed = installed;
    let i = installed
        .iter()
        .position(|(family, _)| Some(*family) == default_family)
        .unwrap_or(0);
    (i < installed.len()).then(|| installed.swap_remove(i).1)
}

/// The camera's color: the web UI's favicon blue.
const COLOR: (u8, u8, u8) = (0x3b, 0x82, 0xf6);

/// The web UI's camera icon (its 32×32 favicon) at `size`×`size`: the coverage (alpha) of each
/// pixel, row by row, 4×4 supersampled.
fn camera_alpha(size: usize) -> Vec<u8> {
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
            out.push((hits * 255 / 16) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_icon() {
        let a = camera_alpha(32);
        assert_eq!(a.len(), 32 * 32);
        assert_eq!(a[16 * 32 + 12], 255); // the body's middle
        assert_eq!(a[16 * 32 + 28], 255); // the lens
        assert_eq!(a[2 * 32 + 12], 0); // above the camera
        assert_eq!(a[8 * 32 + 2], 0); // the body's rounded corner
    }

    #[test]
    fn app_browser() {
        let installed = || vec![("chrome", 1), ("chromium", 2), ("edge", 3)];
        // Firefox by default: the first one.
        assert_eq!(
            pick_app_browser(installed(), Some("firefox_firefox.desktop")),
            Some(1)
        );
        assert_eq!(pick_app_browser(installed(), None), Some(1));
        // A compatible default browser wins.
        assert_eq!(
            pick_app_browser(installed(), Some("chromium_chromium.desktop")),
            Some(2)
        );
        assert_eq!(pick_app_browser(installed(), Some("MSEdgeHTM")), Some(3));
        assert_eq!(
            pick_app_browser(installed(), Some("google-chrome.desktop")),
            Some(1)
        );
        // A default browser that isn't installed (as found) doesn't matter.
        assert_eq!(pick_app_browser(installed(), Some("BraveHTML")), Some(1));
        assert_eq!(
            pick_app_browser(Vec::<(&str, i32)>::new(), Some("ChromeHTML")),
            None
        );
    }

    #[test]
    fn url() {
        assert_eq!(settings_url(None), None);
        let url = |s: &str| settings_url(Some(s.parse().unwrap())).unwrap();
        assert_eq!(url("127.0.0.1:8137"), "http://127.0.0.1:8137/");
        assert_eq!(url("0.0.0.0:80"), "http://127.0.0.1:80/");
        assert_eq!(url("[::]:8137"), "http://[::1]:8137/");
    }
}
