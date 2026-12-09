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
pub use linux::spawn;
#[cfg(windows)]
pub use windows::spawn;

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
    fn url() {
        assert_eq!(settings_url(None), None);
        let url = |s: &str| settings_url(Some(s.parse().unwrap())).unwrap();
        assert_eq!(url("127.0.0.1:8137"), "http://127.0.0.1:8137/");
        assert_eq!(url("0.0.0.0:80"), "http://127.0.0.1:80/");
        assert_eq!(url("[::]:8137"), "http://[::1]:8137/");
    }
}
