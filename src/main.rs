// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

mod api;
mod assets;
mod background;
mod capture;
mod control;
mod decorations;
mod effects;
mod face;
mod favorites;
mod i18n;
mod live;
mod locate;
#[cfg(windows)]
mod mf;
mod output;
mod overlay;
mod persist;
mod segment;
mod stickers;
#[cfg(any(windows, target_os = "linux"))]
mod tray;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::Parser;
use crossbeam_channel::Receiver;
use ort::environment::Environment;

use background::{Background, VideoFile};
use control::{
    CameraSettings, CameraStatus, IdleTimeout, Mode, ModelChoice, ModelStatus, OutputSettings,
    OutputStatus, Settings, Shared, Status,
};
use effects::{Blur, MaskRefiner};

/// Virtual webcam with background blur / replacement.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// Background effect at startup. Default: the saved setting, else blur.
    #[arg(short, long, value_enum, default_value_t = Mode::Blur)]
    mode: Mode,

    /// Background for `--mode image`: an image (jpg, png, webp), an animated GIF/WebP/PNG, or a
    /// video (needs ffmpeg). Scaled and cropped to fill the frame. Default: the saved one, if any.
    #[arg(short, long)]
    image: Option<PathBuf>,

    /// Blur strength, 1-30 (box radius, in quarter-resolution pixels). Default: the saved setting,
    /// else 6.
    #[arg(long, default_value_t = 6, value_parser = clap::value_parser!(u32).range(1..=30))]
    blur_radius: u32,

    /// Real camera: a /dev/video* device on Linux, a symbolic link from `GET /api/devices` (or
    /// `default`, the first camera) on Windows. Default: the saved one (if it can be opened),
    /// else /dev/video0 on Linux and `default` elsewhere.
    #[arg(long, default_value = DEFAULT_INPUT)]
    input: PathBuf,

    /// Camera pixel format. `auto` prefers MJPEG and falls back to YUYV, then NV12, then GREY
    /// (greyscale, e.g. infrared cameras), for cameras without MJPEG.
    #[arg(long, value_enum, default_value_t = capture::InputFormat::Auto)]
    input_format: capture::InputFormat,

    /// Virtual camera: the v4l2loopback device to write to on Linux (default: the saved one, if
    /// it can be opened, else /dev/video10). Windows has only one, VCam.
    #[arg(long, default_value = DEFAULT_OUTPUT)]
    output: PathBuf,

    /// Camera and output width (the web UI / API can set them separately). Default: saved.
    #[arg(long, default_value_t = 1280)]
    width: u32,

    /// Camera and output height. Default: saved.
    #[arg(long, default_value_t = 720)]
    height: u32,

    /// Camera frame rate. Default: saved.
    #[arg(long, default_value_t = 30)]
    fps: u32,

    /// Segmentation model (ONNX): Robust Video Matting or MediaPipe selfie segmentation (detected
    /// automatically). Default: the saved choice, else RVM if downloaded (scripts/fetch-rvm.sh),
    /// else MediaPipe.
    #[arg(long)]
    model: Option<PathBuf>,

    /// ONNX Runtime shared library. Default: lib/libonnxruntime.so (lib\onnxruntime.dll on
    /// Windows) next to the executable or in the source tree (see scripts/fetch-onnxruntime.sh,
    /// or scripts\fetch-onnxruntime.ps1 on Windows).
    #[arg(long)]
    onnxruntime: Option<PathBuf>,

    /// Resolution RVM works at, 144-1080, as the height of an equivalent 16:9 frame (540 =
    /// 960x540; other aspect ratios get the same pixel count), never more than the output. Higher
    /// = sharper hair edges, more CPU. Default: the saved setting, else 540.
    #[arg(long, value_name = "LINES", default_value_t = control::DEFAULT_MATTE_RESOLUTION,
          value_parser = clap::value_parser!(u32).range(144..=1080))]
    matte_resolution: u32,

    /// Exact resolution fed to RVM models, as WxH, instead of `--matte-resolution` (until the
    /// matte resolution is changed in the web UI). Ignored by fixed-size models.
    #[arg(long, value_parser = parse_size)]
    model_size: Option<(u32, u32)>,

    /// Threads used by the inference engine.
    #[arg(long, default_value_t = 2)]
    threads: usize,

    /// MediaPipe model only: temporal mask smoothing, 0 (off) .. 0.95. Higher = steadier edges,
    /// more lag on movement. (RVM is temporally stable by itself.) Default: the saved setting,
    /// else 0.5.
    #[arg(long, default_value_t = 0.5)]
    smoothing: f32,

    /// How long the camera stays on after the last app stops reading the virtual camera, in
    /// seconds, 0-600 (it covers apps that briefly close and reopen their stream). 0 turns it off
    /// right away, "never" keeps it on all the time. Default: the saved setting, else 3.
    #[arg(long, value_name = "SECONDS|never", default_value = "3", value_parser = IdleTimeout::parse)]
    camera_idle_timeout: IdleTimeout,

    /// Address of the web UI and REST API. Keep it on 127.0.0.1: the API has no authentication.
    #[arg(long, default_value = "127.0.0.1:8137")]
    http: SocketAddr,

    /// Let the camera lower its frame rate in low light (brighter but jerkier in the dark). By
    /// default vcam keeps the frame rate steady. Default: the saved setting.
    #[arg(long)]
    dynamic_framerate: bool,

    /// Don't start the web UI / REST API.
    #[arg(long)]
    no_http: bool,

    /// Don't show the tray icon (Windows, and Linux desktops with StatusNotifierItem support).
    #[cfg(any(windows, target_os = "linux"))]
    #[arg(long)]
    no_tray: bool,

    /// Open the settings page of the vcam that runs (at --http), as an app when a Chromium-based
    /// browser is installed, then quit. Waits up to 15 s for vcam to answer, e.g. right after it
    /// starts.
    #[cfg(any(windows, target_os = "linux"))]
    #[arg(long)]
    open_settings: bool,

    /// Where settings changed in the web UI / API are saved and restored from. Default:
    /// $XDG_CONFIG_HOME/vcam (~/.config/vcam) on Linux, ~/Library/Application Support/vcam on
    /// macOS, %APPDATA%\vcam on Windows.
    #[arg(long, value_name = "DIR")]
    config_dir: Option<PathBuf>,

    /// Neither restore saved settings nor save changes.
    #[arg(long)]
    no_save: bool,

    /// Debug: instead of feeding the virtual camera, process `--dump-frames` frames (default 180,
    /// ~6 s), write the last one as raw YUYV to this file and exit. View it with
    /// `ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1280x720 -i FILE out.png`.
    #[arg(long, value_name = "FILE")]
    dump: Option<PathBuf>,

    /// Debug: number of frames to process with `--dump`.
    #[arg(long, default_value_t = 180, requires = "dump")]
    dump_frames: u32,
}

const RVM_MODEL: &str = "models/rvm_mobilenetv3_fp32.onnx";
const MEDIAPIPE_MODEL: &str = "models/mediapipe_selfie_segmentation_landscape.onnx";
const FACE_MODEL: &str = "models/blaze_face_short_range.onnx";
#[cfg(windows)]
const ONNXRUNTIME_LIB: &str = "lib/onnxruntime.dll";
#[cfg(target_os = "macos")]
const ONNXRUNTIME_LIB: &str = "lib/libonnxruntime.dylib";
#[cfg(not(any(windows, target_os = "macos")))]
const ONNXRUNTIME_LIB: &str = "lib/libonnxruntime.so";

/// The camera and virtual camera used when none is given or saved.
#[cfg(target_os = "linux")]
const DEFAULT_INPUT: &str = "/dev/video0";
#[cfg(target_os = "linux")]
const DEFAULT_OUTPUT: &str = "/dev/video10";
#[cfg(not(target_os = "linux"))]
const DEFAULT_INPUT: &str = "default";
#[cfg(not(target_os = "linux"))]
const DEFAULT_OUTPUT: &str = "VCam";

