// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runtime configuration shared between the video loop and the HTTP API.
//!
//! The API thread validates and stores changes and bumps a generation counter; the video loop
//! checks the counter once per frame and applies what changed. The video loop publishes status
//! (fps, timings) and, while someone is watching, the latest output frame for previews.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::background::{Background, BackgroundKind};
use crate::capture::InputFormat;
use crate::decorations::{self, DecorationSettings};
use crate::favorites::{Arrangement, Favorites};
use crate::i18n::Language;
use crate::live::{LiveBackground, LiveStatus};
use crate::overlay::{ANGLE_RANGE, MAX_STICKERS, SIZE_RANGE, Sticker, StickerSettings};
use crate::persist::Store;
use crate::stickers::{self, Library};

/// Background effect.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Blur the background.
    Blur,
    /// Replace the background with the uploaded/configured image.
    Image,
    /// No processing: the camera image as is.
    Passthrough,
}

/// Segmentation model.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ModelChoice {
    /// Robust Video Matting: best edges, ~16-25 ms per frame (GPL-3.0, optional download).
    Rvm,
    /// MediaPipe selfie segmentation: coarse but very fast (~2 ms per frame).
    Mediapipe,
}

pub const BLUR_RADIUS_RANGE: std::ops::RangeInclusive<u32> = 1..=30;
pub const SMOOTHING_MAX: f32 = 0.95;
/// `matte_resolution`, in lines (the height of an equivalent 16:9 frame).
pub const MATTE_RESOLUTION_RANGE: std::ops::RangeInclusive<u32> = 144..=1080;
pub const DEFAULT_MATTE_RESOLUTION: u32 = 540;
pub const WIDTH_RANGE: std::ops::RangeInclusive<u32> = 160..=3840;
pub const HEIGHT_RANGE: std::ops::RangeInclusive<u32> = 120..=2160;
pub const FPS_RANGE: std::ops::RangeInclusive<u32> = 1..=60;
/// Longest `camera_idle_timeout`, in seconds.
pub const IDLE_TIMEOUT_MAX: f32 = 600.0;

/// How long the camera stays on after the last app stops reading the virtual camera: a number of
/// seconds (0-600), or `"never"` to keep it on all the time.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum IdleTimeout {
    #[schema(example = 3.0)]
    Seconds(f32),
    Never(Never),
}

/// The `"never"` of [`IdleTimeout`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Never {
    Never,
}

impl IdleTimeout {
    pub const NEVER: Self = Self::Never(Never::Never);

    /// Whether it's a valid number of seconds (or never).
    pub fn is_valid(self) -> bool {
        match self {
            Self::Seconds(s) => (0.0..=IDLE_TIMEOUT_MAX).contains(&s),
            Self::Never(_) => true,
        }
    }

    /// Parses `SECONDS` or `never` (command line).
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        let t = if s.eq_ignore_ascii_case("never") {
            Self::NEVER
        } else {
            Self::Seconds(
                s.parse()
                    .map_err(|_| "expected a number of seconds or \"never\"")?,
            )
        };
        if !t.is_valid() {
            return Err(format!(
                "expected a number of seconds between 0 and {IDLE_TIMEOUT_MAX}, or \"never\""
            ));
        }
        Ok(t)
    }
}

/// The real camera to read from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CameraSettings {
    /// Device path, e.g. `/dev/video0` (see `GET /api/devices`).
    #[schema(example = "/dev/video0")]
    pub device: String,
    pub format: InputFormat,
    /// Requested size; the camera may pick the closest it supports (see `/api/status`). Frames
    /// are scaled (and cropped to fill) to the output size.
    #[schema(minimum = 160, maximum = 3840, example = 1280)]
    pub width: u32,
    #[schema(minimum = 120, maximum = 2160, example = 720)]
    pub height: u32,
    #[schema(minimum = 1, maximum = 60, example = 30)]
    pub fps: u32,
    /// Keep the camera from lowering its frame rate in low light (steadier video, darker picture
    /// in the dark). Applied live; the camera's own setting is restored when vcam stops.
    #[serde(default = "default_true")]
    pub steady_framerate: bool,
}

fn default_true() -> bool {
    true
}

/// The virtual camera to write to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OutputSettings {
    /// v4l2loopback device path, e.g. `/dev/video10` (see `GET /api/devices`).
    #[schema(example = "/dev/video10")]
    pub device: String,
    /// What video apps receive. Changing it may be refused while an app is using the camera.
    #[schema(minimum = 160, maximum = 3840, example = 1280)]
    pub width: u32,
    #[schema(minimum = 120, maximum = 2160, example = 720)]
    pub height: u32,
}

/// Partial camera change.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraPatch {
    pub device: Option<String>,
    pub format: Option<InputFormat>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub steady_framerate: Option<bool>,
}

/// Partial output change.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OutputPatch {
    pub device: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

fn check_size(what: &str, w: u32, h: u32) -> Result<(), PatchError> {
    if !WIDTH_RANGE.contains(&w)
        || !HEIGHT_RANGE.contains(&h)
        || !w.is_multiple_of(2)
        || !h.is_multiple_of(2)
    {
        return Err(PatchError::Invalid(format!(
            "{what} size must be even, {}-{} wide and {}-{} high (got {w}x{h})",
            WIDTH_RANGE.start(),
            WIDTH_RANGE.end(),
            HEIGHT_RANGE.start(),
            HEIGHT_RANGE.end()
        )));
    }
    Ok(())
}

/// Checks the form of a device name. Whether it can be opened is only known when trying.
fn check_device(what: &str, path: &str) -> Result<(), PatchError> {
    // Linux devices are files in /dev. Other systems name devices by id, and need a backend that
    // knows how before anything can be checked.
    if cfg!(target_os = "linux") {
        if !path.starts_with("/dev/") {
            return Err(PatchError::Invalid(format!(
                "{what} device must be a /dev/... path"
            )));
        }
        if !std::path::Path::new(path).exists() {
            return Err(PatchError::Conflict(format!(
                "{what} device {path} does not exist"
            )));
        }
    } else if path.is_empty() {
        return Err(PatchError::Invalid(format!(
            "{what} device must not be empty"
        )));
    }
    Ok(())
}

/// Features that can be switched on or off (in the web UI, in a panel opened with the Konami
/// code). A feature switched off is hidden in the web UI, refused by the API and has no effect;
/// its settings are kept for when it is switched back on.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Features {
    /// Blurring the background (`mode: blur`).
    pub blur: bool,
    /// Replacing the background with an image, animation or video (`mode: image`).
    pub background_image: bool,
    /// Backgrounds downloaded from a link, updated at regular intervals, and favorite links.
    /// Needs `background_image`.
    pub background_links: bool,
    /// Stickers: images placed in the picture (the built-in ones and the user's own).
    #[serde(alias = "maneki_neko")]
    pub stickers: bool,
    /// Decorations following the faces (and finding them).
    pub face_decorations: bool,
    /// Marking what the face detector finds (`decoration.debug`). Needs `face_decorations`.
    pub face_debug: bool,
    /// Choosing the segmentation model (`model`). Switched off, the model in use is kept.
    pub model_choice: bool,
    /// The web UI's title bar.
    pub title_bar: bool,
    /// The web UI's status panel (fps, timings, devices in use...).
    pub status_panel: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            blur: true,
            background_image: true,
            background_links: true,
            stickers: true,
            face_decorations: true,
            face_debug: false,
            model_choice: false,
            title_bar: false,
            status_panel: false,
        }
    }
}

impl Features {
    /// Why `feature` can't be used, if it's switched off.
    pub fn check(on: bool, feature: &str) -> Result<(), PatchError> {
        if on {
            Ok(())
        } else {
            Err(PatchError::Conflict(format!(
                "the {feature} feature is switched off"
            )))
        }
    }

    pub fn links(&self) -> bool {
        self.background_image && self.background_links
    }
}

