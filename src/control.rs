// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runtime configuration shared between the video loop and the HTTP API.
//!
//! The API thread validates and stores changes and bumps a generation counter; the video loop
//! checks the counter once per frame and applies what changed. The video loop publishes status
//! (fps, timings) and, while someone is watching, the latest output frame for previews.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::persist::Store;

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
    /// Active segmentation model, `null` when segmentation is unavailable.
    pub model: Option<ModelChoice>,
    /// Whether a background image is set (required for `mode: image`).
    pub has_background_image: bool,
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
    pub model: Option<ModelChoice>,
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
        if let Some(m) = patch.model {
            if !available.contains(&m) {
                return Err(PatchError::Conflict(format!(
                    "model {m:?} is not available (available: {available:?})"
                )));
            }
            s.model = Some(m);
        }
        if let Some(mode) = patch.mode {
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
        Ok(s)
    }
}

/// A background image, already fitted to the output size.
pub struct BackgroundImage {
    /// RGB24 at output resolution.
    pub rgb: Vec<u8>,
    /// Small JPEG for previews in the UI.
    pub thumbnail_jpeg: Vec<u8>,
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
    /// Last runtime error (e.g. a failed model switch or settings save), if any.
    pub last_error: Option<String>,
    /// Where changes are saved, `null` when saving is disabled (`--no-save`).
    pub settings_file: Option<String>,
}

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

/// State shared between the video loop and the API.
pub struct Shared {
    pub start: Instant,
    /// Output frame size (fixed for the lifetime of the process).
    pub width: u32,
    pub height: u32,
    pub available_models: Vec<ModelChoice>,
    settings: Mutex<Settings>,
    /// Incremented on every settings/background change.
    generation: AtomicU64,
    background: Mutex<Option<Arc<BackgroundImage>>>,
    status: Mutex<Status>,
    /// Latest output frame (YUYV), only kept up to date while previews are requested.
    preview: Mutex<Option<Arc<Vec<u8>>>>,
    /// Previews are produced until this time (ms since `start`).
    preview_until_ms: AtomicU64,
    /// Where settings are saved (None: not saved).
    store: Option<Store>,
}

impl Shared {
    pub fn new(
        settings: Settings,
        background: Option<BackgroundImage>,
        mut status: Status,
        width: u32,
        height: u32,
        store: Option<Store>,
    ) -> Arc<Self> {
        status.settings_file = store
            .as_ref()
            .map(|s| s.settings_path().display().to_string());
        Arc::new(Self {
            start: Instant::now(),
            width,
            height,
            available_models: status.available_models.clone(),
            settings: Mutex::new(settings),
            generation: AtomicU64::new(0),
            background: Mutex::new(background.map(Arc::new)),
            status: Mutex::new(status),
            preview: Mutex::new(None),
            preview_until_ms: AtomicU64::new(0),
            store,
        })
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
            self.generation.fetch_add(1, Ordering::AcqRel);
            // Under the lock, so concurrent changes are saved in order.
            self.persist("settings", |st| st.save_settings(&s));
        }
        Ok(s.clone())
    }

    /// Records the model actually running (e.g. after a failed switch, the previous one).
    pub fn set_active_model(&self, model: Option<ModelChoice>) {
        self.settings.lock().unwrap().model = model;
    }

    pub fn background(&self) -> Option<Arc<BackgroundImage>> {
        self.background.lock().unwrap().clone()
    }

    /// Sets or removes the background image. `original` is the uploaded file, which is what gets
    /// saved (so it can be re-fitted if the output size changes). Blocking: does file I/O.
    pub fn set_background(&self, image: Option<(BackgroundImage, &[u8])>) -> Settings {
        let mut s = self.settings.lock().unwrap();
        let (image, original) = match image {
            Some((img, orig)) => (Some(img), Some(orig)),
            None => (None, None),
        };
        s.has_background_image = image.is_some();
        if image.is_none() && s.mode == Mode::Image {
            s.mode = Mode::Blur; // nothing left to show
        }
        *self.background.lock().unwrap() = image.map(Arc::new);
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.persist("the background image", |st| st.save_background(original));
        self.persist("settings", |st| st.save_settings(&s));
        s.clone()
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

    pub fn publish_preview(&self, yuyv: &[u8]) {
        *self.preview.lock().unwrap() = Some(Arc::new(yuyv.to_vec()));
    }

    pub fn preview(&self) -> Option<Arc<Vec<u8>>> {
        self.preview.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Settings {
        Settings {
            mode: Mode::Blur,
            blur_radius: 6,
            smoothing: 0.5,
            model: Some(ModelChoice::Rvm),
            has_background_image: false,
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
    fn removing_the_background_leaves_image_mode() {
        let shared = Shared::new(
            Settings {
                mode: Mode::Image,
                has_background_image: true,
                ..base()
            },
            None,
            Status::default(),
            4,
            2,
            None,
        );
        let g = shared.generation();
        let s = shared.set_background(None);
        assert_eq!((s.mode, s.has_background_image), (Mode::Blur, false));
        assert!(shared.generation() > g);
    }
}