fn default_onnxruntime() -> Result<PathBuf> {
    assets::find(ONNXRUNTIME_LIB).ok_or_else(|| {
        anyhow::anyhow!(
            "ONNX Runtime not found (looked for {}). Run scripts/fetch-onnxruntime.sh (.ps1 on \
             Windows) or pass --onnxruntime",
            assets::searched(ONNXRUNTIME_LIB)
        )
    })
}

/// RVM input size for `matte_resolution` (see [`Settings::matte_resolution`]): as many pixels as
/// a 16:9 frame that many lines high, same aspect ratio as the frame so the image isn't distorted.
fn default_model_size(cam_w: u32, cam_h: u32, matte_resolution: u32) -> (u32, u32) {
    // Same pixel count whatever the aspect ratio (so 4:3 costs the same as 16:9), never larger
    // than the frame itself.
    let lines = matte_resolution as f64;
    let area = lines * lines * 16.0 / 9.0;
    let scale = (area / (cam_w as f64 * cam_h as f64)).sqrt().min(1.0);
    let even = |v: f64| ((v.round() as u32) & !1).max(2);
    (even(cam_w as f64 * scale), even(cam_h as f64 * scale))
}

/// The command-line value if it was typed, else the saved one, else the command-line default.
fn prefer<T>(typed: bool, cli: T, saved: Option<T>) -> T {
    if typed { cli } else { saved.unwrap_or(cli) }
}

fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once('x').ok_or("expected WxH, e.g. 640x360")?;
    let p = |v: &str| v.trim().parse::<u32>().map_err(|e| e.to_string());
    Ok((p(w)?, p(h)?))
}

/// Probability maps (MediaPipe) need temporal smoothing and a contrast curve; RVM already outputs a
/// temporally stable alpha matte, which is used as is.
fn new_refiner(
    kind: segment::ModelKind,
    model_w: u32,
    model_h: u32,
    w: u32,
    h: u32,
    smoothing: f32,
) -> MaskRefiner {
    match kind {
        segment::ModelKind::Selfie => {
            MaskRefiner::new(model_w, model_h, w, h, smoothing, Some((0.3, 0.7)))
        }
        segment::ModelKind::Rvm => MaskRefiner::new(model_w, model_h, w, h, 0.0, None),
    }
}

fn choice_of(kind: segment::ModelKind) -> ModelChoice {
    match kind {
        segment::ModelKind::Rvm => ModelChoice::Rvm,
        segment::ModelKind::Selfie => ModelChoice::Mediapipe,
    }
}

/// Where each selectable model's file is.
struct ModelFiles {
    rvm: Option<PathBuf>,
    mediapipe: Option<PathBuf>,
}

impl ModelFiles {
    fn path(&self, choice: ModelChoice) -> Option<&PathBuf> {
        match choice {
            ModelChoice::Rvm => self.rvm.as_ref(),
            ModelChoice::Mediapipe => self.mediapipe.as_ref(),
        }
    }

    fn available(&self) -> Vec<ModelChoice> {
        [ModelChoice::Rvm, ModelChoice::Mediapipe]
            .into_iter()
            .filter(|c| self.path(*c).is_some())
            .collect()
    }
}

/// Where rendered YUYV frames go.
enum Sink {
    Camera(Box<dyn output::VirtualCamera>),
    Dump {
        path: PathBuf,
        buf: Vec<u8>,
        remaining: u32,
    },
}

impl Sink {
    fn next_frame(&mut self) -> Result<&mut [u8]> {
        match self {
            Sink::Camera(cam) => cam.next_frame(),
            Sink::Dump { buf, .. } => Ok(buf),
        }
    }

    /// Returns `false` once the sink is done.
    fn submit(&mut self) -> Result<bool> {
        match self {
            Sink::Camera(cam) => cam.submit().map(|()| true),
            Sink::Dump {
                path,
                buf,
                remaining,
            } => {
                *remaining -= 1;
                if *remaining > 0 {
                    return Ok(true);
                }
                std::fs::write(&*path, &*buf)?;
                log::info!("wrote {}", path.display());
                Ok(false)
            }
        }
    }
}