/// Partial feature change.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FeaturesPatch {
    pub blur: Option<bool>,
    pub background_image: Option<bool>,
    pub background_links: Option<bool>,
    #[serde(alias = "maneki_neko")]
    pub stickers: Option<bool>,
    pub face_decorations: Option<bool>,
    pub face_debug: Option<bool>,
    pub model_choice: Option<bool>,
    pub title_bar: Option<bool>,
    pub status_panel: Option<bool>,
}

impl From<Features> for FeaturesPatch {
    fn from(f: Features) -> Self {
        Self {
            blur: Some(f.blur),
            background_image: Some(f.background_image),
            background_links: Some(f.background_links),
            stickers: Some(f.stickers),
            face_decorations: Some(f.face_decorations),
            face_debug: Some(f.face_debug),
            model_choice: Some(f.model_choice),
            title_bar: Some(f.title_bar),
            status_panel: Some(f.status_panel),
        }
    }
}

/// The current, dynamically changeable configuration.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct Settings {
    pub mode: Mode,
    /// Blur strength, 1-30 (box radius in quarter-resolution pixels).
    #[schema(minimum = 1, maximum = 30, example = 6)]
    pub blur_radius: u32,
    /// Temporal mask smoothing, 0-0.95. Only used by the MediaPipe model.
    #[schema(minimum = 0.0, maximum = 0.95, example = 0.5)]
    pub smoothing: f32,
    /// Resolution RVM works at, 144-1080, as the height of an equivalent 16:9 frame (540 =
    /// 960x540; other aspect ratios get the same pixel count), never more than the output. Higher
    /// = sharper hair edges, more CPU. Changing it reloads RVM in the background. Ignored by
    /// MediaPipe.
    #[schema(minimum = 144, maximum = 1080, example = 540)]
    pub matte_resolution: u32,
    /// Active segmentation model, `null` when segmentation is unavailable.
    pub model: Option<ModelChoice>,
    /// Seconds the camera stays on after the last app stops reading the virtual camera (covers
    /// apps that briefly close and reopen their stream), 0-600: 0 turns it off right away,
    /// `"never"` keeps it on all the time.
    pub camera_idle_timeout: IdleTimeout,
    /// Whether a background is set (required for `mode: image`).
    pub has_background_image: bool,
    /// What kind of background is set, `null` if none.
    pub background_kind: Option<BackgroundKind>,
    /// The link the background is re-downloaded from at regular intervals, `null` if none. Set
    /// with `PUT /api/background/url`; uploading or removing the background clears it.
    pub live_background: Option<LiveBackground>,
    pub camera: CameraSettings,
    pub output: OutputSettings,
    /// Images placed in the picture, behind the person.
    pub stickers: StickerSettings,
    /// The decoration drawn on each face (sunglasses, a hat...), following it.
    pub decoration: DecorationSettings,
    /// Which features are switched on.
    pub features: Features,
    /// The language of the web UI and the tray menu: `auto` follows the system's (else, for the
    /// web UI, the browser's).
    pub language: Language,
}

/// Partial update of [`Settings`]: only the fields present are changed.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsPatch {
    pub mode: Option<Mode>,
    #[schema(minimum = 1, maximum = 30)]
    pub blur_radius: Option<u32>,
    #[schema(minimum = 0.0, maximum = 0.95)]
    pub smoothing: Option<f32>,
    #[schema(minimum = 144, maximum = 1080)]
    pub matte_resolution: Option<u32>,
    pub model: Option<ModelChoice>,
    pub camera_idle_timeout: Option<IdleTimeout>,
    /// Switches/reconfigures the camera. Applied before answering; on failure the previous
    /// camera keeps running and the request fails with 409.
    pub camera: Option<CameraPatch>,
    /// Switches/reconfigures the virtual camera output. Same rollback behaviour as `camera`.
    pub output: Option<OutputPatch>,
    /// Shows, hides, adds, removes, moves or changes stickers, and images' tags.
    pub stickers: Option<StickersPatch>,
    /// Shows, hides or changes the face decorations.
    pub decoration: Option<DecorationPatch>,
    /// Switches features on or off (applied before the rest of the change).
    pub features: Option<FeaturesPatch>,
    pub language: Option<Language>,
}

impl SettingsPatch {
    /// Splits the patch in two: what a draft prepares (see [`Settings::with_draft`]), and the
    /// rest, which always applies at once.
    pub fn split_draft(&self) -> (SettingsPatch, SettingsPatch) {
        let mut live = self.clone();
        let mut draft = SettingsPatch {
            mode: live.mode.take(),
            blur_radius: live.blur_radius.take(),
            ..Default::default()
        };
        if let Some(st) = &mut live.stickers {
            draft.stickers = Some(StickersPatch {
                enabled: st.enabled.take(),
                items: st.items.take(),
                update: st.update.take(),
                ..Default::default()
            });
            if st.disabled.is_none() && st.tags.is_none() && st.order.is_none() {
                live.stickers = None;
            }
        }
        if let Some(d) = &mut live.decoration {
            draft.decoration = Some(DecorationPatch {
                enabled: d.enabled.take(),
                styles: d.styles.take(),
                ..Default::default()
            });
            if d.disabled.is_none() && d.custom.is_none() && d.debug.is_none() {
                live.decoration = None;
            }
        }
        (draft, live)
    }
}

/// Partial face decoration change.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DecorationPatch {
    /// Shows or hides the decorations chosen, keeping the choice.
    pub enabled: Option<bool>,
    /// The decorations chosen (replaces the whole list; `[]` takes them all off).
    pub styles: Option<Vec<String>>,
    /// The decorations switched off (replaces the whole list): not offered in the web UI, never
    /// drawn.
    pub disabled: Option<Vec<String>>,
    /// Where the user's decorations go, by file name: each one given replaces its placement;
    /// `null` puts it back on the head at its default size.
    #[schema(value_type = Option<BTreeMap<String, decorations::Placement>>)]
    pub custom: Option<BTreeMap<String, Option<decorations::Placement>>>,
    /// Debug: mark the face box, eyes, nose, mouth and ears found in each frame.
    pub debug: Option<bool>,
}

/// Partial stickers change. `items` is applied first, then `update`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StickersPatch {
    pub enabled: Option<bool>,
    /// The whole list of stickers (to add, remove or reorder them).
    pub items: Option<Vec<Sticker>>,
    /// Changes to some stickers, by id.
    pub update: Option<Vec<StickerPatch>>,
    /// Images switched off: hidden from the web UI's menus and never picked at random
    /// (replaces the whole list).
    pub disabled: Option<Vec<String>>,
    /// New tags for the images named (the others keep theirs).
    #[schema(example = json!({"kuro": ["maneki-neko", "black"]}))]
    pub tags: Option<BTreeMap<String, Vec<String>>>,
    /// The images' order (replaces the whole list; images left out come after, as before).
    pub order: Option<Vec<String>>,
}

/// Partial change of one sticker.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StickerPatch {
    /// Which sticker.
    pub id: u32,
    #[schema(minimum = 0.0, maximum = 1.0)]
    pub x: Option<f32>,
    #[schema(minimum = 0.0, maximum = 1.0)]
    pub y: Option<f32>,
    #[schema(minimum = 0.05, maximum = 1.0)]
    pub size: Option<f32>,
    pub wave: Option<bool>,
    /// A built-in image or the file name of a user image (see `GET /api/stickers`).
    pub image: Option<String>,
    pub random: Option<bool>,
    /// For a random sticker: the tags its images are picked among.
    pub tags: Option<Vec<String>>,
    /// Tilt, in degrees clockwise.
    #[schema(minimum = -180.0, maximum = 180.0)]
    pub angle: Option<f32>,
    /// Mirrored.
    pub flip: Option<bool>,
}

