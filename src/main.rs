// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

mod api;
mod assets;
mod capture;
mod control;
mod effects;
mod output;
mod persist;
mod segment;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::Parser;
use crossbeam_channel::Receiver;
use ort::environment::Environment;

use control::{
    BackgroundImage, CameraStatus, Mode, ModelChoice, ModelStatus, OutputStatus, Settings, Shared,
    Status,
};
use effects::{Blur, MaskRefiner};

/// Virtual webcam with background blur / replacement.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// Background effect at startup. Default: the saved setting, else blur.
    #[arg(short, long, value_enum, default_value_t = Mode::Blur)]
    mode: Mode,

    /// Background image for `--mode image` (jpg, png, webp). Scaled and cropped to fill the frame.
    /// Default: the saved image, if any.
    #[arg(short, long)]
    image: Option<PathBuf>,

    /// Blur strength, 1-30 (box radius, in quarter-resolution pixels). Default: the saved setting,
    /// else 6.
    #[arg(long, default_value_t = 6, value_parser = clap::value_parser!(u32).range(1..=30))]
    blur_radius: u32,

    /// Real camera device.
    #[arg(long, default_value = "/dev/video0")]
    input: PathBuf,

    /// Camera pixel format. `auto` prefers MJPEG and falls back to YUYV, then NV12, for cameras
    /// without MJPEG.
    #[arg(long, value_enum, default_value_t = capture::InputFormat::Auto)]
    input_format: capture::InputFormat,

    /// v4l2loopback device to write to.
    #[arg(long, default_value = "/dev/video10")]
    output: PathBuf,

    #[arg(long, default_value_t = 1280)]
    width: u32,

    #[arg(long, default_value_t = 720)]
    height: u32,

    #[arg(long, default_value_t = 30)]
    fps: u32,

    /// Segmentation model (ONNX): Robust Video Matting or MediaPipe selfie segmentation (detected
    /// automatically). Default: the saved choice, else RVM if downloaded (scripts/fetch-rvm.sh),
    /// else MediaPipe.
    #[arg(long)]
    model: Option<PathBuf>,

    /// ONNX Runtime shared library. Default: lib/libonnxruntime.so next to the executable or in
    /// the source tree (see scripts/fetch-onnxruntime.sh).
    #[arg(long)]
    onnxruntime: Option<PathBuf>,

    /// Resolution fed to RVM models, as WxH (ignored by fixed-size models). Higher = finer edges,
    /// more CPU. Default: 640 wide (at most the camera width), camera aspect ratio.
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

    /// Address of the web UI and REST API. Keep it on 127.0.0.1: the API has no authentication.
    #[arg(long, default_value = "127.0.0.1:8137")]
    http: SocketAddr,

    /// Don't start the web UI / REST API.
    #[arg(long)]
    no_http: bool,

    /// Where settings changed in the web UI / API are saved and restored from. Default:
    /// $XDG_CONFIG_HOME/vcam (~/.config/vcam).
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
const ONNXRUNTIME_LIB: &str = "lib/libonnxruntime.so";

fn default_onnxruntime() -> Result<PathBuf> {
    assets::find(ONNXRUNTIME_LIB).ok_or_else(|| {
        anyhow::anyhow!(
            "ONNX Runtime not found (looked for {}). Run scripts/fetch-onnxruntime.sh or pass \
             --onnxruntime",
            assets::searched(ONNXRUNTIME_LIB)
        )
    })
}