fn main() -> Result<()> {
    // The tray's D-Bus library logs every message at info: only its warnings, unless RUST_LOG
    // names it.
    env_logger::Builder::new()
        .filter_level(log::LevelFilter::Info)
        .filter_module("zbus", log::LevelFilter::Warn)
        .filter_module("tracing", log::LevelFilter::Warn)
        .parse_env(env_logger::Env::default())
        .init();
    let matches = <Args as clap::CommandFactory>::command().get_matches();
    let args = <Args as clap::FromArgMatches>::from_arg_matches(&matches)?;
    // Options typed on the command line win over saved settings, which win over defaults.
    let typed = |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);

    #[cfg(any(windows, target_os = "linux"))]
    if args.open_settings {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut addr = args.http;
        if addr.ip().is_unspecified() {
            addr.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
        }
        while std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err() {
            if Instant::now() >= deadline {
                log::warn!("nothing answers at {addr}: is vcam running?");
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if let Some(url) = tray::settings_url(Some(addr)) {
            tray::open_settings(&url);
        }
        return Ok(());
    }

    if args.width % 2 != 0 || args.height % 2 != 0 {
        bail!("width and height must be even");
    }

    let store = if args.no_save {
        None
    } else {
        args.config_dir
            .clone()
            .or_else(persist::Store::default_dir)
            .map(persist::Store::new)
    };
    let saved = match store.as_ref().map(|s| s.load()).transpose() {
        Ok(saved) => saved.unwrap_or_default(),
        Err(e) => {
            log::warn!("ignoring saved settings: {e:#}");
            persist::Saved::default()
        }
    };
    let mut mode = prefer(typed("mode"), args.mode, saved.mode);
    let mode_was_saved = !typed("mode") && saved.mode.is_some();
    let blur_radius = prefer(typed("blur_radius"), args.blur_radius, saved.blur_radius);
    let smoothing = prefer(typed("smoothing"), args.smoothing, saved.smoothing);
    let matte_resolution = prefer(
        typed("matte_resolution"),
        args.matte_resolution,
        saved.matte_resolution,
    );
    let camera_idle_timeout = prefer(
        typed("camera_idle_timeout"),
        args.camera_idle_timeout,
        saved.camera_idle_timeout,
    );

    // Devices: the command line, then saved settings. If the saved devices can't be opened (e.g. a
    // USB camera that isn't plugged in), fall back to the command-line/default ones.
    let cli_camera = CameraSettings {
        device: args.input.display().to_string(),
        format: args.input_format,
        width: args.width,
        height: args.height,
        fps: args.fps,
        steady_framerate: !args.dynamic_framerate,
    };
    let cli_output = OutputSettings {
        device: args.output.display().to_string(),
        width: args.width,
        height: args.height,
    };
    let saved_cam = saved.camera.clone();
    let saved_out = saved.output.clone();
    let camera_cfg = CameraSettings {
        device: prefer(
            typed("input"),
            cli_camera.device.clone(),
            saved_cam.as_ref().map(|c| c.device.clone()),
        ),
        format: prefer(
            typed("input_format"),
            cli_camera.format,
            saved_cam.as_ref().map(|c| c.format),
        ),
        width: prefer(
            typed("width"),
            cli_camera.width,
            saved_cam.as_ref().map(|c| c.width),
        ),
        height: prefer(
            typed("height"),
            cli_camera.height,
            saved_cam.as_ref().map(|c| c.height),
        ),
        fps: prefer(
            typed("fps"),
            cli_camera.fps,
            saved_cam.as_ref().map(|c| c.fps),
        ),
        steady_framerate: prefer(
            typed("dynamic_framerate"),
            cli_camera.steady_framerate,
            saved_cam.as_ref().map(|c| c.steady_framerate),
        ),
    };
    let output_cfg = OutputSettings {
        device: prefer(
            typed("output"),
            cli_output.device.clone(),
            saved_out.as_ref().map(|o| o.device.clone()),
        ),
        width: prefer(
            typed("width"),
            cli_output.width,
            saved_out.as_ref().map(|o| o.width),
        ),
        height: prefer(
            typed("height"),
            cli_output.height,
            saved_out.as_ref().map(|o| o.height),
        ),
    };
    let dump = args.dump.clone().map(|p| (p, args.dump_frames.max(1)));

    let (mut sink, output_cfg) = match open_sink(&output_cfg, args.fps, dump.as_ref()) {
        Ok(s) => (s, output_cfg),
        Err(e) if output_cfg != cli_output => {
            log::warn!(
                "saved output can't be used ({e:#}); using {}",
                cli_output.device
            );
            (
                open_sink(&cli_output, args.fps, dump.as_ref())?,
                cli_output.clone(),
            )
        }
        Err(e) => return Err(e),
    };
    let (w, h) = (output_cfg.width, output_cfg.height);
    // The camera starts only if it's wanted right away: an app already reads the virtual camera,
    // or the camera never turns off (or readers aren't reported). Otherwise it stays off (its
    // light too) until someone watches.
    let readers = watch_readers(&mut sink);
    let wanted = readers.is_none_or(|n| n > 0) || camera_idle_timeout == IdleTimeout::NEVER;
    let (capture, camera_cfg, camera_info) = if wanted {
        let (capture, camera_cfg) = match start_camera(&camera_cfg, w, h) {
            Ok(c) => (c, camera_cfg),
            Err(e) if camera_cfg != cli_camera => {
                log::warn!(
                    "saved camera can't be used ({e:#}); using {}",
                    cli_camera.device
                );
                (start_camera(&cli_camera, w, h)?, cli_camera.clone())
            }
            Err(e) => return Err(e),
        };
        let status = camera_status(&camera_cfg, &capture.info);
        (Some(capture), camera_cfg, status)
    } else {
        // Without opening it: is the saved camera still there? (Listing doesn't turn it on.)
        let cameras = capture::list_devices().cameras;
        let present = |cfg: &CameraSettings| cameras.iter().find(|c| c.path == cfg.device);
        let camera_cfg = if present(&camera_cfg).is_none() && camera_cfg != cli_camera {
            log::warn!(
                "saved camera {} is not connected; using {}",
                camera_cfg.device,
                cli_camera.device
            );
            cli_camera.clone()
        } else {
            camera_cfg
        };
        log::info!("no app is using the virtual camera: the camera stays off");
        // Known once the camera turns on.
        let status = CameraStatus {
            device: camera_cfg.device.clone(),
            name: present(&camera_cfg)
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            ..Default::default()
        };
        (None, camera_cfg, status)
    };

    // Segmentation. Without it (no ONNX Runtime / model) only passthrough works.
    let mut files = ModelFiles {
        rvm: assets::find(RVM_MODEL),
        mediapipe: assets::find(MEDIAPIPE_MODEL),
    };
    let model_size = args
        .model_size
        .unwrap_or(default_model_size(w, h, matte_resolution));
    let saved_model = saved.model.and_then(|c| files.path(c).cloned());
    if let Some(choice) = saved.model
        && saved_model.is_none()
        && args.model.is_none()
    {
        log::warn!("saved model {choice:?} is not installed, using the default");
    }
    let initial_path = args.model.clone().or(saved_model).or_else(|| {
        if files.rvm.is_none() {
            log::info!(
                "using the MediaPipe model; run scripts/fetch-rvm.sh for better edges (hair, \
                 neck, chair)"
            );
        }
        files.rvm.clone().or_else(|| files.mediapipe.clone())
    });
    let loaded = (|| -> Result<(Environment, segment::Segmenter, PathBuf)> {
        let path = initial_path.ok_or_else(|| {
            anyhow::anyhow!(
                "no segmentation model found (looked for {})",
                assets::searched(MEDIAPIPE_MODEL)
            )
        })?;
        let ort_path = match &args.onnxruntime {
            Some(p) => p.clone(),
            None => default_onnxruntime()?,
        };
        let env = segment::init_runtime(&ort_path)?;
        let seg = segment::Segmenter::new(&env, &path, args.threads, model_size)?;
        Ok((env, seg, path))
    })();
    let (env, initial) = match loaded {
        Ok((env, seg, path)) => {
            let choice = choice_of(seg.kind);
            // A custom --model replaces the bundled file of its kind.
            match choice {
                ModelChoice::Rvm => files.rvm = Some(path.clone()),
                ModelChoice::Mediapipe => files.mediapipe = Some(path.clone()),
            }
            (Some(env), Some((seg, path)))
        }
        Err(e) if mode == Mode::Passthrough || mode_was_saved => {
            log::warn!("segmentation unavailable, only passthrough will work: {e:#}");
            mode = Mode::Passthrough;
            files = ModelFiles {
                rvm: None,
                mediapipe: None,
            };
            (None, None)
        }
        Err(e) => return Err(e),
    };

    let bg_fps = camera_cfg.fps;
    let background: Option<Background> = match &args.image {
        Some(path) => Some(
            load_background_file(path, w, h, bg_fps)
                .map_err(|e| anyhow::anyhow!("loading background {}: {e}", path.display()))?,
        ),
        None => store
            .as_ref()
            .map(|s| s.background_path())
            .filter(|p| p.exists())
            .and_then(|p| {
                load_background_file(&p, w, h, bg_fps)
                    .inspect_err(|e| log::warn!("ignoring the saved background: {e}"))
                    .ok()
            }),
    };
    if mode == Mode::Image && background.is_none() {
        if typed("mode") {
            bail!("--mode image needs --image <PATH> (or upload an image in the web UI)");
        }
        log::warn!("saved mode is image but there is no background image; using blur");
        mode = Mode::Blur;
    }
    if let Some(s) = &store
        && (saved != persist::Saved::default() || background.is_some())
    {
        log::info!("restored settings from {}", s.settings_path().display());
    }

    // User sticker images are read from the config directory even with --no-save.
    let config_dir = args.config_dir.clone().or_else(persist::Store::default_dir);
    if let Some(d) = &config_dir {
        stickers::migrate_folder(d);
    }
    let library = stickers::Library::new(config_dir.as_ref().map(|d| d.join(stickers::FOLDER)));
    let decoration_library =
        stickers::Library::new(config_dir.map(|d| d.join(decorations::FOLDER)));
    let sticker_settings = match (saved.stickers.clone(), saved.overlay.clone()) {
        (Some(s), _) => s,
        (None, Some(old)) => {
            let custom: Vec<String> = library
                .list(&Default::default())
                .images
                .into_iter()
                .filter(|i| i.custom)
                .map(|i| i.id)
                .collect();
            let mut s = old.into_stickers(&custom);
            if control::check_stickers(&mut s.items).is_err() {
                log::warn!("ignoring the saved maneki-neko (out of range)");
                s = overlay::StickerSettings::default();
            } else {
                log::info!("the saved maneki-neko is now a sticker");
            }
            s
        }
        (None, None) => overlay::StickerSettings::default(),
    };

    let settings = Settings {
        mode,
        blur_radius,
        smoothing: smoothing.clamp(0.0, control::SMOOTHING_MAX),
        matte_resolution,
        model: initial.as_ref().map(|(s, _)| choice_of(s.kind)),
        camera_idle_timeout,
        has_background_image: background.is_some(),
        background_kind: background.as_ref().map(|b| b.kind),
        // An --image replaces the saved live background.
        live_background: saved
            .live_background
            .clone()
            .filter(|_| args.image.is_none()),
        camera: camera_cfg.clone(),
        output: output_cfg.clone(),
        stickers: sticker_settings,
        decoration: saved.decoration.clone().unwrap_or_default(),
        features: saved.features.unwrap_or_default(),
        language: saved.language.unwrap_or_default(),
    };
    i18n::set(settings.language);
    let status = Status {
        version: env!("CARGO_PKG_VERSION").into(),
        camera: camera_info,
        camera_active: capture.is_some(),
        readers,
        output: output_status(&output_cfg, dump.is_some()),
        model: initial.as_ref().map(|(s, p)| model_status(s, p)),
        available_models: files.available(),
        video_backgrounds: background::ffmpeg_available(),
        live_background: settings
            .live_background
            .as_ref()
            .map(|_| live::LiveStatus::default()),
        ..Default::default()
    };
    // Random stickers from the very first frame (later ones are picked when the camera turns off).
    let mut settings = settings;
    for (id, image) in overlay::random_picks(&library, &settings.stickers) {
        log::info!("random sticker {id}: {image}");
        if let Some(st) = settings.stickers.items.iter_mut().find(|st| st.id == id) {
            st.image = image;
        }
    }
    let (shared, device_rx) = Shared::new(
        settings,
        background,
        status,
        store,
        library.clone(),
        decoration_library.clone(),
    );
    live::spawn(shared.clone());
    if !args.no_http {
        api::serve(args.http, shared.clone())?;
    }
    #[cfg(any(windows, target_os = "linux"))]
    let _tray = if args.no_tray {
        None
    } else {
        tray::spawn(tray::settings_url((!args.no_http).then_some(args.http)))
            .inspect_err(|e| log::warn!("no tray icon: {e:#}"))
            .ok()
    };

    // Face decorations: the face model runs on the same ONNX Runtime as segmentation.
    let decorator =
        decorations::Decorator::new(env.clone(), assets::find(FACE_MODEL), decoration_library);
    let face_detection = decorator.available();
    shared.update_status(|st| st.face_detection = face_detection);
    let mut engine = Engine {
        shared: shared.clone(),
        env,
        files,
        threads: args.threads,
        model_size_override: args.model_size,
        model_size,
        width: w,
        height: h,
        fps: args.fps,
        dump,
        sink: Some(sink),
        capture,
        camera_cfg,
        output_cfg,
        camera_retry_at: None,
        readers,
        idle_since: None,
        last_placeholder: Instant::now(),
        active: None,
        loading: None,
        in_flight: false,
        blur: Box::new(Blur::new(w, h, blur_radius as usize)),
        settings: shared.settings().effective(),
        background: shared.background(),
        seen_generation: shared.generation(),
        stats: Stats::default(),
        overlay: overlay::Overlay::new(library.clone()),
        decorator,
        bg_scratch: Vec::new(),
        last_bg_frame: None,
        draft: None,
        draft_look: Look::new(library, w, h),
    };
    if let Some((seg, path)) = initial {
        engine.activate(seg, path)?;
    }
    engine.update_playback();

    log::info!("running ({mode:?}), press Ctrl+C to stop");
    install_signal_handlers();
    while !STOP.load(Ordering::Acquire) {
        let frames = engine
            .capture
            .as_ref()
            .map(|c| c.frames.clone())
            .unwrap_or_else(crossbeam_channel::never);
        crossbeam_channel::select! {
            recv(frames) -> msg => match msg {
                Ok(frame) => {
                    if !engine.process_frame(frame)? {
                        return Ok(()); // --dump finished
                    }
                }
                Err(_) => engine.camera_lost(),
            },
            recv(device_rx) -> req => {
                if let Ok(req) = req {
                    engine.handle_device_request(req);
                }
            },
            default(Duration::from_millis(100)) => engine.manage_camera(),
        }
    }
    // Ctrl+C / SIGTERM: drop everything in order, so the camera gets its original settings back,
    // the virtual camera stream is closed properly and background ffmpeg processes end.
    log::info!("stopping");
    drop(engine);
    Ok(())
}

/// Set by SIGINT/SIGTERM.
static STOP: AtomicBool = AtomicBool::new(false);

fn install_signal_handlers() {
    extern "C" fn on_signal(_: libc::c_int) {
        if STOP.swap(true, Ordering::AcqRel) {
            // Second Ctrl+C: leave right away.
            unsafe { libc::_exit(130) };
        }
    }
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
}

/// Loads a background file: an image or animation (sniffed by its first bytes), else a video.
fn load_background_file(
    path: &std::path::Path,
    w: u32,
    h: u32,
    fps: u32,
) -> Result<Background, String> {
    use std::io::Read;
    let mut header = [0u8; 64];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut header))
        .map_err(|e| e.to_string())?;
    if background::looks_like_image(&header[..n]) {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        Background::from_image_bytes(Arc::new(bytes), w, h)
    } else {
        let file = Arc::new(VideoFile {
            path: path.to_path_buf(),
            temporary: false,
        });
        Background::from_video(file, w, h, fps)
    }
}