/// Checks a sticker's values and normalizes its tags.
pub fn check_sticker(st: &mut Sticker) -> Result<(), PatchError> {
    for (name, v) in [("x", st.x), ("y", st.y)] {
        if !(0.0..=1.0).contains(&v) {
            return Err(PatchError::Invalid(format!(
                "stickers: {name} must be between 0 and 1"
            )));
        }
    }
    if !SIZE_RANGE.contains(&st.size) {
        return Err(PatchError::Invalid(format!(
            "stickers: size must be between {} and {}",
            SIZE_RANGE.start(),
            SIZE_RANGE.end()
        )));
    }
    if !ANGLE_RANGE.contains(&st.angle) {
        return Err(PatchError::Invalid(format!(
            "stickers: angle must be between {} and {}",
            ANGLE_RANGE.start(),
            ANGLE_RANGE.end()
        )));
    }
    if st.image.len() > 255 {
        return Err(PatchError::Invalid("stickers: image name too long".into()));
    }
    st.tags = stickers::normalize_tags(&st.tags)
        .map_err(|e| PatchError::Invalid(format!("stickers: {e}")))?;
    Ok(())
}

/// Checks a whole list of stickers.
pub fn check_stickers(items: &mut [Sticker]) -> Result<(), PatchError> {
    if items.len() > MAX_STICKERS {
        return Err(PatchError::Invalid(format!(
            "at most {MAX_STICKERS} stickers"
        )));
    }
    for (i, st) in items.iter().enumerate() {
        if items[..i].iter().any(|o| o.id == st.id) {
            return Err(PatchError::Invalid(format!(
                "two stickers have the id {}",
                st.id
            )));
        }
    }
    items.iter_mut().try_for_each(check_sticker)
}

/// Why a settings change was rejected.
#[derive(Debug, PartialEq)]
pub enum PatchError {
    /// The value itself is invalid (out of range...).
    Invalid(String),
    /// The value is valid but can't be used in the current state.
    Conflict(String),
}

impl Settings {
    /// Returns the settings with `patch` applied, or why it can't be.
    pub fn patched(
        &self,
        patch: &SettingsPatch,
        available: &[ModelChoice],
    ) -> Result<Self, PatchError> {
        let mut s = self.clone();
        s.language = patch.language.unwrap_or(s.language);
        if let Some(f) = &patch.features {
            let ft = &mut s.features;
            ft.blur = f.blur.unwrap_or(ft.blur);
            ft.background_image = f.background_image.unwrap_or(ft.background_image);
            ft.background_links = f.background_links.unwrap_or(ft.background_links);
            ft.stickers = f.stickers.unwrap_or(ft.stickers);
            ft.face_decorations = f.face_decorations.unwrap_or(ft.face_decorations);
            ft.face_debug = f.face_debug.unwrap_or(ft.face_debug);
            ft.model_choice = f.model_choice.unwrap_or(ft.model_choice);
            ft.title_bar = f.title_bar.unwrap_or(ft.title_bar);
            ft.status_panel = f.status_panel.unwrap_or(ft.status_panel);
        }
        let ft = s.features;
        if let Some(r) = patch.blur_radius {
            if !BLUR_RADIUS_RANGE.contains(&r) {
                return Err(PatchError::Invalid(format!(
                    "blur_radius must be between {} and {}",
                    BLUR_RADIUS_RANGE.start(),
                    BLUR_RADIUS_RANGE.end()
                )));
            }
            s.blur_radius = r;
        }
        if let Some(v) = patch.smoothing {
            if !(0.0..=SMOOTHING_MAX).contains(&v) {
                return Err(PatchError::Invalid(format!(
                    "smoothing must be between 0 and {SMOOTHING_MAX}"
                )));
            }
            s.smoothing = v;
        }
        if let Some(v) = patch.matte_resolution {
            if !MATTE_RESOLUTION_RANGE.contains(&v) {
                return Err(PatchError::Invalid(format!(
                    "matte_resolution must be between {} and {}",
                    MATTE_RESOLUTION_RANGE.start(),
                    MATTE_RESOLUTION_RANGE.end()
                )));
            }
            s.matte_resolution = v;
        }
        if let Some(v) = patch.camera_idle_timeout {
            if !v.is_valid() {
                return Err(PatchError::Invalid(format!(
                    "camera_idle_timeout must be between 0 and {IDLE_TIMEOUT_MAX} seconds, or \
                     \"never\""
                )));
            }
            s.camera_idle_timeout = v;
        }
        if let Some(m) = patch.model {
            Features::check(ft.model_choice, "model choice")?;
            if !available.contains(&m) {
                return Err(PatchError::Conflict(format!(
                    "model {m:?} is not available (available: {available:?})"
                )));
            }
            s.model = Some(m);
        }
        if let Some(mode) = patch.mode {
            match mode {
                Mode::Blur => Features::check(ft.blur, "blur")?,
                Mode::Image => Features::check(ft.background_image, "background image")?,
                Mode::Passthrough => {}
            }
            if mode != Mode::Passthrough && s.model.is_none() {
                return Err(PatchError::Conflict(
                    "segmentation is unavailable (no ONNX Runtime or model), only passthrough works"
                        .into(),
                ));
            }
            if mode == Mode::Image && !s.has_background_image {
                return Err(PatchError::Conflict(
                    "upload a background image first (PUT /api/background)".into(),
                ));
            }
            s.mode = mode;
        }
        if let Some(c) = &patch.camera {
            let cam = &mut s.camera;
            if let Some(d) = &c.device {
                check_device("camera", d)?;
                cam.device = d.clone();
            }
            cam.format = c.format.unwrap_or(cam.format);
            cam.width = c.width.unwrap_or(cam.width);
            cam.height = c.height.unwrap_or(cam.height);
            cam.fps = c.fps.unwrap_or(cam.fps);
            cam.steady_framerate = c.steady_framerate.unwrap_or(cam.steady_framerate);
            check_size("camera", cam.width, cam.height)?;
            if !FPS_RANGE.contains(&cam.fps) {
                return Err(PatchError::Invalid(format!(
                    "fps must be between {} and {}",
                    FPS_RANGE.start(),
                    FPS_RANGE.end()
                )));
            }
        }
        if let Some(o) = &patch.output {
            let out = &mut s.output;
            if let Some(d) = &o.device {
                check_device("output", d)?;
                out.device = d.clone();
            }
            out.width = o.width.unwrap_or(out.width);
            out.height = o.height.unwrap_or(out.height);
            check_size("output", out.width, out.height)?;
        }
        if let Some(p) = &patch.stickers {
            Features::check(ft.stickers, "stickers")?;
            let st = &mut s.stickers;
            st.enabled = p.enabled.unwrap_or(st.enabled);
            if let Some(items) = &p.items {
                let mut items = items.clone();
                check_stickers(&mut items)?;
                st.items = items;
            }
            for u in p.update.iter().flatten() {
                let Some(item) = st.items.iter_mut().find(|i| i.id == u.id) else {
                    return Err(PatchError::Conflict(format!("no sticker {}", u.id)));
                };
                let mut new = item.clone();
                new.x = u.x.unwrap_or(new.x);
                new.y = u.y.unwrap_or(new.y);
                new.size = u.size.unwrap_or(new.size);
                new.wave = u.wave.unwrap_or(new.wave);
                new.random = u.random.unwrap_or(new.random);
                new.angle = u.angle.unwrap_or(new.angle);
                new.flip = u.flip.unwrap_or(new.flip);
                if let Some(image) = &u.image {
                    new.image = image.clone();
                }
                if let Some(tags) = &u.tags {
                    new.tags = tags.clone();
                }
                check_sticker(&mut new)?;
                *item = new;
            }
            if let Some(d) = &p.disabled {
                if d.len() > 1000 || d.iter().any(|id| id.is_empty() || id.len() > 255) {
                    return Err(PatchError::Invalid(
                        "stickers.disabled must be a list of at most 1000 image ids".into(),
                    ));
                }
                let mut d = d.clone();
                d.sort();
                d.dedup();
                st.disabled = d;
            }
            if let Some(tags) = &p.tags {
                for (id, t) in tags {
                    if id.is_empty() || id.len() > 255 {
                        return Err(PatchError::Invalid("stickers.tags: bad image id".into()));
                    }
                    let t = stickers::normalize_tags(t)
                        .map_err(|e| PatchError::Invalid(format!("stickers.tags: {e}")))?;
                    st.tags.insert(id.clone(), t);
                }
                if st.tags.len() > 1000 {
                    return Err(PatchError::Invalid(
                        "stickers.tags: at most 1000 images".into(),
                    ));
                }
            }
            if let Some(order) = &p.order {
                if order.len() > 1000 || order.iter().any(|id| id.is_empty() || id.len() > 255) {
                    return Err(PatchError::Invalid(
                        "stickers.order must be a list of at most 1000 image ids".into(),
                    ));
                }
                let mut seen = std::collections::HashSet::new();
                st.order = order
                    .iter()
                    .filter(|id| seen.insert(*id))
                    .cloned()
                    .collect();
            }
        }
        if let Some(d) = &patch.decoration {
            Features::check(ft.face_decorations, "face decorations")?;
            if let Some(enabled) = d.enabled {
                s.decoration.enabled = enabled;
            }
            let ids = |list: &[String]| -> Result<Vec<String>, PatchError> {
                if let Some(bad) = list.iter().find(|st| !decorations::valid_id(st)) {
                    return Err(PatchError::Invalid(format!(
                        "no decoration {bad:?} (see GET /api/decorations)"
                    )));
                }
                let mut list = list.to_vec();
                list.sort();
                list.dedup();
                Ok(list)
            };
            if let Some(styles) = &d.styles {
                s.decoration.styles = ids(styles)?;
            }
            if let Some(disabled) = &d.disabled {
                s.decoration.disabled = ids(disabled)?;
            }
            for (id, placement) in d.custom.iter().flatten() {
                if !decorations::valid_id(id) || decorations::builtin_svg(id).is_some() {
                    return Err(PatchError::Invalid(format!(
                        "{id:?} is not one of your decorations: only theirs can be placed"
                    )));
                }
                match placement {
                    Some(p) => {
                        p.check().map_err(PatchError::Invalid)?;
                        s.decoration.custom.insert(id.clone(), *p);
                    }
                    None => {
                        s.decoration.custom.remove(id);
                    }
                }
            }
            if let Some(debug) = d.debug {
                Features::check(ft.face_debug, "face decoration debug")?;
                s.decoration.debug = debug;
            }
        }
        Ok(s)
    }