/// Default RVM input size: 640 px wide (or the camera width if smaller), same aspect ratio as the
/// camera so the image isn't distorted.
fn default_model_size(cam_w: u32, cam_h: u32) -> (u32, u32) {
    let w = cam_w.min(640);
    let h = ((w as u64 * cam_h as u64 / cam_w as u64) as u32 + 1) & !1; // round to even
    (w, h)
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
fn new_refiner(seg: &segment::Segmenter, w: u32, h: u32, smoothing: f32) -> MaskRefiner {
    match seg.kind {
        segment::ModelKind::Selfie => {
            MaskRefiner::new(seg.width, seg.height, w, h, smoothing, Some((0.3, 0.7)))
        }
        segment::ModelKind::Rvm => MaskRefiner::new(seg.width, seg.height, w, h, 0.0, None),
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
    Camera(output::VirtualCam),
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
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let matches = <Args as clap::CommandFactory>::command().get_matches();
    let args = <Args as clap::FromArgMatches>::from_arg_matches(&matches)?;
    // Options typed on the command line win over saved settings, which win over defaults.
    let typed = |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);

    if args.width % 2 != 0 {
        bail!("width must be even for YUYV output");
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

    let (frames, pool, cam) = capture::spawn(capture::CaptureConfig {
        device: &args.input,
        width: args.width,
        height: args.height,
        fps: args.fps,
        format: args.input_format,
    })?;
    let (w, h) = (cam.width, cam.height);
    let mut sink = match &args.dump {
        Some(path) => Sink::Dump {
            path: path.clone(),
            buf: vec![0; (w * h * 2) as usize],
            remaining: args.dump_frames.max(1),
        },
        None => Sink::Camera(output::VirtualCam::open(&args.output, w, h, args.fps)?),
    };

    // Segmentation. Without it (no ONNX Runtime / model) only passthrough works.
    let mut files = ModelFiles {
        rvm: assets::find(RVM_MODEL),
        mediapipe: assets::find(MEDIAPIPE_MODEL),
    };
    let model_size = args.model_size.unwrap_or(default_model_size(w, h));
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

    let background: Option<BackgroundImage> = match &args.image {
        Some(path) => {
            let bytes = std::fs::read(path)
                .map_err(|e| anyhow::anyhow!("reading background image {}: {e}", path.display()))?;
            Some(
                api::decode_background(&bytes, w, h).map_err(|e| {
                    anyhow::anyhow!("loading background image {}: {e}", path.display())
                })?,
            )
        }
        None => store
            .as_ref()
            .and_then(|s| s.load_background())
            .and_then(|bytes| {
                api::decode_background(&bytes, w, h)
                    .inspect_err(|e| log::warn!("ignoring the saved background image: {e}"))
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

    let settings = Settings {
        mode,
        blur_radius,
        smoothing: smoothing.clamp(0.0, control::SMOOTHING_MAX),
        model: initial.as_ref().map(|(s, _)| choice_of(s.kind)),
        has_background_image: background.is_some(),
    };
    let status = Status {
        version: env!("CARGO_PKG_VERSION").into(),
        camera: CameraStatus {
            device: args.input.display().to_string(),
            name: cam.name.clone(),
            format: cam.format.clone(),
            width: w,
            height: h,
        },
        output: OutputStatus {
            device: match &args.dump {
                Some(_) => "dump".into(),
                None => args.output.display().to_string(),
            },
            width: w,
            height: h,
        },
        model: initial.as_ref().map(|(s, p)| model_status(s, p)),
        available_models: files.available(),
        ..Default::default()
    };
    let shared = Shared::new(settings, background, status, w, h, store);
    if !args.no_http {
        api::serve(args.http, shared.clone())?;
    }

    let mut engine = Engine {
        shared: shared.clone(),
        env,
        files,
        threads: args.threads,
        model_size,
        width: w,
        height: h,
        active: None,
        loading: None,
        in_flight: false,
        blur: Box::new(Blur::new(w, h, blur_radius as usize)),
        settings: shared.settings(),
        background: shared.background(),
        seen_generation: shared.generation(),
        pool: pool.clone(),
    };
    if let Some((seg, _)) = initial {
        engine.activate(seg)?;
    }

    let mut stats = Stats::default();
    log::info!("running ({mode:?}), press Ctrl+C to stop");

    for frame in frames.iter() {
        engine.sync_settings();
        engine.poll_model_switch()?;
        let mut t0 = Instant::now();

        let segmenting = engine.settings.mode != Mode::Passthrough && engine.active.is_some();
        // The frame to output this iteration. With segmentation it is the *previous* camera frame,
        // whose mask was computed on the segmentation thread while the main thread was busy.
        let out_frame = if !segmenting {
            engine.drain()?;
            let out = sink.next_frame()?;
            effects::composite_to_yuyv(&frame.rgb, None, out);
            frame
        } else {
            let a = engine.active.as_mut().unwrap();
            if !engine.in_flight {
                // Nothing to output yet: start the pipeline with this frame.
                let raw = vec![0.0; a.thread.mask_len];
                a.thread.tx.send(SegJob { frame, raw })?;
                engine.in_flight = true;
                continue;
            }
            let SegResult { job, time } = a.thread.rx.recv()??;
            t0 = Instant::now(); // don't count waiting for the segmentation thread
            let SegJob { frame: prev, raw } = job;
            let mask = a.refiner.update(&raw)?;
            // Start segmenting the new frame, then composite the previous one meanwhile.
            a.thread.tx.send(SegJob { frame, raw })?;
            let real_bg = engine
                .blur
                .render(&prev.rgb, mask, prev.width, prev.height)?;
            let bg = match (&engine.settings.mode, &engine.background) {
                (Mode::Image, Some(img)) => &img.rgb[..],
                _ => real_bg,
            };
            let layers = effects::Layers {
                bg,
                mask,
                real_bg: Some(real_bg),
            };
            effects::composite_to_yuyv(&prev.rgb, Some(&layers), sink.next_frame()?);
            stats.seg += time;
            prev
        };
        if shared.preview_wanted() {
            shared.publish_preview(sink.next_frame()?);
        }
        let more = sink.submit()?;
        let _ = pool.send(out_frame.rgb);
        stats.total += t0.elapsed();
        stats.frames += 1;
        stats.maybe_report(&shared);
        if !more {
            return Ok(());
        }
    }
    bail!("camera capture stopped")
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
}

/// Video-loop state that follows the runtime settings.
struct Engine {
    shared: Arc<Shared>,
    env: Option<Environment>,
    files: ModelFiles,
    threads: usize,
    model_size: (u32, u32),
    width: u32,
    height: u32,
    active: Option<ActiveModel>,
    /// A model being loaded on a background thread (the active one keeps running meanwhile).
    loading: Option<(ModelChoice, PathBuf, Receiver<Result<segment::Segmenter>>)>,
    /// Whether a frame is currently being segmented.
    in_flight: bool,
    /// The background blur. Needed in both modes: the blurred background in blur mode, and the
    /// estimate of the real background behind soft edges in both.
    blur: Box<Blur>,
    settings: Settings,
    background: Option<Arc<BackgroundImage>>,
    seen_generation: u64,
    pool: capture::FramePool,
}

impl Engine {
    /// Picks up changes made through the API.
    fn sync_settings(&mut self) {
        let generation = self.shared.generation();
        if generation == self.seen_generation {
            return;
        }
        self.seen_generation = generation;
        let old = std::mem::replace(&mut self.settings, self.shared.settings());
        self.background = self.shared.background();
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
        let current = self.active.as_ref().map(|a| a.choice);
        let loading = self.loading.as_ref().map(|l| l.0);
        if let Some(choice) = wanted
            && Some(choice) != current
            && Some(choice) != loading
        {
            self.start_loading(choice);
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
                self.activate(seg)?;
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
    fn activate(&mut self, seg: segment::Segmenter) -> Result<()> {
        self.drain()?;
        let mut refiner = new_refiner(&seg, self.width, self.height, self.settings.smoothing);
        if seg.kind == segment::ModelKind::Rvm {
            refiner.set_smoothing(0.0);
        }
        let choice = choice_of(seg.kind);
        self.active = Some(ActiveModel {
            thread: SegThread::spawn(seg)?,
            refiner,
            choice,
        });
        Ok(())
    }

    /// Waits for the frame being segmented (if any) and recycles it without output.
    fn drain(&mut self) -> Result<()> {
        if self.in_flight {
            self.in_flight = false;
            if let Some(a) = &self.active {
                let res = a.thread.rx.recv()??;
                let _ = self.pool.send(res.job.frame.rgb);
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
    windows: u32,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            seg: Duration::ZERO,
            total: Duration::ZERO,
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
        shared.update_status(|st| {
            st.fps = fps as f32;
            st.composite_ms = composite_ms as f32;
            st.segmentation_ms = segmentation_ms as f32;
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

    /// End-to-end check of segmentation + both effects on a still image, without any camera.
    /// Run with: `VCAM_TEST_IMAGE=photo.jpg cargo test --release -- --ignored --nocapture`
    /// (`VCAM_TEST_MODEL=models/rvm_mobilenetv3_fp32.onnx` to try another model).
    /// Writes `target/test-blur.png`, `target/test-image.png` and `target/test-mask.png`.
    #[test]
    #[ignore]
    fn render_still_image() -> Result<()> {
        let src = std::env::var("VCAM_TEST_IMAGE").expect("set VCAM_TEST_IMAGE");
        let (w, h) = (1280u32, 720u32);
        let frame = effects::fit_background(&image::open(&src)?, w, h);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let model = std::env::var("VCAM_TEST_MODEL")
            .unwrap_or_else(|_| "models/mediapipe_selfie_segmentation_landscape.onnx".into());
        let env = segment::init_runtime(&root.join("lib/libonnxruntime.so"))?;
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
        let mut refiner = new_refiner(&seg, w, h, 0.0);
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