fn open_sink(out: &OutputSettings, fps: u32, dump: Option<&(PathBuf, u32)>) -> Result<Sink> {
    Ok(match dump {
        Some((path, frames)) => Sink::Dump {
            path: path.clone(),
            buf: vec![0; (out.width * out.height * 2) as usize],
            remaining: *frames,
        },
        None => Sink::Camera(output::open(&out.device, out.width, out.height, fps)?),
    })
}

/// Starts reader tracking on a (newly opened) virtual camera: the number of apps reading it, or
/// `None` if not reported (the camera then stays on all the time).
fn watch_readers(sink: &mut Sink) -> Option<u32> {
    match sink {
        Sink::Camera(cam) => {
            if cam.watch_readers() {
                Some(cam.poll_readers().unwrap_or(0))
            } else {
                log::info!(
                    "this v4l2loopback doesn't report its readers: the camera stays on all the \
                     time"
                );
                None
            }
        }
        Sink::Dump { .. } => None,
    }
}

fn start_camera(cam: &CameraSettings, out_w: u32, out_h: u32) -> Result<capture::Capture> {
    capture::spawn(capture::CaptureConfig {
        device: std::path::Path::new(&cam.device),
        width: cam.width,
        height: cam.height,
        fps: cam.fps,
        format: cam.format,
        out_width: out_w,
        out_height: out_h,
        steady_framerate: cam.steady_framerate,
    })
}

fn camera_status(cfg: &CameraSettings, info: &capture::CameraInfo) -> CameraStatus {
    CameraStatus {
        device: cfg.device.clone(),
        name: info.name.clone(),
        format: info.format.clone(),
        width: info.width,
        height: info.height,
        framerate_control: info.framerate_control,
    }
}

fn output_status(cfg: &OutputSettings, dump: bool) -> OutputStatus {
    OutputStatus {
        device: if dump {
            "dump".into()
        } else {
            cfg.device.clone()
        },
        width: cfg.width,
        height: cfg.height,
    }
}

fn model_status(seg: &segment::Segmenter, path: &std::path::Path) -> ModelStatus {
    ModelStatus {
        choice: choice_of(seg.kind),
        path: path.display().to_string(),
        input_width: seg.width,
        input_height: seg.height,
    }
}

/// The running segmentation model.
struct ActiveModel {
    thread: SegThread,
    refiner: MaskRefiner,
    choice: ModelChoice,
    kind: segment::ModelKind,
    path: PathBuf,
    /// Model input (= mask) size.
    width: u32,
    height: u32,
}

/// Video-loop state that follows the runtime settings.
struct Engine {
    shared: Arc<Shared>,
    env: Option<Environment>,
    files: ModelFiles,
    threads: usize,
    /// `--model-size`, if given (until the matte resolution is changed); otherwise derived from
    /// the output size and the matte resolution.
    model_size_override: Option<(u32, u32)>,
    model_size: (u32, u32),
    /// Output frame size.
    width: u32,
    height: u32,
    fps: u32,
    /// `--dump` file and frame count.
    dump: Option<(PathBuf, u32)>,
    /// `None` only if an output change failed and restoring the previous one failed too.
    sink: Option<Sink>,
    /// `None` while the camera is unavailable (then retried periodically).
    capture: Option<capture::Capture>,
    camera_cfg: CameraSettings,
    output_cfg: OutputSettings,
    camera_retry_at: Option<Instant>,
    /// Apps reading the virtual camera (`None`: not reported, camera always on).
    readers: Option<u32>,
    /// When the last reader left (the camera closes after `settings.camera_idle_timeout`).
    idle_since: Option<Instant>,
    last_placeholder: Instant,
    active: Option<ActiveModel>,
    /// A model being loaded on a background thread (the active one keeps running meanwhile).
    loading: Option<(ModelChoice, PathBuf, Receiver<Result<segment::Segmenter>>)>,
    /// Whether a frame is currently being segmented.
    in_flight: bool,
    /// The background blur. Needed in both modes: the blurred background in blur mode, and the
    /// estimate of the real background behind soft edges in both.
    blur: Box<Blur>,
    settings: Settings,
    background: Option<Arc<Background>>,
    seen_generation: u64,
    stats: Stats,
    /// The stickers, drawn into the background (or on top in passthrough).
    overlay: overlay::Overlay,
    /// Finds the faces and draws the decoration on them, on top of everything.
    decorator: decorations::Decorator,
    /// Reused buffer: the new background with the stickers drawn in.
    bg_scratch: Vec<u8>,
    /// The background frame shown last (image mode), held while a newly set animated
    /// background starts up so the blur doesn't flash in between.
    last_bg_frame: Option<Arc<Vec<u8>>>,
    /// Changes being prepared (settings in effect, background): rendered for the preview only.
    draft: Option<(Settings, Option<Arc<Background>>)>,
    draft_look: Look,
}

