// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saves runtime settings (and the background image) so they survive restarts.
//!
//! Layout of the config directory (see [`Store::default_dir`]):
//! - `settings.json`: mode, blur strength, smoothing, matte resolution, model, camera idle timeout, camera and
//!   output devices, stickers, face decorations, live background link, features switched on;
//! - `background`: the original uploaded image, animation or video file (re-fitted to the output
//!   size at startup);
//! - `favorites.json`: favorite background links, in folders.
//!
//! Files are written atomically (temp file + rename) and readable by the user only, since the
//! background may be a personal photo.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::control::{
    BLUR_RADIUS_RANGE, CameraSettings, FPS_RANGE, Features, HEIGHT_RANGE, IdleTimeout,
    MATTE_RESOLUTION_RANGE, Mode, ModelChoice, OutputSettings, SMOOTHING_MAX, Settings,
    WIDTH_RANGE, check_stickers,
};
use crate::decorations::{self, DecorationSettings};
use crate::favorites::Favorites;
use crate::i18n::Language;
use crate::live::LiveBackground;
use crate::overlay::{LegacyOverlay, StickerSettings};

const SETTINGS_FILE: &str = "settings.json";
const BACKGROUND_FILE: &str = "background";
const FAVORITES_FILE: &str = "favorites.json";

/// What is stored in `settings.json`. Every field is optional so that older/partial files load.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub mode: Option<Mode>,
    pub blur_radius: Option<u32>,
    pub smoothing: Option<f32>,
    pub matte_resolution: Option<u32>,
    pub model: Option<ModelChoice>,
    pub camera_idle_timeout: Option<IdleTimeout>,
    pub camera: Option<CameraSettings>,
    pub output: Option<OutputSettings>,
    /// The single maneki-neko saved before stickers: read to carry it over, never written.
    #[serde(skip_serializing)]
    pub overlay: Option<LegacyOverlay>,
    pub stickers: Option<StickerSettings>,
    pub decoration: Option<DecorationSettings>,
    pub live_background: Option<LiveBackground>,
    pub features: Option<Features>,
    pub language: Option<Language>,
}

impl Saved {
    /// Drops out-of-range values (e.g. from a hand-edited file).
    fn sanitized(mut self) -> Self {
        if self
            .blur_radius
            .is_some_and(|r| !BLUR_RADIUS_RANGE.contains(&r))
        {
            log::warn!(
                "ignoring saved blur_radius {:?} (out of range)",
                self.blur_radius
            );
            self.blur_radius = None;
        }
        if self
            .smoothing
            .is_some_and(|s| !(0.0..=SMOOTHING_MAX).contains(&s))
        {
            log::warn!(
                "ignoring saved smoothing {:?} (out of range)",
                self.smoothing
            );
            self.smoothing = None;
        }
        if self
            .matte_resolution
            .is_some_and(|r| !MATTE_RESOLUTION_RANGE.contains(&r))
        {
            log::warn!(
                "ignoring saved matte_resolution {:?} (out of range)",
                self.matte_resolution
            );
            self.matte_resolution = None;
        }
        if self.camera_idle_timeout.is_some_and(|t| !t.is_valid()) {
            log::warn!(
                "ignoring saved camera_idle_timeout {:?} (out of range)",
                self.camera_idle_timeout
            );
            self.camera_idle_timeout = None;
        }
        let size_ok = |w: u32, h: u32| {
            WIDTH_RANGE.contains(&w)
                && HEIGHT_RANGE.contains(&h)
                && w.is_multiple_of(2)
                && h.is_multiple_of(2)
        };
        if self
            .camera
            .as_ref()
            .is_some_and(|c| !size_ok(c.width, c.height) || !FPS_RANGE.contains(&c.fps))
        {
            log::warn!("ignoring saved camera settings (out of range)");
            self.camera = None;
        }
        if self
            .output
            .as_ref()
            .is_some_and(|o| !size_ok(o.width, o.height))
        {
            log::warn!("ignoring saved output settings (out of range)");
            self.output = None;
        }
        if let Some(st) = &mut self.stickers
            && let Err(e) = check_stickers(&mut st.items)
        {
            log::warn!("ignoring saved stickers: {e:?}");
            self.stickers = None;
        }
        if let Some(d) = &mut self.decoration {
            // The user's decorations are kept even if their file is gone: they're just not drawn.
            let known = |st: &String| {
                let known = decorations::valid_id(st);
                if !known {
                    log::warn!("ignoring the saved decoration {st:?} (unknown)");
                }
                known
            };
            d.styles.retain(known);
            d.disabled.retain(known);
            d.custom.retain(|id, p| {
                let ok = decorations::valid_id(id)
                    && decorations::builtin_svg(id).is_none()
                    && p.check().is_ok();
                if !ok {
                    log::warn!("ignoring where the decoration {id:?} goes (invalid)");
                }
                ok
            });
        }
        if let Some(Err(e)) = self.live_background.as_ref().map(|l| l.validate()) {
            log::warn!("ignoring the saved live background link: {e}");
            self.live_background = None;
        }
        self
    }
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The usual place for an app's settings: `$XDG_CONFIG_HOME/vcam` (falling back to
    /// `~/.config/vcam`) on Linux, `~/Library/Application Support/vcam` on macOS and
    /// `%APPDATA%\vcam` on Windows.
    pub fn default_dir() -> Option<PathBuf> {
        let env_dir = |var| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let base = if cfg!(windows) {
            env_dir("APPDATA")?
        } else if cfg!(target_os = "macos") {
            env_dir("HOME")?.join("Library/Application Support")
        } else {
            env_dir("XDG_CONFIG_HOME").or_else(|| Some(env_dir("HOME")?.join(".config")))?
        };
        Some(base.join("vcam"))
    }