    /// These (live) settings with what a draft prepares taken from `draft`: the background mode
    /// and blur, the stickers placed and the decorations worn, and, if `background`, the
    /// background too. The rest (devices, model, features, the libraries...) is never prepared.
    pub fn with_draft(&self, draft: &Settings, background: bool) -> Settings {
        let mut s = self.clone();
        s.mode = draft.mode;
        s.blur_radius = draft.blur_radius;
        s.stickers.enabled = draft.stickers.enabled;
        s.stickers.items = draft.stickers.items.clone();
        s.decoration.enabled = draft.decoration.enabled;
        s.decoration.styles = draft.decoration.styles.clone();
        if background {
            s.has_background_image = draft.has_background_image;
            s.background_kind = draft.background_kind;
            s.live_background = draft.live_background.clone();
        }
        if s.mode == Mode::Image && !s.has_background_image {
            s.mode = Mode::Blur; // the background went meanwhile
        }
        s
    }

    /// The settings in effect: what the features switched off would do left out (the stored
    /// settings keep them for when they're switched back on).
    pub fn effective(mut self) -> Self {
        let f = self.features;
        if (self.mode == Mode::Blur && !f.blur) || (self.mode == Mode::Image && !f.background_image)
        {
            self.mode = Mode::Passthrough;
        }
        if !f.links() {
            self.live_background = None;
        }
        if !f.stickers {
            self.stickers.enabled = false;
        }
        if !f.face_decorations {
            self.decoration.enabled = false;
        }
        if !f.face_decorations || !f.face_debug {
            self.decoration.debug = false;
        }
        self
    }

    /// Whether going from `self` to `new` needs the camera or output to be reopened.
    pub fn devices_differ(&self, new: &Settings) -> bool {
        self.camera != new.camera || self.output != new.output
    }
}

/// A camera/output change for the video loop, which answers on `reply` once applied (or
/// rolled back).
pub struct DeviceRequest {
    pub camera: CameraSettings,
    pub output: OutputSettings,
    pub reply: crossbeam_channel::Sender<Result<(), String>>,
}

/// A preview frame: YUYV at the output size it was rendered at.
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub yuyv: Vec<u8>,
}

/// Read-only information about the running instance.
#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct Status {
    /// vcam version.
    pub version: String,
    pub uptime_seconds: u64,
    pub camera: CameraStatus,
    pub output: OutputStatus,
    /// Loaded model, `null` if none.
    pub model: Option<ModelStatus>,
    /// Models that can be selected with `PATCH /api/config`.
    pub available_models: Vec<ModelChoice>,
    /// A model switch in progress, if any.
    pub loading_model: Option<ModelChoice>,
    /// Output frames per second (last second).
    pub fps: f32,
    /// Main-thread time per frame (matting + background + colour conversion), in ms.
    pub composite_ms: f32,
    /// Segmentation time per frame (runs in parallel with compositing), in ms.
    pub segmentation_ms: f32,
    /// Whether faces can be found for decorations (needs ONNX Runtime and the face model).
    pub face_detection: bool,
    /// Face detection time per frame (part of `composite_ms`), in ms.
    pub face_ms: f32,
    /// Faces found in the last frame, `null` while decorations are off.
    pub faces: Option<u32>,
    /// Last runtime error (e.g. a failed model switch or settings save), if any.
    pub last_error: Option<String>,
    /// Where changes are saved, `null` when saving is disabled (`--no-save`).
    pub settings_file: Option<String>,
    /// The folder read for the user's face decorations (`<config dir>/decorations`), `null` if
    /// there is no config directory. It may not exist yet.
    pub decorations_folder: Option<String>,
    /// How many apps are reading the virtual camera, `null` if the driver doesn't report it
    /// (then the camera stays on).
    pub readers: Option<u32>,
    /// Whether the real camera is open. It is only used while an app reads the virtual camera
    /// (or the web UI preview is open); otherwise vcam feeds a placeholder and the camera is off.
    pub camera_active: bool,
    /// Whether video backgrounds can be used (they need ffmpeg).
    pub video_backgrounds: bool,
    /// What the live background shows, `null` without one (see `live_background` in the
    /// configuration).
    pub live_background: Option<LiveStatus>,
}