/// What rendering a draft needs besides the live rendering's.
struct Look {
    library: stickers::Library,
    overlay: overlay::Overlay,
    /// Used when the draft's blur differs from the live one (or there is none live).
    blur: Box<Blur>,
    scratch: Vec<u8>,
    last_bg_frame: Option<Arc<Vec<u8>>>,
    /// The draft's output frame (YUYV), for the preview.
    out: Vec<u8>,
}

impl Look {
    fn new(library: stickers::Library, w: u32, h: u32) -> Self {
        Self {
            overlay: overlay::Overlay::new(library.clone()),
            library,
            blur: Box::new(Blur::new(w, h, 1)),
            scratch: Vec::new(),
            last_bg_frame: None,
            out: vec![0; (w * h * 2) as usize],
        }
    }
}

/// One way of showing the scene, live or a draft's.
struct Scene<'a> {
    settings: &'a Settings,
    background: Option<&'a Arc<Background>>,
    overlay: &'a mut overlay::Overlay,
    /// Reused buffer: the new background with the stickers drawn in.
    scratch: &'a mut Vec<u8>,
    last_bg_frame: &'a mut Option<Arc<Vec<u8>>>,
}

/// Composites `rgb` (`w x h`) into `out` (YUYV) as `scene` shows it. `seg`: the person's mask and
/// the real background behind it, blurred (`None`: no background effect).
fn render_scene(
    scene: Scene,
    rgb: &[u8],
    seg: Option<(&[u8], &[u8])>,
    w: u32,
    h: u32,
    out: &mut [u8],
) {
    let Some((mask, real_bg)) = seg.filter(|_| scene.settings.mode != Mode::Passthrough) else {
        effects::composite_to_yuyv(rgb, None, out);
        // No segmentation, so nothing to hide behind: the stickers go on top.
        scene.overlay.draw(out, w, h, &scene.settings.stickers);
        return;
    };
    // The background's current frame (animations advance on their own thread). Until a new
    // animation or video has produced its first frame, the previous background stays up; blur
    // only stands in when there is none.
    let bg_frame = match (&scene.settings.mode, scene.background) {
        (Mode::Image, Some(b)) => b
            .frame()
            .or_else(|| scene.last_bg_frame.clone())
            .filter(|f| f.len() == real_bg.len()),
        _ => None,
    };
    scene.last_bg_frame.clone_from(&bg_frame);
    let mut bg = bg_frame.as_deref().map_or(real_bg, |f| &f[..]);
    // The stickers live in the scene: draw them into (a copy of) the new background, so the
    // person is composited in front of them. `real_bg` stays sticker-free: it's the estimate of
    // what is really behind the person, used for the soft edges.
    let ov = &scene.settings.stickers;
    if ov.enabled {
        scene.scratch.clear();
        scene.scratch.extend_from_slice(bg);
        scene.overlay.draw_rgb(scene.scratch, w, h, ov);
        bg = scene.scratch;
    }
    let layers = effects::Layers {
        bg,
        mask,
        real_bg: Some(real_bg),
    };
    effects::composite_to_yuyv(rgb, Some(&layers), out);
}

impl Engine {
    /// Renders and outputs one camera frame. Returns `false` once `--dump` is done.
    fn process_frame(&mut self, frame: capture::Frame) -> Result<bool> {
        self.manage_camera();
        if self.capture.is_none() {
            return Ok(true); // the camera was just turned off
        }
        self.sync_settings();
        self.poll_model_switch()?;
        if (frame.width, frame.height) != (self.width, self.height) {
            self.recycle(frame); // from before an output size change
            return Ok(true);
        }
        let mut t0 = Instant::now();

        // A draft is rendered too while the preview is watched, and shown there.
        let preview = self.shared.preview_wanted();
        let live_seg = self.settings.mode != Mode::Passthrough;
        let draft_seg = preview
            && self
                .draft
                .as_ref()
                .is_some_and(|d| d.0.mode != Mode::Passthrough);
        let segmenting = (live_seg || draft_seg) && self.active.is_some();
        if !segmenting {
            self.drain()?;
        }
        let draft = self.draft.as_ref().filter(|_| preview);
        let (w, h) = (self.width, self.height);
        let live = Scene {
            settings: &self.settings,
            background: self.background.as_ref(),
            overlay: &mut self.overlay,
            scratch: &mut self.bg_scratch,
            last_bg_frame: &mut self.last_bg_frame,
        };
        let look = &mut self.draft_look;
        let draft_scene = draft.map(|(s, bg)| Scene {
            settings: s,
            background: bg.as_ref(),
            overlay: &mut look.overlay,
            scratch: &mut look.scratch,
            last_bg_frame: &mut look.last_bg_frame,
        });
        look.out.resize((w * h * 2) as usize, 0);
        // The frame to output now. With segmentation it is the *previous* camera frame, whose
        // mask was computed on the segmentation thread while this thread was busy.
        let out_frame = if !segmenting {
            let Some(sink) = &mut self.sink else {
                if let Some(c) = &self.capture {
                    let _ = c.pool.send(frame.rgb);
                }
                return Ok(true);
            };
            render_scene(live, &frame.rgb, None, w, h, sink.next_frame()?);
            if let Some(scene) = draft_scene {
                render_scene(scene, &frame.rgb, None, w, h, &mut look.out);
            }
            frame
        } else {
            let a = self.active.as_mut().unwrap();
            if !self.in_flight {
                // Nothing to output yet: start the pipeline with this frame.
                let raw = vec![0.0; a.thread.mask_len];
                a.thread.tx.send(SegJob { frame, raw })?;
                self.in_flight = true;
                return Ok(true);
            }
            let SegResult { job, time } = a.thread.rx.recv()??;
            t0 = Instant::now(); // don't count waiting for the segmentation thread
            let SegJob { frame: prev, raw } = job;
            let mask = a.refiner.update(&raw)?;
            // Start segmenting the new frame, then composite the previous one meanwhile.
            a.thread.tx.send(SegJob { frame, raw })?;
            let Some(sink) = &mut self.sink else {
                if let Some(c) = &self.capture {
                    let _ = c.pool.send(prev.rgb);
                }
                return Ok(true);
            };
            let (pw, ph) = (prev.width, prev.height);
            let live_bg = match live_seg {
                true => Some(self.blur.render(&prev.rgb, mask, pw, ph)?),
                false => None,
            };
            render_scene(
                live,
                &prev.rgb,
                live_bg.map(|b| (mask, b)),
                w,
                h,
                sink.next_frame()?,
            );
            if let Some(scene) = draft_scene {
                let radius = scene.settings.blur_radius;
                let draft_bg = match draft_seg {
                    false => None,
                    true if live_bg.is_some() && radius == self.settings.blur_radius => live_bg,
                    true => {
                        look.blur.set_radius(radius as usize);
                        Some(look.blur.render(&prev.rgb, mask, pw, ph)?)
                    }
                };
                render_scene(
                    scene,
                    &prev.rgb,
                    draft_bg.map(|b| (mask, b)),
                    w,
                    h,
                    &mut look.out,
                );
            }
            self.stats.seg += time;
            prev
        };
        let sink = self.sink.as_mut().expect("checked above");
        let deco = &self.settings.decoration;
        let draft_deco = draft.map(|d| &d.0.decoration).filter(|d| d.active());
        if deco.active() || draft_deco.is_some() {
            self.decorator.detect(&out_frame.rgb, w, h);
            self.stats.face += self.decorator.detect_time;
            self.stats.faces = Some(self.decorator.faces as u32);
        }
        if deco.active() {
            self.decorator.paint(sink.next_frame()?, w, h, deco);
        }
        if let Some(d) = draft_deco {
            self.decorator.paint(&mut self.draft_look.out, w, h, d);
        }
        if preview {
            let shown = match draft {
                Some(_) => &self.draft_look.out[..],
                None => sink.next_frame()?,
            };
            self.shared.publish_preview(w, h, shown);
        }
        let more = sink.submit()?;
        self.recycle(out_frame);
        self.stats.total += t0.elapsed();
        self.stats.frames += 1;
        self.stats.maybe_report(&self.shared);
        Ok(more)
    }

