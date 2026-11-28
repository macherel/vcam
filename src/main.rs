// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

mod assets;
mod capture;
mod effects;
mod output;
mod segment;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::{Parser, ValueEnum};

use effects::{Background, Blur, EdgeForeground, MaskRefiner};

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum Mode {
    /// Blur the background.
    Blur,
    /// Replace the background with an image (`--image`).
    Image,
    /// No processing; useful to check the camera -> virtual camera path.
    Passthrough,
}

/// Virtual webcam with background blur / replacement.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// Background effect.
    #[arg(short, long, value_enum, default_value_t = Mode::Blur)]
    mode: Mode,

    /// Background image for `--mode image` (jpg, png, webp). Scaled and cropped to fill the frame.
    #[arg(short, long)]
    image: Option<PathBuf>,

    /// Blur strength (box radius, in quarter-resolution pixels).
    #[arg(long, default_value_t = 6)]
    blur_radius: usize,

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
    /// automatically). Default: RVM if downloaded (scripts/fetch-rvm.sh), else MediaPipe.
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
    /// more lag on movement. (RVM is temporally stable by itself.)
    #[arg(long, default_value_t = 0.5)]
    smoothing: f32,

    /// Debug: instead of feeding the virtual camera, process 180 frames (~6 s, so timing stats get logged), write the last one as raw
    /// YUYV to this file and exit. View it with
    /// `ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1280x720 -i FILE out.png`.
    #[arg(long, value_name = "FILE")]
    dump: Option<PathBuf>,
}

const RVM_MODEL: &str = "models/rvm_mobilenetv3_fp32.onnx";
const MEDIAPIPE_MODEL: &str = "models/mediapipe_selfie_segmentation_landscape.onnx";
const ONNXRUNTIME_LIB: &str = "lib/libonnxruntime.so";

/// RVM if it has been downloaded, otherwise the bundled MediaPipe model.
fn default_model() -> Result<PathBuf> {
    if let Some(rvm) = assets::find(RVM_MODEL) {
        return Ok(rvm);
    }
    log::info!(
        "using the MediaPipe model; run scripts/fetch-rvm.sh for better edges (hair, neck, chair)"
    );
    assets::find(MEDIAPIPE_MODEL).ok_or_else(|| {
        anyhow::anyhow!(
            "no segmentation model found (looked for {})",
            assets::searched(MEDIAPIPE_MODEL)
        )
    })
}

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
    let args = Args::parse();

    if args.width % 2 != 0 {
        bail!("width must be even for YUYV output");
    }
    if args.mode == Mode::Image && args.image.is_none() {
        bail!("--mode image needs --image <PATH>");
    }

    let (frames, pool, w, h) = capture::spawn(capture::CaptureConfig {
        device: &args.input,
        width: args.width,
        height: args.height,
        fps: args.fps,
        format: args.input_format,
    })?;
    let mut sink = match &args.dump {
        Some(path) => Sink::Dump {
            path: path.clone(),
            buf: vec![0; (w * h * 2) as usize],
            remaining: 180,
        },
        None => Sink::Camera(output::VirtualCam::open(&args.output, w, h, args.fps)?),
    };

    let mut pipeline = match args.mode {
        Mode::Passthrough => None,
        mode => {
            let model = match &args.model {
                Some(m) => m.clone(),
                None => default_model()?,
            };
            let onnxruntime = match &args.onnxruntime {
                Some(p) => p.clone(),
                None => default_onnxruntime()?,
            };
            let seg = segment::Segmenter::new(
                &model,
                &onnxruntime,
                args.threads,
                args.model_size.unwrap_or(default_model_size(w, h)),
            )?;
            let refiner = new_refiner(&seg, w, h, args.smoothing);
            let bg = match mode {
                Mode::Image => Background::Image(effects::load_background_image(
                    args.image.as_deref().unwrap(),
                    w,
                    h,
                )?),
                _ => Background::Blur(Box::new(Blur::new(w, h, args.blur_radius))),
            };
            let edge_fg = (seg.kind == segment::ModelKind::Rvm)
                .then(|| EdgeForeground::new(seg.width, seg.height, w, h));
            Some(Pipeline {
                seg: SegThread::spawn(seg)?,
                refiner,
                edge_fg,
                bg,
                in_flight: false,
            })
        }
    };

    let mut stats = Stats::default();
    log::info!("running ({:?}), press Ctrl+C to stop", args.mode);

    for frame in frames.iter() {
        let mut t0 = Instant::now();
        // The frame to output this iteration. With segmentation it is the *previous* camera frame,
        // whose mask was computed on the segmentation thread while the main thread was busy.
        let out_frame = match &mut pipeline {
            None => {
                effects::composite_to_yuyv(&frame.rgb, None, sink.next_frame()?);
                frame
            }
            Some(p) => {
                let done = if p.in_flight {
                    Some(p.seg.rx.recv()??)
                } else {
                    None
                };
                let Some(SegResult { job, time }) = done else {
                    // First frame: nothing to output yet, start the pipeline.
                    let raw = vec![0.0; p.seg.mask_len];
                    p.seg.tx.send(SegJob {
                        frame,
                        raw,
                        fgr: Vec::new(),
                    })?;
                    p.in_flight = true;
                    continue;
                };
                t0 = Instant::now(); // don't count waiting for the segmentation thread
                let SegJob {
                    frame: prev,
                    raw,
                    fgr,
                } = job;
                let mask = p.refiner.update(&raw)?;
                let edge_fg = match &mut p.edge_fg {
                    Some(e) if !fgr.is_empty() => Some(e.update(&fgr)?),
                    _ => None,
                };
                // Start segmenting the new frame, then composite the previous one meanwhile.
                p.seg.tx.send(SegJob { frame, raw, fgr })?;
                let (fw, fh) = (prev.width, prev.height);
                let bg = p.bg.render(&prev.rgb, mask, fw, fh)?;
                let layers = effects::Layers { bg, mask, edge_fg };
                effects::composite_to_yuyv(&prev.rgb, Some(&layers), sink.next_frame()?);
                stats.seg += time;
                prev
            }
        };
        let more = sink.submit()?;
        let _ = pool.send(out_frame.rgb);
        stats.total += t0.elapsed();
        stats.frames += 1;
        stats.maybe_report();
        if !more {
            return Ok(());
        }
    }
    bail!("camera capture stopped")
}