/// The camera actually in use (the camera may not support the exact requested size).
#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct CameraStatus {
    /// Device path, e.g. `/dev/video0`.
    pub device: String,
    /// Name reported by the driver.
    pub name: String,
    /// Pixel format FourCC, e.g. `MJPG`.
    pub format: String,
    pub width: u32,
    pub height: u32,
    /// Whether the camera supports `steady_framerate`.
    pub framerate_control: bool,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct OutputStatus {
    /// v4l2loopback device path, or `dump` in `--dump` mode.
    pub device: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ModelStatus {
    pub choice: ModelChoice,
    /// Model file.
    pub path: String,
    /// Model input resolution.
    pub input_width: u32,
    pub input_height: u32,
}

/// Changes being prepared: shown in the preview, not sent to the virtual camera until applied.
/// Kept in memory only.
pub struct Draft {
    /// The live settings with the prepared changes (see [`Settings::with_draft`]).
    pub settings: Settings,
    /// `None`: the live background. Otherwise the one that replaces it (or `None` inside: none).
    pub background: Option<DraftBackground>,
}

#[derive(Clone)]
pub struct DraftBackground {
    pub image: Option<Arc<Background>>,
    /// The link it is refreshed from, once applied.
    pub live: Option<(LiveBackground, LiveStatus)>,
}

/// State shared between the video loop and the API.
pub struct Shared {
    pub start: Instant,
    /// Current output frame size.
    frame_size: Mutex<(u32, u32)>,
    pub available_models: Vec<ModelChoice>,
    /// Device change requests to the video loop.
    device_tx: crossbeam_channel::Sender<DeviceRequest>,
    /// Serializes device changes (they take a moment and must not interleave).
    pub device_lock: tokio::sync::Mutex<()>,
    settings: Mutex<Settings>,
    /// Incremented on every settings/background change.
    generation: AtomicU64,
    background: Mutex<Option<Arc<Background>>>,
    status: Mutex<Status>,
    /// Latest output frame, only kept up to date while previews are requested.
    preview: Mutex<Option<Arc<Preview>>>,
    /// Previews are produced until this time (ms since `start`).
    preview_until_ms: AtomicU64,
    /// Where settings are saved (None: not saved).
    store: Option<Store>,
    /// Sticker images (built-in and the user's).
    pub stickers: Library,
    /// The user's face decorations.
    pub decorations: Library,
    /// Favorite background links.
    favorites: Mutex<Favorites>,
    /// Changes being prepared. Locked after `settings` when both are.
    draft: Mutex<Option<Draft>>,
}

impl Shared {
    pub fn new(
        settings: Settings,
        background: Option<Background>,
        mut status: Status,
        store: Option<Store>,
        stickers: Library,
        decorations: Library,
    ) -> (Arc<Self>, crossbeam_channel::Receiver<DeviceRequest>) {
        status.settings_file = store
            .as_ref()
            .map(|s| s.settings_path().display().to_string());
        status.decorations_folder = decorations.dir().map(|d| d.display().to_string());
        let (device_tx, device_rx) = crossbeam_channel::unbounded();
        let frame_size = (settings.output.width, settings.output.height);
        let favorites = store
            .as_ref()
            .map(|s| {
                s.load_favorites().unwrap_or_else(|e| {
                    log::warn!("ignoring the saved favorites: {e:#}");
                    Favorites::default()
                })
            })
            .unwrap_or_default();
        let shared = Arc::new(Self {
            start: Instant::now(),
            frame_size: Mutex::new(frame_size),
            available_models: status.available_models.clone(),
            device_tx,
            device_lock: tokio::sync::Mutex::new(()),
            settings: Mutex::new(settings),
            generation: AtomicU64::new(0),
            background: Mutex::new(background.map(Arc::new)),
            status: Mutex::new(status),
            preview: Mutex::new(None),
            preview_until_ms: AtomicU64::new(0),
            store,
            stickers,
            decorations,
            favorites: Mutex::new(favorites),
            draft: Mutex::new(None),
        });
        (shared, device_rx)
    }

    pub fn frame_size(&self) -> (u32, u32) {
        *self.frame_size.lock().unwrap()
    }

    /// Asks the video loop to switch devices; returns once applied or rolled back. Blocking.
    pub fn request_devices(
        &self,
        camera: CameraSettings,
        output: OutputSettings,
    ) -> Result<(), String> {
        let (reply, rx) = crossbeam_channel::bounded(1);
        self.device_tx
            .send(DeviceRequest {
                camera,
                output,
                reply,
            })
            .map_err(|_| "video loop is not running".to_string())?;
        rx.recv_timeout(std::time::Duration::from_secs(20))
            .map_err(|_| "timed out waiting for the device change".to_string())?
    }

    /// Called by the video loop after an output size change: new frame size and background
    /// re-fitted to it (not saved: the original file is unchanged).
    pub fn set_frame_size(&self, w: u32, h: u32, background: Option<Background>) {
        *self.frame_size.lock().unwrap() = (w, h);
        *self.background.lock().unwrap() = background.map(Arc::new);
        *self.preview.lock().unwrap() = None;
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// The draft's own background, to re-fit it after an output size change (blocking work, so
    /// done without holding the lock); then `set_draft_refitted`.
    pub fn draft_own_background(&self) -> Option<Arc<Background>> {
        let d = self.draft.lock().unwrap();
        d.as_ref()?.background.as_ref()?.image.clone()
    }

    /// Puts in the draft's background re-fitted to the new size, if it is still `old`. `None`:
    /// re-fitting failed, so the draft has no background anymore.
    pub fn set_draft_refitted(&self, old: &Arc<Background>, new: Option<Background>) {
        let mut d = self.draft.lock().unwrap();
        let Some(d) = d.as_mut() else { return };
        let Some(b) = d.background.as_mut() else {
            return;
        };
        if b.image.as_ref().is_some_and(|i| Arc::ptr_eq(i, old)) {
            if new.is_none() {
                d.settings.has_background_image = false;
                d.settings.background_kind = None;
                if d.settings.mode == Mode::Image {
                    d.settings.mode = Mode::Blur;
                }
            }
            b.image = new.map(Arc::new);
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Runs a save operation, reporting (not propagating) failures: a full disk shouldn't make
    /// the setting change itself fail.
    fn persist(&self, what: &str, f: impl FnOnce(&Store) -> anyhow::Result<()>) {
        let Some(store) = &self.store else { return };
        if let Err(e) = f(store) {
            let msg = format!("could not save {what}: {e:#}");
            log::warn!("{msg}");
            self.update_status(|st| st.last_error = Some(msg));
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Validates and applies a partial update; returns the new settings.
    pub fn update_settings(&self, patch: &SettingsPatch) -> Result<Settings, PatchError> {
        let mut s = self.settings.lock().unwrap();
        let new = s.patched(patch, &self.available_models)?;
        if new != *s {
            *s = new;
            crate::i18n::set(s.language);
            self.generation.fetch_add(1, Ordering::AcqRel);
            // Under the lock, so concurrent changes are saved in order.
            self.persist("settings", |st| st.save_settings(&s));
            self.mirror_draft(&s);
        }
        Ok(s.clone())
    }

    /// Passes a change of the live settings on to the draft, but for what it prepares.
    fn mirror_draft(&self, live: &Settings) {
        if let Some(d) = self.draft.lock().unwrap().as_mut() {
            d.settings = live.with_draft(&d.settings, d.background.is_some());
        }
    }

    /// The draft's settings, if changes are being prepared.
    pub fn draft(&self) -> Option<Settings> {
        let d = self.draft.lock().unwrap();
        d.as_ref().map(|d| d.settings.clone())
    }

    /// What the video loop needs of the draft: its settings and its background (the live one,
    /// unless it has its own).
    pub fn draft_view(&self) -> Option<(Settings, Option<Arc<Background>>)> {
        let d = self.draft.lock().unwrap();
        let d = d.as_ref()?;
        let bg = match &d.background {
            Some(b) => b.image.clone(),
            None => self.background(),
        };
        Some((d.settings.clone(), bg))
    }

    /// Starts preparing changes, from the live settings (if not already); returns the draft.
    pub fn start_draft(&self) -> Settings {
        let s = self.settings.lock().unwrap();
        let mut d = self.draft.lock().unwrap();
        let d = d.get_or_insert_with(|| {
            self.generation.fetch_add(1, Ordering::AcqRel);
            *self.preview.lock().unwrap() = None;
            Draft {
                settings: s.clone(),
                background: None,
            }
        });
        d.settings.clone()
    }

    /// Throws the draft away; returns whether there was one.
    pub fn discard_draft(&self) -> bool {
        let had = self.draft.lock().unwrap().take().is_some();
        if had {
            self.generation.fetch_add(1, Ordering::AcqRel);
            *self.preview.lock().unwrap() = None;
        }
        had
    }

    fn no_draft() -> PatchError {
        PatchError::Conflict("no changes are being prepared: start with POST /api/draft".into())
    }

    /// Validates and applies a partial update to the draft (only what it prepares: see
    /// [`SettingsPatch::split_draft`]); returns the draft.
    pub fn update_draft(&self, patch: &SettingsPatch) -> Result<Settings, PatchError> {
        let mut d = self.draft.lock().unwrap();
        let d = d.as_mut().ok_or_else(Self::no_draft)?;
        let new = d.settings.patched(patch, &self.available_models)?;
        if new != d.settings {
            d.settings = new;
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
        Ok(d.settings.clone())
    }

    /// Sets or removes the draft's background; returns the draft.
    pub fn set_draft_background(
        &self,
        bg: Option<Background>,
        live: Option<(LiveBackground, LiveStatus)>,
    ) -> Result<Settings, PatchError> {
        let mut d = self.draft.lock().unwrap();
        let d = d.as_mut().ok_or_else(Self::no_draft)?;
        let s = &mut d.settings;
        s.has_background_image = bg.is_some();
        s.background_kind = bg.as_ref().map(|b| b.kind);
        if bg.is_none() && s.mode == Mode::Image {
            s.mode = Mode::Blur;
        }
        s.live_background = live.as_ref().map(|l| l.0.clone());
        d.background = Some(DraftBackground {
            image: bg.map(Arc::new),
            live,
        });
        self.generation.fetch_add(1, Ordering::AcqRel);
        Ok(d.settings.clone())
    }

    /// The draft's background, if it has its own (`Some(None)`: removed), else `None`.
    pub fn draft_background(&self) -> Option<DraftBackground> {
        let d = self.draft.lock().unwrap();
        d.as_ref()?.background.clone()
    }

    /// Makes the draft live, then forgets it. `background`: the draft's own background, as
    /// [`Self::draft_background`] gave it, ready to be used live (a video moved into place);
    /// ignored if the draft has none. Returns the live settings. Blocking: does file I/O.
    pub fn apply_draft(&self, background: Option<DraftBackground>) -> Result<Settings, PatchError> {
        let mut s = self.settings.lock().unwrap();
        let draft = self
            .draft
            .lock()
            .unwrap()
            .take()
            .ok_or_else(Self::no_draft)?;
        *self.preview.lock().unwrap() = None;
        let own = draft.background.is_some();
        let mut new = s.with_draft(&draft.settings, false);
        if let (true, Some(bg)) = (own, background) {
            // Its settings follow from the background, as when it is set live.
            new.has_background_image = bg.image.is_some();
            new.mode = draft.settings.mode;
            *s = new;
            let save = bg.image.as_ref().and_then(|b| match &b.source {
                crate::background::Source::Bytes(bytes) => Some(bytes.clone()),
                crate::background::Source::Video(_) => None,
            });
            return Ok(self.replace_background(
                &mut s,
                bg.image,
                save.as_deref().map(|b| &b[..]),
                bg.live,
            ));
        }
        if new != *s {
            *s = new;
            self.generation.fetch_add(1, Ordering::AcqRel);
            self.persist("settings", |st| st.save_settings(&s));
        } else {
            self.generation.fetch_add(1, Ordering::AcqRel); // the preview goes back to live
        }
        Ok(s.clone())
    }

    /// Records the model actually running (e.g. after a failed switch, the previous one).
    pub fn set_active_model(&self, model: Option<ModelChoice>) {
        self.settings.lock().unwrap().model = model;
    }

    pub fn background(&self) -> Option<Arc<Background>> {
        self.background.lock().unwrap().clone()
    }

    pub fn store(&self) -> Option<&Store> {
        self.store.as_ref()
    }

    /// Sets or removes the background. `save` is the uploaded file to save for the next start
    /// (`None` when it is already in place, e.g. a video moved into the config directory).
    /// `live`: the link it is refreshed from, and what it shows (`None`: a one-off background).
    /// Removing the background removes the saved file. Blocking: does file I/O.
    pub fn set_background(
        &self,
        bg: Option<Background>,
        save: Option<&[u8]>,
        live: Option<(LiveBackground, LiveStatus)>,
    ) -> Settings {
        let mut s = self.settings.lock().unwrap();
        self.replace_background(&mut s, bg.map(Arc::new), save, live)
    }

    /// A new image downloaded for the live background `live`. Ignored if the background was
    /// changed meanwhile.
    pub fn set_live_background_image(
        &self,
        live: &LiveBackground,
        bg: Background,
        save: &[u8],
        status: LiveStatus,
    ) {
        let mut s = self.settings.lock().unwrap();
        if s.live_background.as_ref() == Some(live) {
            self.replace_background(
                &mut s,
                Some(Arc::new(bg)),
                Some(save),
                Some((live.clone(), status)),
            );
        }
    }

    fn replace_background(
        &self,
        s: &mut Settings,
        bg: Option<Arc<Background>>,
        save: Option<&[u8]>,
        live: Option<(LiveBackground, LiveStatus)>,
    ) -> Settings {
        s.has_background_image = bg.is_some();
        s.background_kind = bg.as_ref().map(|b| b.kind);
        if bg.is_none() && s.mode == Mode::Image {
            s.mode = Mode::Blur; // nothing left to show
        }
        let (live, live_status) = live.unzip();
        s.live_background = live;
        self.update_status(|st| st.live_background = live_status);
        let removed = bg.is_none();
        *self.background.lock().unwrap() = bg;
        self.generation.fetch_add(1, Ordering::AcqRel);
        if removed || save.is_some() {
            self.persist("the background", |st| st.save_background(save));
        }
        self.persist("settings", |st| st.save_settings(s));
        self.mirror_draft(s);
        s.clone()
    }

    pub fn favorites(&self) -> Favorites {
        self.favorites.lock().unwrap().clone()
    }

    /// Changes the favorites with `change`, then saves them; returns them, or `change`'s error.
    pub fn change_favorites<T>(
        &self,
        change: impl FnOnce(&mut Favorites) -> Result<T, String>,
    ) -> Result<Favorites, String> {
        let mut favs = self.favorites.lock().unwrap();
        let mut changed = favs.clone();
        change(&mut changed)?;
        *favs = changed;
        self.persist("the favorites", |st| st.save_favorites(&favs));
        Ok(favs.clone())
    }

    /// Puts the favorites where `layout` says; returns them.
    pub fn arrange_favorites(&self, layout: &[Arrangement]) -> Result<Favorites, String> {
        self.change_favorites(|f| f.arrange(layout))
    }

    pub fn status(&self) -> Status {
        let mut st = self.status.lock().unwrap().clone();
        st.uptime_seconds = self.start.elapsed().as_secs();
        st
    }

    pub fn update_status(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap());
    }

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// Called by the API: keep producing preview frames for the next few seconds.
    pub fn request_preview(&self) {
        self.preview_until_ms
            .store(self.now_ms() + 3000, Ordering::Release);
    }

    /// Called by the video loop: whether to publish preview frames.
    pub fn preview_wanted(&self) -> bool {
        self.now_ms() < self.preview_until_ms.load(Ordering::Acquire)
    }

    pub fn publish_preview(&self, width: u32, height: u32, yuyv: &[u8]) {
        *self.preview.lock().unwrap() = Some(Arc::new(Preview {
            width,
            height,
            yuyv: yuyv.to_vec(),
        }));
    }

    /// Forgets the preview frame, e.g. when the camera turns off: the next preview then waits
    /// for a fresh frame instead of showing the last one (with possibly outdated settings, such
    /// as the previous background).
    pub fn clear_preview(&self) {
        *self.preview.lock().unwrap() = None;
    }

    pub fn preview(&self) -> Option<Arc<Preview>> {
        self.preview.lock().unwrap().clone()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn base() -> Settings {
        Settings {
            mode: Mode::Blur,
            blur_radius: 6,
            smoothing: 0.5,
            matte_resolution: DEFAULT_MATTE_RESOLUTION,
            model: Some(ModelChoice::Rvm),
            camera_idle_timeout: IdleTimeout::Seconds(3.0),
            has_background_image: false,
            background_kind: None,
            live_background: None,
            camera: CameraSettings {
                device: "/dev/null".into(),
                format: InputFormat::Auto,
                width: 1280,
                height: 720,
                fps: 30,
                steady_framerate: true,
            },
            output: OutputSettings {
                device: "/dev/null".into(),
                width: 1280,
                height: 720,
            },
            stickers: StickerSettings::default(),
            decoration: DecorationSettings::default(),
            features: Features {
                face_decorations: true,
                face_debug: true,
                model_choice: true,
                ..Features::default()
            },
            language: Language::Auto,
        }
    }
    const ALL: &[ModelChoice] = &[ModelChoice::Rvm, ModelChoice::Mediapipe];

    #[test]
    fn valid_patch_applies_only_given_fields() {
        let p = SettingsPatch {
            blur_radius: Some(12),
            ..Default::default()
        };
        let s = base().patched(&p, ALL).unwrap();
        assert_eq!(
            s,
            Settings {
                blur_radius: 12,
                ..base()
            }
        );
    }

    #[test]
    fn out_of_range_values_are_invalid() {
        for p in [
            SettingsPatch {
                blur_radius: Some(0),
                ..Default::default()
            },
            SettingsPatch {
                blur_radius: Some(31),
                ..Default::default()
            },
            SettingsPatch {
                smoothing: Some(1.0),
                ..Default::default()
            },
            SettingsPatch {
                smoothing: Some(-0.1),
                ..Default::default()
            },
            SettingsPatch {
                matte_resolution: Some(100),
                ..Default::default()
            },
            SettingsPatch {
                matte_resolution: Some(2160),
                ..Default::default()
            },
            SettingsPatch {
                camera_idle_timeout: Some(IdleTimeout::Seconds(-1.0)),
                ..Default::default()
            },
            SettingsPatch {
                camera_idle_timeout: Some(IdleTimeout::Seconds(601.0)),
                ..Default::default()
            },
            SettingsPatch {
                camera_idle_timeout: Some(IdleTimeout::Seconds(f32::NAN)),
                ..Default::default()
            },
        ] {
            assert!(
                matches!(base().patched(&p, ALL), Err(PatchError::Invalid(_))),
                "{p:?}"
            );
        }
    }

    #[test]
    fn image_mode_needs_a_background() {
        let p = SettingsPatch {
            mode: Some(Mode::Image),
            ..Default::default()
        };
        assert!(matches!(
            base().patched(&p, ALL),
            Err(PatchError::Conflict(_))
        ));
        let with_bg = Settings {
            has_background_image: true,
            ..base()
        };
        assert_eq!(with_bg.patched(&p, ALL).unwrap().mode, Mode::Image);
    }

    #[test]
    fn unavailable_model_and_missing_segmentation_conflict() {
        let p = SettingsPatch {
            model: Some(ModelChoice::Rvm),
            ..Default::default()
        };
        assert!(matches!(
            base().patched(&p, &[ModelChoice::Mediapipe]),
            Err(PatchError::Conflict(_))
        ));
        let no_seg = Settings {
            model: None,
            mode: Mode::Passthrough,
            ..base()
        };
        let p = SettingsPatch {
            mode: Some(Mode::Blur),
            ..Default::default()
        };
        assert!(matches!(
            no_seg.patched(&p, &[]),
            Err(PatchError::Conflict(_))
        ));
    }

    #[test]
    fn device_patches_are_validated() {
        let cam = |c: CameraPatch| SettingsPatch {
            camera: Some(c),
            ..Default::default()
        };
        let ok = base()
            .patched(
                &cam(CameraPatch {
                    width: Some(640),
                    height: Some(480),
                    ..Default::default()
                }),
                ALL,
            )
            .unwrap();
        assert_eq!((ok.camera.width, ok.camera.height), (640, 480));
        for bad in [
            cam(CameraPatch {
                width: Some(641),
                ..Default::default()
            }),
            cam(CameraPatch {
                height: Some(100),
                ..Default::default()
            }),
            cam(CameraPatch {
                fps: Some(0),
                ..Default::default()
            }),
            cam(CameraPatch {
                device: Some(
                    if cfg!(target_os = "linux") {
                        "video0"
                    } else {
                        ""
                    }
                    .into(),
                ),
                ..Default::default()
            }),
        ] {
            assert!(
                matches!(base().patched(&bad, ALL), Err(PatchError::Invalid(_))),
                "{bad:?}"
            );
        }
        // Device files can only be checked for on Linux.
        let missing = cam(CameraPatch {
            device: Some("/dev/does-not-exist".into()),
            ..Default::default()
        });
        if cfg!(target_os = "linux") {
            assert!(matches!(
                base().patched(&missing, ALL),
                Err(PatchError::Conflict(_))
            ));
        }
        let out = SettingsPatch {
            output: Some(OutputPatch {
                width: Some(1920),
                height: Some(1080),
                ..Default::default()
            }),
            ..Default::default()
        };
        let s = base().patched(&out, ALL).unwrap();
        assert!(base().devices_differ(&s));
        assert!(!base().devices_differ(&base()));
    }

    #[test]
    fn decoration_patches() {
        let p = |styles: Option<&[&str]>, debug: Option<bool>| SettingsPatch {
            decoration: Some(DecorationPatch {
                styles: styles.map(|l| l.iter().map(|s| s.to_string()).collect()),
                debug,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!base().decoration.active());
        let s = base()
            .patched(&p(Some(&["sunglasses", "crown", "crown"]), None), ALL)
            .unwrap();
        assert_eq!(s.decoration.styles, ["crown", "sunglasses"]);
        assert!(s.decoration.active());
        // Switched off, the choice is kept (and can change) but nothing is drawn.
        let onoff = |enabled| SettingsPatch {
            decoration: Some(DecorationPatch {
                enabled: Some(enabled),
                ..Default::default()
            }),
            ..Default::default()
        };
        let s = s.patched(&onoff(false), ALL).unwrap();
        assert!(!s.decoration.active() && s.decoration.worn().next().is_none());
        let s = s.patched(&p(Some(&["mustache"]), None), ALL).unwrap();
        assert!(!s.decoration.active());
        assert_eq!(s.decoration.styles, ["mustache"]);
        let s = s.patched(&onoff(true), ALL).unwrap();
        assert!(s.decoration.worn().eq(["mustache"].iter()));
        let s = s
            .patched(&p(Some(&["crown", "sunglasses"]), None), ALL)
            .unwrap();
        let s = s.patched(&p(None, Some(true)), ALL).unwrap();
        assert!(s.decoration.debug);
        assert_eq!(s.decoration.styles.len(), 2, "untouched");
        let s = s.patched(&p(Some(&[]), Some(false)), ALL).unwrap();
        assert!(!s.decoration.active());
        assert!(matches!(
            s.patched(&p(Some(&["crown", "nope"]), None), ALL),
            Err(PatchError::Invalid(_))
        ));
    }

    #[test]
    fn the_language_is_a_setting() {
        let s = base();
        assert_eq!(s.language, Language::Auto);
        let patch: SettingsPatch = serde_json::from_str(r#"{"language": "de"}"#).unwrap();
        let s = s.patched(&patch, ALL).unwrap();
        assert_eq!(s.language, Language::De);
        assert_eq!(serde_json::to_value(&s).unwrap()["language"], "de");
        // Other changes keep it.
        let s = s.patched(&SettingsPatch::default(), ALL).unwrap();
        assert_eq!(s.language, Language::De);
        assert!(serde_json::from_str::<SettingsPatch>(r#"{"language": "es"}"#).is_err());
    }

    #[test]
    fn sticker_patches() {
        let p = |o: StickersPatch| SettingsPatch {
            stickers: Some(o),
            ..Default::default()
        };
        let two = vec![
            Sticker::default(),
            Sticker {
                id: 2,
                image: "kuro".into(),
                random: true,
                tags: vec![" Black ".into(), "black".into()],
                ..Sticker::default()
            },
        ];
        let s = base()
            .patched(
                &p(StickersPatch {
                    enabled: Some(true),
                    items: Some(two.clone()),
                    ..Default::default()
                }),
                ALL,
            )
            .unwrap();
        assert!(s.stickers.enabled);
        assert_eq!(s.stickers.items.len(), 2);
        assert_eq!(s.stickers.items[1].tags, ["black"], "tags normalized");
        // Changes by id.
        let s = s
            .patched(
                &p(StickersPatch {
                    update: Some(vec![StickerPatch {
                        id: 2,
                        x: Some(0.1),
                        size: Some(0.5),
                        image: Some("kin".into()),
                        ..Default::default()
                    }]),
                    ..Default::default()
                }),
                ALL,
            )
            .unwrap();
        let st = &s.stickers.items[1];
        assert_eq!((st.x, st.size, st.image.as_str()), (0.1, 0.5, "kin"));
        assert_eq!(st.y, Sticker::default().y); // untouched
        assert_eq!(s.stickers.items[0], Sticker::default());
        let update = |u: StickerPatch| {
            p(StickersPatch {
                update: Some(vec![u]),
                ..Default::default()
            })
        };
        assert!(matches!(
            s.patched(
                &update(StickerPatch {
                    id: 9,
                    ..Default::default()
                }),
                ALL
            ),
            Err(PatchError::Conflict(_))
        ));
        // Tilted and mirrored; the angle stays between -180 and 180.
        let s = s
            .patched(
                &update(StickerPatch {
                    id: 2,
                    angle: Some(-12.5),
                    flip: Some(true),
                    ..Default::default()
                }),
                ALL,
            )
            .unwrap();
        let st = &s.stickers.items[1];
        assert_eq!((st.angle, st.flip, st.x), (-12.5, true, 0.1));
        for angle in [181.0, -180.5, f32::NAN] {
            assert!(matches!(
                s.patched(
                    &update(StickerPatch {
                        id: 2,
                        angle: Some(angle),
                        ..Default::default()
                    }),
                    ALL
                ),
                Err(PatchError::Invalid(_))
            ));
        }
        // Stickers saved before they could be tilted are straight.
        let old: Sticker = serde_json::from_str(
            r#"{"id": 3, "x": 0.1, "y": 0.2, "size": 0.3, "wave": true, "image": "kuro"}"#,
        )
        .unwrap();
        assert_eq!((old.angle, old.flip), (0.0, false));
        // Disabled images and tags.
        let s = s
            .patched(
                &p(StickersPatch {
                    disabled: Some(vec!["kuro".into(), "chibi".into(), "kuro".into()]),
                    tags: Some(BTreeMap::from([(
                        "kuro".to_string(),
                        vec!["Cat".to_string(), "black".to_string()],
                    )])),
                    ..Default::default()
                }),
                ALL,
            )
            .unwrap();
        assert_eq!(s.stickers.disabled, ["chibi", "kuro"]);
        assert_eq!(s.stickers.tags["kuro"], ["black", "cat"]);
        let bad_tags = StickersPatch {
            tags: Some(BTreeMap::from([(
                "kuro".to_string(),
                vec![" ".to_string()],
            )])),
            ..Default::default()
        };
        assert!(s.patched(&p(bad_tags), ALL).is_err());
        // Invalid values.
        for bad in [
            StickerPatch {
                id: 1,
                x: Some(1.5),
                ..Default::default()
            },
            StickerPatch {
                id: 1,
                y: Some(-0.1),
                ..Default::default()
            },
            StickerPatch {
                id: 1,
                size: Some(0.0),
                ..Default::default()
            },
        ] {
            assert!(matches!(
                base().patched(&update(bad), ALL),
                Err(PatchError::Invalid(_))
            ));
        }
        let dup = vec![Sticker::default(), Sticker::default()];
        assert!(matches!(
            base().patched(
                &p(StickersPatch {
                    items: Some(dup),
                    ..Default::default()
                }),
                ALL
            ),
            Err(PatchError::Invalid(_))
        ));
        let too_many: Vec<Sticker> = (0..=MAX_STICKERS as u32)
            .map(|id| Sticker {
                id,
                ..Sticker::default()
            })
            .collect();
        assert!(
            base()
                .patched(
                    &p(StickersPatch {
                        items: Some(too_many),
                        ..Default::default()
                    }),
                    ALL
                )
                .is_err()
        );
        assert!(
            base()
                .patched(
                    &p(StickersPatch {
                        items: Some(vec![]),
                        ..Default::default()
                    }),
                    ALL
                )
                .unwrap()
                .stickers
                .items
                .is_empty()
        );
    }

    #[test]
    fn features_switched_off_are_refused_and_have_no_effect() {
        let on = Settings {
            mode: Mode::Image,
            has_background_image: true,
            stickers: StickerSettings {
                enabled: true,
                ..Default::default()
            },
            decoration: DecorationSettings {
                styles: vec!["crown".into()],
                debug: true,
                ..Default::default()
            },
            live_background: Some(LiveBackground {
                url: "https://x/a.jpg".into(),
                refresh_minutes: 10,
            }),
            ..base()
        };
        assert_eq!(on.clone().effective(), on);
        let off = on
            .patched(
                &SettingsPatch {
                    features: Some(FeaturesPatch {
                        blur: Some(false),
                        background_image: Some(false),
                        stickers: Some(false),
                        face_decorations: Some(false),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                ALL,
            )
            .unwrap();
        // Kept for later, but not in effect.
        assert_eq!((off.mode, off.stickers.enabled), (Mode::Image, true));
        let eff = off.clone().effective();
        assert_eq!(eff.mode, Mode::Passthrough);
        assert!(!eff.stickers.enabled);
        assert!(!eff.decoration.active() && eff.decoration.styles.len() == 1);
        assert_eq!(eff.live_background, None);
        // And refused.
        let refused = |p: SettingsPatch| {
            assert!(matches!(off.patched(&p, ALL), Err(PatchError::Conflict(_))));
        };
        for mode in [Mode::Blur, Mode::Image] {
            refused(SettingsPatch {
                mode: Some(mode),
                ..Default::default()
            });
        }
        refused(SettingsPatch {
            stickers: Some(StickersPatch::default()),
            ..Default::default()
        });
        refused(SettingsPatch {
            decoration: Some(DecorationPatch::default()),
            ..Default::default()
        });
        // Switching one on and using it at once works.
        let p = SettingsPatch {
            features: Some(FeaturesPatch {
                blur: Some(true),
                ..Default::default()
            }),
            mode: Some(Mode::Blur),
            ..Default::default()
        };
        assert_eq!(off.patched(&p, ALL).unwrap().effective().mode, Mode::Blur);
        // Only the face detector's debug, the model choice, the title bar and the status panel
        // are off by default.
        assert_eq!(
            Features::default(),
            Features {
                face_debug: false,
                model_choice: false,
                title_bar: false,
                status_panel: false,
                ..base().features
            }
        );
        // Switched off: no debug, and the model can't be chosen (the one in use is kept).
        let plain = Settings {
            features: Features {
                face_decorations: true,
                ..Features::default()
            },
            decoration: DecorationSettings {
                styles: vec!["crown".into()],
                debug: true,
                ..Default::default()
            },
            ..base()
        };
        let eff = plain.clone().effective();
        assert_eq!(
            (eff.decoration.styles.len(), eff.decoration.debug, eff.model),
            (1, false, plain.model)
        );
        for p in [
            SettingsPatch {
                model: Some(ModelChoice::Mediapipe),
                ..Default::default()
            },
            SettingsPatch {
                decoration: Some(DecorationPatch {
                    debug: Some(false),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ] {
            assert!(matches!(
                plain.patched(&p, ALL),
                Err(PatchError::Conflict(_))
            ));
        }
    }

    #[test]
    fn removing_the_background_leaves_image_mode() {
        let (shared, _rx) = Shared::new(
            Settings {
                mode: Mode::Image,
                has_background_image: true,
                ..base()
            },
            None,
            Status::default(),
            None,
            Library::new(None),
            Library::new(None),
        );
        let g = shared.generation();
        let s = shared.set_background(None, None, None);
        assert_eq!((s.mode, s.has_background_image), (Mode::Blur, false));
        assert!(shared.generation() > g);
    }
}