    /// Returns a frame buffer to the capture thread.
    fn recycle(&self, frame: capture::Frame) {
        if let Some(c) = &self.capture {
            let _ = c.pool.send(frame.rgb);
        }
    }

    fn camera_lost(&mut self) {
        let msg = format!(
            "camera {} stopped delivering frames; retrying",
            self.camera_cfg.device
        );
        log::error!("{msg}");
        self.capture = None;
        self.in_flight = false;
        self.shared.clear_preview();
        self.camera_retry_at = Some(Instant::now() + Duration::from_secs(2));
        self.shared.update_status(|st| {
            st.last_error = Some(msg);
            st.fps = 0.0;
            st.camera_active = false;
        });
    }

    /// Starts reader tracking on a (newly opened) virtual camera.
    fn watch_readers(&mut self) {
        self.readers = self.sink.as_mut().and_then(watch_readers);
        let readers = self.readers;
        self.shared.update_status(|st| st.readers = readers);
    }

    /// Whether the real camera should be running: while an app reads the virtual camera, or the
    /// web UI preview is open (someone is looking). Always when readers aren't reported, or when
    /// the camera is set to never turn off.
    fn camera_wanted(&self) -> bool {
        match (&self.sink, self.readers) {
            (Some(Sink::Camera(_)), Some(n)) => {
                n > 0
                    || self.shared.preview_wanted()
                    || self.settings.camera_idle_timeout == IdleTimeout::NEVER
            }
            _ => true,
        }
    }

    /// Opens the camera when someone watches, closes it (after a grace period, as apps sometimes
    /// restart their stream) when nobody does, and keeps the virtual camera fed while it's off so
    /// that apps still list it. Called every frame and at least every 100 ms.
    fn manage_camera(&mut self) {
        // Settings are otherwise applied per frame, and there are none while the camera is off.
        self.sync_settings();
        if let Some(Sink::Camera(cam)) = &self.sink
            && let Some(n) = cam.poll_readers()
            && Some(n) != self.readers
        {
            log::info!("virtual camera readers: {n}");
            self.readers = Some(n);
            self.shared.update_status(|st| st.readers = Some(n));
        }
        let now = Instant::now();
        if self.camera_wanted() {
            self.idle_since = None;
            if self.capture.is_none() && self.camera_retry_at.is_none_or(|t| now >= t) {
                self.open_camera();
            }
        } else if self.capture.is_some() {
            let since = *self.idle_since.get_or_insert(now);
            let grace = match self.settings.camera_idle_timeout {
                IdleTimeout::Seconds(s) => Duration::from_secs_f32(s),
                IdleTimeout::Never(_) => Duration::MAX, // not reached: the camera is wanted
            };
            if now.duration_since(since) >= grace {
                log::info!("no app is using the virtual camera: turning the camera off");
                let _ = self.drain();
                self.capture = None;
                self.idle_since = None;
                self.shared.clear_preview();
                self.pick_random_stickers();
                self.decorator.reset();
                self.shared.update_status(|st| {
                    st.camera_active = false;
                    st.fps = 0.0;
                });
            }
        }
        if self.capture.is_none() {
            self.feed_placeholder(now);
            // Render the stickers while the camera is off (e.g. the next random ones), so they
            // show from the first frame when the camera turns on.
            self.overlay
                .prepare(self.width, self.height, &self.settings.stickers);
        }
        self.update_playback();
    }

    /// Picks the random stickers' images for the next time the camera turns on. They're picked
    /// when the camera turns off, so they're rendered by then and the previous images never
    /// show. Listing the user's images reads files, so it happens on a thread of its own.
    fn pick_random_stickers(&self) {
        let st = &self.settings.stickers;
        if !(st.enabled && st.items.iter().any(|i| i.random)) {
            return;
        }
        let (shared, st) = (self.shared.clone(), st.clone());
        std::thread::spawn(move || {
            let picks = overlay::random_picks(&shared.stickers, &st);
            if picks.is_empty() {
                return;
            }
            for (id, image) in &picks {
                log::info!("random sticker {id}: {image}");
            }
            let patch = control::SettingsPatch {
                stickers: Some(control::StickersPatch {
                    update: Some(
                        picks
                            .into_iter()
                            .map(|(id, image)| control::StickerPatch {
                                id,
                                image: Some(image),
                                ..Default::default()
                            })
                            .collect(),
                    ),
                    ..Default::default()
                }),
                ..Default::default()
            };
            if let Err(e) = shared.update_settings(&patch) {
                log::warn!("could not switch the random stickers: {e:?}");
            }
        });
    }

    fn open_camera(&mut self) {
        match start_camera(&self.camera_cfg, self.width, self.height) {
            Ok(c) => {
                log::info!("camera on ({})", self.camera_cfg.device);
                let status = camera_status(&self.camera_cfg, &c.info);
                self.capture = Some(c);
                let was_retrying = self.camera_retry_at.take().is_some();
                self.shared.update_status(|st| {
                    st.camera = status;
                    st.camera_active = true;
                    if was_retrying {
                        st.last_error = None;
                    }
                });
            }
            Err(e) => {
                let msg = format!("camera {} can't be opened: {e:#}", self.camera_cfg.device);
                if self.camera_retry_at.is_none() {
                    log::error!("{msg}; retrying");
                }
                self.camera_retry_at = Some(Instant::now() + Duration::from_secs(2));
                self.shared.update_status(|st| st.last_error = Some(msg));
            }
        }
    }

    /// While the camera is off: a dark frame 10 times a second, so the virtual camera stays
    /// listed by apps (with exclusive_caps, v4l2loopback only shows it while it's fed).
    fn feed_placeholder(&mut self, now: Instant) {
        if now.duration_since(self.last_placeholder) < Duration::from_millis(100) {
            return;
        }
        self.last_placeholder = now;
        let Some(sink @ Sink::Camera(_)) = &mut self.sink else {
            return;
        };
        let res = (|| -> Result<()> {
            for px in sink.next_frame()?.as_chunks_mut::<4>().0 {
                *px = [16, 128, 16, 128]; // black in YUYV
            }
            sink.submit().map(|_| ())
        })();
        if let Err(e) = res {
            log::warn!("feeding the virtual camera failed: {e:#}");
        }
    }

    /// Applies a camera/output change from the API; on failure restores the previous devices.
    fn handle_device_request(&mut self, req: control::DeviceRequest) {
        let (old_cam, old_out) = (self.camera_cfg.clone(), self.output_cfg.clone());
        let result = self.set_devices(req.camera, req.output).map_err(|e| {
            let msg = format!("{e:#}");
            log::warn!("device change failed, restoring the previous devices: {msg}");
            if let Err(e2) = self.set_devices(old_cam, old_out) {
                let err = format!("could not restore the previous devices either: {e2:#}");
                log::error!("{err}");
                self.shared.update_status(|st| st.last_error = Some(err));
                if self.capture.is_none() {
                    self.camera_retry_at = Some(Instant::now() + Duration::from_secs(2));
                }
            }
            msg
        });
        if result.is_ok() {
            self.shared.update_status(|st| st.last_error = None);
        }
        let _ = req.reply.send(result);
    }