    pub fn settings_path(&self) -> PathBuf {
        self.dir.join(SETTINGS_FILE)
    }

    /// Loads the saved settings; a missing file means "nothing saved".
    pub fn load(&self) -> Result<Saved> {
        let path = self.settings_path();
        match fs::read(&path) {
            Ok(bytes) => {
                let saved: Saved = serde_json::from_slice(&bytes)
                    .with_context(|| format!("parsing {}", path.display()))?;
                Ok(saved.sanitized())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Saved::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let saved = Saved {
            mode: Some(s.mode),
            blur_radius: Some(s.blur_radius),
            smoothing: Some(s.smoothing),
            matte_resolution: Some(s.matte_resolution),
            model: s.model,
            camera_idle_timeout: Some(s.camera_idle_timeout),
            camera: Some(s.camera.clone()),
            output: Some(s.output.clone()),
            overlay: None,
            stickers: Some(s.stickers.clone()),
            decoration: Some(s.decoration.clone()),
            live_background: s.live_background.clone(),
            features: Some(s.features),
            language: Some(s.language),
        };
        let mut json = serde_json::to_vec_pretty(&saved)?;
        json.push(b'\n');
        self.write_atomic(SETTINGS_FILE, &json)
    }

    /// The saved background file, if any.
    #[cfg(test)]
    pub fn load_background(&self) -> Option<Vec<u8>> {
        fs::read(self.dir.join(BACKGROUND_FILE)).ok()
    }

    /// Where the saved background file lives (it may not exist).
    pub fn background_path(&self) -> PathBuf {
        self.dir.join(BACKGROUND_FILE)
    }

    /// A private file in the config directory to receive an upload before it is validated.
    pub fn upload_path(&self) -> Result<PathBuf> {
        self.create_dir()?;
        Ok(self.dir.join(".background.upload"))
    }

    /// Moves a validated upload into place as the saved background; returns its new path.
    pub fn install_background(&self, upload: &Path) -> Result<PathBuf> {
        let target = self.background_path();
        fs::rename(upload, &target)
            .with_context(|| format!("moving the background to {}", target.display()))?;
        Ok(target)
    }

    fn create_dir(&self) -> Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .owner_only()
            .create(&self.dir)
            .with_context(|| format!("creating {}", self.dir.display()))
    }

    /// Saves (or with `None`, removes) the background image file.
    pub fn save_background(&self, image: Option<&[u8]>) -> Result<()> {
        match image {
            Some(bytes) => self.write_atomic(BACKGROUND_FILE, bytes),
            None => match fs::remove_file(self.dir.join(BACKGROUND_FILE)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(e).context("removing the saved background image")
                }
                _ => Ok(()),
            },
        }
    }

    /// The favorite background links; invalid ones (e.g. hand-edited) are dropped.
    pub fn load_favorites(&self) -> Result<Favorites> {
        let path = self.dir.join(FAVORITES_FILE);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Favorites::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let favs: Favorites = serde_json::from_slice(&bytes)
            .with_context(|| format!("parsing {}", path.display()))?;
        Ok(favs.cleaned())
    }

    pub fn save_favorites(&self, list: &Favorites) -> Result<()> {
        let mut json = serde_json::to_vec_pretty(list)?;
        json.push(b'\n');
        self.write_atomic(FAVORITES_FILE, &json)
    }

    fn write_atomic(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.create_dir()?;
        let target = self.dir.join(name);
        let tmp = self.dir.join(format!(".{name}.tmp"));
        let write = |path: &Path| -> std::io::Result<()> {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .owner_only()
                .open(path)?;
            f.write_all(bytes)?;
            f.sync_all()
        };
        write(&tmp)
            .and_then(|()| fs::rename(&tmp, &target))
            .with_context(|| format!("writing {}", target.display()))
    }
}

/// Test helper: a fresh, empty directory under the system temp dir, removed on drop.
#[cfg(test)]
pub(crate) mod testutil {
    use std::fs;
    use std::path::PathBuf;