struct Pipeline {
    seg: SegThread,
    refiner: MaskRefiner,
    edge_fg: Option<EdgeForeground>,
    bg: Background,
    /// Whether a frame is currently being segmented.
    in_flight: bool,
}

/// A frame plus the buffers its segmentation results go into (recycled between frames).
struct SegJob {
    frame: capture::Frame,
    raw: Vec<f32>,
    fgr: Vec<u8>,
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
                    let res = seg
                        .run(&f.rgb, f.width, f.height, &mut job.raw, &mut job.fgr)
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

struct Stats {
    since: Instant,
    frames: u32,
    seg: Duration,
    total: Duration,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            seg: Duration::ZERO,
            total: Duration::ZERO,
        }
    }
}

impl Stats {
    fn maybe_report(&mut self) {
        let elapsed = self.since.elapsed();
        if elapsed < Duration::from_secs(5) {
            return;
        }
        let n = self.frames.max(1);
        log::info!(
            "{:.1} fps | per frame: {:.2} ms compositing+output, {:.2} ms segmentation (in parallel)",
            self.frames as f64 / elapsed.as_secs_f64(),
            self.total.as_secs_f64() * 1000.0 / n as f64,
            self.seg.as_secs_f64() * 1000.0 / n as f64,
        );
        *self = Self::default();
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
        let frame = effects::load_background_image(std::path::Path::new(&src), w, h)?;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let model = std::env::var("VCAM_TEST_MODEL")
            .unwrap_or_else(|_| "models/mediapipe_selfie_segmentation_landscape.onnx".into());
        let mut seg = segment::Segmenter::new(
            &root.join(model),
            &root.join("lib/libonnxruntime.so"),
            std::env::var("VCAM_TEST_THREADS").map_or(2, |t| t.parse().unwrap()),
            parse_size(&std::env::var("VCAM_TEST_SIZE").unwrap_or("640x360".into())).unwrap(),
        )?;
        if let Ok(r) = std::env::var("VCAM_TEST_RATIO") {
            seg.downsample_ratio = r.parse().unwrap();
        }
        let mut raw = vec![0.0; (seg.width * seg.height) as usize];
        let mut fgr = Vec::new();
        // Several runs: timing, and lets recurrent models settle on the still frame.
        for _ in 0..5 {
            seg.run(&frame, w, h, &mut raw, &mut fgr)?;
        }
        let t = Instant::now();
        for _ in 0..30 {
            seg.run(&frame, w, h, &mut raw, &mut fgr)?;
        }
        println!(
            "segmentation: {:.2} ms/frame",
            t.elapsed().as_secs_f64() * 1000.0 / 30.0
        );
        let mut refiner = new_refiner(&seg, w, h, 0.0);
        let mask = refiner.update(&raw)?.to_vec();
        let mut edge = EdgeForeground::new(seg.width, seg.height, w, h);
        let edge_fg = if fgr.is_empty() {
            None
        } else {
            Some(edge.update(&fgr)?.to_vec())
        };
        image::GrayImage::from_raw(w, h, mask.clone())
            .unwrap()
            .save(root.join("target/test-mask.png"))?;

        let gradient: Vec<u8> = (0..w * h)
            .flat_map(|i| [40, ((i % w) * 200 / w) as u8, 160])
            .collect();
        let mut blur = Background::Blur(Box::new(Blur::new(w, h, 6)));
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
        for (name, bg) in [
            ("blur", blur.render(&frame, &mask, w, h)?.to_vec()),
            ("image", gradient),
        ] {
            let mut yuyv = vec![0u8; (w * h * 2) as usize];
            let layers = effects::Layers {
                bg: &bg,
                mask: &mask,
                edge_fg: edge_fg.as_deref(),
            };
            effects::composite_to_yuyv(&frame, Some(&layers), &mut yuyv);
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