    fn set_devices(&mut self, camera: CameraSettings, output: OutputSettings) -> Result<()> {
        let size_changed = (output.width, output.height) != (self.width, self.height);
        if output != self.output_cfg || self.sink.is_none() {
            self.drain()?;
            log::info!(
                "output: {} {}x{}",
                output.device,
                output.width,
                output.height
            );
            // Close the current output first: the same loopback can't have two writers.
            self.sink = None;
            self.sink = Some(open_sink(&output, self.fps, self.dump.as_ref())?);
            self.output_cfg = output;
            self.watch_readers();
            let status = output_status(&self.output_cfg, self.dump.is_some());
            self.shared.update_status(|st| st.output = status);
            if size_changed {
                self.resize(self.output_cfg.width, self.output_cfg.height)?;
            }
        }
        // Only the low-light frame rate setting changed: apply it live, no camera restart.
        let same_but_framerate = CameraSettings {
            steady_framerate: self.camera_cfg.steady_framerate,
            ..camera.clone()
        } == self.camera_cfg;
        if same_but_framerate
            && !size_changed
            && let Some(c) = &mut self.capture
        {
            c.set_steady_framerate(camera.steady_framerate)?;
            self.camera_cfg = camera.clone();
        }
        if camera != self.camera_cfg || size_changed || self.capture.is_none() {
            self.drain()?;
            log::info!(
                "camera: {} {:?} {}x{} @ {} fps",
                camera.device,
                camera.format,
                camera.width,
                camera.height,
                camera.fps
            );
            self.capture = None; // release the device before (re)opening it
            let c = start_camera(&camera, self.width, self.height)?;
            let status = camera_status(&camera, &c.info);
            self.capture = Some(c);
            self.camera_cfg = camera;
            self.camera_retry_at = None;
            self.shared.update_status(|st| {
                st.camera = status;
                st.last_error = None;
            });
        }
        Ok(())
    }

    /// Adapts everything that depends on the output size.
    fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        (self.width, self.height) = (w, h);
        *self.blur = Blur::new(w, h, self.settings.blur_radius as usize);
        let model_size = self.wanted_model_size();
        let reload = model_size != self.model_size
            && self
                .active
                .as_ref()
                .is_some_and(|a| a.kind == segment::ModelKind::Rvm);
        self.model_size = model_size;
        if reload {
            // RVM's input follows the output aspect ratio: reload it at the new size.
            let a = self.active.as_ref().unwrap();
            let (env, path) = (self.env.clone().expect("model loaded"), a.path.clone());
            let seg = segment::Segmenter::new(&env, &path, self.threads, model_size)?;
            let status = model_status(&seg, &path);
            self.activate(seg, path)?;
            self.shared.update_status(|st| st.model = Some(status));
        } else if let Some(a) = &mut self.active {
            a.refiner = new_refiner(a.kind, a.width, a.height, w, h, self.settings.smoothing);
        }
        // Re-fit the background to the new size.
        let fps = self.camera_cfg.fps;
        let bg = self.shared.background().and_then(|bg| {
            bg.refit(w, h, fps)
                .inspect_err(|e| log::warn!("re-fitting the background failed: {e}"))
                .ok()
        });
        self.shared.set_frame_size(w, h, bg);
        if let Some(old) = self.shared.draft_own_background() {
            let new = old
                .refit(w, h, fps)
                .inspect_err(|e| log::warn!("re-fitting the draft's background failed: {e}"))
                .ok();
            self.shared.set_draft_refitted(&old, new);
        }
        let library = self.draft_look.library.clone();
        self.draft_look = Look::new(library, w, h);
        self.background = self.shared.background();
        self.update_playback();
        self.stats = Stats::default();
        Ok(())
    }

    /// Picks up changes made through the API.
    fn sync_settings(&mut self) {
        let generation = self.shared.generation();
        if generation == self.seen_generation {
            return;
        }
        self.seen_generation = generation;
        let old = std::mem::replace(&mut self.settings, self.shared.settings().effective());
        self.background = self.shared.background();
        let draft = self.shared.draft_view();
        if draft.is_none() && self.draft.is_some() {
            // Done preparing: let go of the draft's sprites and buffers.
            let library = self.draft_look.library.clone();
            self.draft_look = Look::new(library, self.width, self.height);
        }
        self.draft = draft.map(|(s, bg)| (s.effective(), bg));
        self.update_playback();
        let s = &self.settings;
        if s.mode != old.mode {
            log::info!("mode: {:?}", s.mode);
        }
        self.blur.set_radius(s.blur_radius as usize);
        if let Some(a) = &mut self.active
            && a.choice == ModelChoice::Mediapipe
        {
            a.refiner.set_smoothing(s.smoothing);
        }
        let wanted = s.model;
        if s.matte_resolution != old.matte_resolution {
            log::info!("matte resolution: {}", s.matte_resolution);
            self.model_size_override = None;
            let size = self.wanted_model_size();
            if size != self.model_size {
                self.model_size = size;
                // Reload RVM at the new size; the running model keeps going meanwhile.
                if wanted == Some(ModelChoice::Rvm) {
                    self.start_loading(ModelChoice::Rvm);
                }
            }
        }
        let current = self.active.as_ref().map(|a| a.choice);
        let loading = self.loading.as_ref().map(|l| l.0);
        if let Some(choice) = wanted
            && Some(choice) != current
            && Some(choice) != loading
        {
            self.start_loading(choice);
        }
    }

    /// RVM input size for the current output size and settings.
    fn wanted_model_size(&self) -> (u32, u32) {
        self.model_size_override.unwrap_or_else(|| {
            default_model_size(self.width, self.height, self.settings.matte_resolution)
        })
    }

    /// Animated backgrounds only play while they are shown (and video backgrounds' ffmpeg only
    /// runs then): in image mode, while the camera is on.
    fn update_playback(&self) {
        let on = self.capture.is_some();
        let draft = self
            .draft
            .as_ref()
            .filter(|d| d.0.mode == Mode::Image)
            .and_then(|d| d.1.as_ref());
        let same = |a: &Arc<Background>| draft.is_some_and(|d| Arc::ptr_eq(a, d));
        if let Some(bg) = &self.background {
            bg.set_playing(on && (self.settings.mode == Mode::Image || same(bg)));
        }
        if let Some(d) = draft
            && !self.background.as_ref().is_some_and(|b| Arc::ptr_eq(b, d))
        {
            d.set_playing(on);
        }
    }

    fn start_loading(&mut self, choice: ModelChoice) {
        let (Some(env), Some(path)) = (self.env.clone(), self.files.path(choice).cloned()) else {
            return;
        };
        log::info!("loading model {choice:?} from {}", path.display());
        let (tx, rx) = crossbeam_channel::bounded(1);
        let (threads, size, p) = (self.threads, self.model_size, path.clone());
        std::thread::spawn(move || {
            let _ = tx.send(segment::Segmenter::new(&env, &p, threads, size));
        });
        self.loading = Some((choice, path, rx));
        self.shared
            .update_status(|st| st.loading_model = Some(choice));
    }

    /// Swaps in a model once it has finished loading.
    fn poll_model_switch(&mut self) -> Result<()> {
        let Some((choice, _, rx)) = &self.loading else {
            return Ok(());
        };
        let Ok(result) = rx.try_recv() else {
            return Ok(());
        };
        let (choice, path) = (*choice, self.loading.take().unwrap().1);
        match result {
            Ok(seg) => {
                let status = model_status(&seg, &path);
                self.activate(seg, path)?;
                log::info!("model switched to {choice:?}");
                self.shared.update_status(|st| {
                    st.model = Some(status);
                    st.loading_model = None;
                    st.last_error = None;
                });
            }
            Err(e) => {
                let msg = format!("loading model {choice:?} failed: {e:#}");
                log::error!("{msg}");
                let current = self.active.as_ref().map(|a| a.choice);
                self.shared.set_active_model(current);
                self.settings.model = current;
                self.shared.update_status(|st| {
                    st.loading_model = None;
                    st.last_error = Some(msg);
                });
            }
        }
        Ok(())
    }

    /// Makes `seg` the running model (after finishing the frame in flight on the old one).
    fn activate(&mut self, seg: segment::Segmenter, path: PathBuf) -> Result<()> {
        self.drain()?;
        let (kind, sw, sh) = (seg.kind, seg.width, seg.height);
        let refiner = new_refiner(
            kind,
            sw,
            sh,
            self.width,
            self.height,
            self.settings.smoothing,
        );
        self.active = Some(ActiveModel {
            thread: SegThread::spawn(seg)?,
            refiner,
            choice: choice_of(kind),
            kind,
            path,
            width: sw,
            height: sh,
        });
        Ok(())
    }

    /// Waits for the frame being segmented (if any) and recycles it without output.
    fn drain(&mut self) -> Result<()> {
        if self.in_flight {
            self.in_flight = false;
            if let Some(a) = &self.active {
                let res = a.thread.rx.recv()??;
                self.recycle(res.job.frame);
            }
        }
        Ok(())
    }
}