    pub struct TempDir(pub PathBuf);
    impl TempDir {
        pub fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "vcam-test-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&p);
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Makes files and folders readable by the user only (they may hold personal photos): mode
/// 0600/0700 on Unix. On Windows they are already, as vcam keeps them in the user's profile,
/// whose permissions new files inherit.
pub trait OwnerOnly {
    fn owner_only(&mut self) -> &mut Self;
}

impl OwnerOnly for fs::OpenOptions {
    fn owner_only(&mut self) -> &mut Self {
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(self, 0o600);
        self
    }
}

impl OwnerOnly for fs::DirBuilder {
    fn owner_only(&mut self) -> &mut Self {
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(self, 0o700);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::TempDir;
    use super::*;

    fn settings() -> Settings {
        Settings {
            mode: Mode::Image,
            blur_radius: 12,
            smoothing: 0.3,
            model: Some(ModelChoice::Mediapipe),
            has_background_image: true,
            live_background: Some(LiveBackground {
                url: "https://example.com/{hh}-{mm}.jpg".into(),
                refresh_minutes: 10,
            }),
            ..crate::control::tests::base()
        }
    }

    #[test]
    fn round_trip_and_private_permissions() {
        let dir = TempDir::new("roundtrip");
        let store = Store::new(dir.0.join("vcam"));
        assert_eq!(store.load().unwrap(), Saved::default()); // nothing saved yet

        store.save_settings(&settings()).unwrap();
        store.save_background(Some(b"image bytes")).unwrap();
        let saved = store.load().unwrap();
        assert_eq!(
            saved,
            Saved {
                mode: Some(Mode::Image),
                blur_radius: Some(12),
                smoothing: Some(0.3),
                matte_resolution: Some(540),
                model: Some(ModelChoice::Mediapipe),
                camera_idle_timeout: Some(IdleTimeout::Seconds(3.0)),
                camera: Some(settings().camera),
                output: Some(settings().output),
                overlay: None,
                stickers: Some(settings().stickers),
                decoration: Some(settings().decoration),
                live_background: settings().live_background,
                features: Some(settings().features),
                language: Some(settings().language),
            }
        );
        assert_eq!(store.load_background().unwrap(), b"image bytes");
        #[cfg(unix)]
        for f in [SETTINGS_FILE, BACKGROUND_FILE] {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.0.join("vcam").join(f))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{f}");
        }
        assert!(!dir.0.join("vcam/.settings.json.tmp").exists());

        store.save_background(None).unwrap();
        assert!(store.load_background().is_none());
        store.save_background(None).unwrap(); // removing twice is fine
    }

    #[test]
    fn favorites_round_trip() {
        let dir = TempDir::new("favorites");
        let store = Store::new(dir.0.clone());
        assert!(store.load_favorites().unwrap().0.is_empty());
        let mut list = Favorites::default();
        list.add_link("Cam", "https://x/{hh}-{mm}.jpg", Some(10), None)
            .unwrap();
        let folder = list.add_folder("F", None).unwrap();
        list.add_link("", "https://x/a.jpg", None, Some(folder))
            .unwrap();
        store.save_favorites(&list).unwrap();
        assert_eq!(store.load_favorites().unwrap(), list);
        // A bad entry is dropped, the others kept.
        fs::write(
            dir.0.join(FAVORITES_FILE),
            r#"[{"id":1,"name":"a","url":"ftp://x","refresh_minutes":null},
                {"id":2,"name":"b","url":"https://x/b.jpg","refresh_minutes":null}]"#,
        )
        .unwrap();
        let loaded = store.load_favorites().unwrap();
        assert_eq!(loaded.0.len(), 1);
        assert!(matches!(&loaded.0[0], crate::favorites::FavoriteNode::Link(f) if f.name == "b"));
    }

    #[test]
    fn bad_values_are_dropped_and_garbage_is_an_error() {
        let dir = TempDir::new("bad");
        let store = Store::new(dir.0.clone());
        fs::create_dir_all(&dir.0).unwrap();
        fs::write(
            store.settings_path(),
            r#"{"mode":"blur","blur_radius":999,"smoothing":0.2,"future_field":1,
                "matte_resolution":5000,
                "camera_idle_timeout":-5,
                "camera":{"device":"/dev/video0","format":"auto","width":1280,"height":720,"fps":99},
                "output":{"device":"/dev/video10","width":1920,"height":1080},
                "live_background":{"url":"https://x/{HH}.jpg","refresh_minutes":10}}"#,
        )
        .unwrap();
        let saved = store.load().unwrap();
        assert_eq!(saved.mode, Some(Mode::Blur));
        assert_eq!(saved.blur_radius, None);
        assert_eq!(saved.smoothing, Some(0.2));
        assert_eq!(saved.matte_resolution, None);
        assert_eq!(saved.camera_idle_timeout, None);
        assert_eq!(saved.camera, None); // fps 99 is out of range
        assert_eq!(saved.output.unwrap().width, 1920);
        assert_eq!(saved.live_background, None); // unknown placeholder

        fs::write(store.settings_path(), "not json").unwrap();
        assert!(store.load().is_err());
    }
}