/// A frame plus the buffers its segmentation results go into (recycled between frames).
struct SegJob {
    frame: capture::Frame,
    raw: Vec<f32>,
}

struct SegResult {
    job: SegJob,
    time: Duration,
}

/// Segmentation on its own thread, so inference of frame N+1 overlaps compositing of frame N.
/// Each mask goes back together with its own frame, so mask and image always match.
struct SegThread {
    tx: crossbeam_channel::Sender<SegJob>,
    rx: crossbeam_channel::Receiver<Result<SegResult>>,
    mask_len: usize,
}

impl SegThread {
    fn spawn(mut seg: segment::Segmenter) -> Result<Self> {
        let (tx, job_rx) = crossbeam_channel::bounded::<SegJob>(1);
        let (res_tx, rx) = crossbeam_channel::bounded(1);
        let mask_len = (seg.width * seg.height) as usize;
        std::thread::Builder::new()
            .name("segment".into())
            .spawn(move || {
                for mut job in job_rx {
                    let t = Instant::now();
                    let f = &job.frame;
                    let res =
                        seg.run(&f.rgb, f.width, f.height, &mut job.raw)
                            .map(|()| SegResult {
                                job,
                                time: t.elapsed(),
                            });
                    if res_tx.send(res).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self { tx, rx, mask_len })
    }
}

/// Frame timing: published to the API every second, logged every 5 seconds.
struct Stats {
    since: Instant,
    frames: u32,
    seg: Duration,
    total: Duration,
    /// Face detection time, and the faces found last (`None` when decorations are off).
    face: Duration,
    faces: Option<u32>,
    windows: u32,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            seg: Duration::ZERO,
            total: Duration::ZERO,
            face: Duration::ZERO,
            faces: None,
            windows: 0,
        }
    }
}

impl Stats {
    fn maybe_report(&mut self, shared: &Shared) {
        let elapsed = self.since.elapsed();
        if elapsed < Duration::from_secs(1) {
            return;
        }
        let n = self.frames.max(1) as f64;
        let fps = self.frames as f64 / elapsed.as_secs_f64();
        let composite_ms = self.total.as_secs_f64() * 1000.0 / n;
        let segmentation_ms = self.seg.as_secs_f64() * 1000.0 / n;
        let face_ms = self.face.as_secs_f64() * 1000.0 / n;
        let faces = self.faces;
        shared.update_status(|st| {
            st.fps = fps as f32;
            st.composite_ms = composite_ms as f32;
            st.segmentation_ms = segmentation_ms as f32;
            st.face_ms = face_ms as f32;
            st.faces = faces;
        });
        let windows = self.windows + 1;
        if windows.is_multiple_of(5) {
            log::info!(
                "{fps:.1} fps | per frame: {composite_ms:.2} ms compositing+output, \
                 {segmentation_ms:.2} ms segmentation (in parallel)"
            );
        }
        *self = Self {
            windows,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_size_keeps_aspect_and_cost() {
        assert_eq!(default_model_size(1280, 720, 360), (640, 360));
        assert_eq!(default_model_size(1280, 720, 540), (960, 540));
        assert_eq!(default_model_size(1920, 1080, 540), (960, 540));
        let (w, h) = default_model_size(640, 480, 360); // 4:3: about the same pixel count as 640x360
        assert_eq!((w, h), (554, 416));
        assert_eq!(default_model_size(320, 180, 540), (320, 180)); // never upscaled
        assert_eq!(default_model_size(1280, 720, 1080), (1280, 720));
    }

    /// End-to-end check of segmentation + both effects on a still image, without any camera.
    /// Run with: `VCAM_TEST_IMAGE=photo.jpg cargo test --release -- --ignored --nocapture`
    /// (`VCAM_TEST_MODEL=models/rvm_mobilenetv3_fp32.onnx` to try another model).
    /// Writes `target/test-blur.png`, `target/test-image.png` and `target/test-mask.png`.
    #[test]
    #[ignore]
    fn render_still_image() -> Result<()> {
        let src = std::env::var("VCAM_TEST_IMAGE").expect("set VCAM_TEST_IMAGE");
        let (w, h) = (1280u32, 720u32);
        let frame = background::fit(&image::open(&src)?.to_rgb8(), w, h);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let model = std::env::var("VCAM_TEST_MODEL")
            .unwrap_or_else(|_| "models/mediapipe_selfie_segmentation_landscape.onnx".into());
        let env = segment::init_runtime(&root.join(ONNXRUNTIME_LIB))?;
        let mut seg = segment::Segmenter::new(
            &env,
            &root.join(model),
            std::env::var("VCAM_TEST_THREADS").map_or(2, |t| t.parse().unwrap()),
            parse_size(&std::env::var("VCAM_TEST_SIZE").unwrap_or("640x360".into())).unwrap(),
        )?;
        if let Ok(r) = std::env::var("VCAM_TEST_RATIO") {
            seg.downsample_ratio = r.parse().unwrap();
        }
        let mut raw = vec![0.0; (seg.width * seg.height) as usize];
        // Several runs: timing, and lets recurrent models settle on the still frame.
        for _ in 0..5 {
            seg.run(&frame, w, h, &mut raw)?;
        }
        let t = Instant::now();
        for _ in 0..30 {
            seg.run(&frame, w, h, &mut raw)?;
        }
        println!(
            "segmentation: {:.2} ms/frame",
            t.elapsed().as_secs_f64() * 1000.0 / 30.0
        );
        let mut refiner = new_refiner(seg.kind, seg.width, seg.height, w, h, 0.0);
        let mask = refiner.update(&raw)?.to_vec();
        image::GrayImage::from_raw(w, h, mask.clone())
            .unwrap()
            .save(root.join("target/test-mask.png"))?;

        let gradient: Vec<u8> = (0..w * h)
            .flat_map(|i| [40, ((i % w) * 200 / w) as u8, 160])
            .collect();
        let mut blur = Blur::new(w, h, 6);
        let t = Instant::now();
        for _ in 0..50 {
            blur.render(&frame, &mask, w, h)?;
        }
        println!(
            "blur background: {:.2} ms/frame",
            t.elapsed().as_secs_f64() * 1000.0 / 50.0
        );
        image::RgbImage::from_raw(w, h, blur.render(&frame, &mask, w, h)?.to_vec())
            .unwrap()
            .save(root.join("target/test-bg.png"))?;
        let real_bg = blur.render(&frame, &mask, w, h)?.to_vec();
        for (name, bg) in [("blur", real_bg.clone()), ("image", gradient)] {
            let mut yuyv = vec![0u8; (w * h * 2) as usize];
            let layers = effects::Layers {
                bg: &bg,
                mask: &mask,
                real_bg: Some(&real_bg),
            };
            let t = Instant::now();
            for _ in 0..50 {
                effects::composite_to_yuyv(&frame, Some(&layers), &mut yuyv);
            }
            println!(
                "composite ({name}): {:.2} ms/frame",
                t.elapsed().as_secs_f64() * 1000.0 / 50.0
            );
            // YUYV -> RGB for viewing.
            let rgb: Vec<u8> = yuyv
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let (u, v) = (p[1] as f32 - 128.0, p[3] as f32 - 128.0);
                    [p[0], p[2]].into_iter().flat_map(move |y| {
                        let y = 1.164 * (y as f32 - 16.0);
                        [y + 1.596 * v, y - 0.392 * u - 0.813 * v, y + 2.017 * u]
                            .map(|c| c.clamp(0.0, 255.0) as u8)
                    })
                })
                .collect();
            image::RgbImage::from_raw(w, h, rgb)
                .unwrap()
                .save(root.join(format!("target/test-{name}.png")))?;
        }
        Ok(())
    }
}
