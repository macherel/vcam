// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

mod capture;
mod effects;
mod output;
mod segment;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::{Parser, ValueEnum};

use effects::{Background, Blur, MaskRefiner};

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

    /// v4l2loopback device to write to.
    #[arg(long, default_value = "/dev/video10")]
    output: PathBuf,

    #[arg(long, default_value_t = 1280)]
    width: u32,

    #[arg(long, default_value_t = 720)]
    height: u32,

    #[arg(long, default_value_t = 30)]
    fps: u32,

    /// Segmentation model (ONNX).
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/models/mediapipe_selfie_segmentation_landscape.onnx"))]
    model: PathBuf,

    /// ONNX Runtime shared library (see scripts/fetch-onnxruntime.sh).
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/lib/libonnxruntime.so"))]
    onnxruntime: PathBuf,

    /// Threads used by the inference engine.
    #[arg(long, default_value_t = 2)]
    threads: usize,

    /// Temporal mask smoothing, 0 (off) .. 0.95. Higher = steadier edges, more lag on movement.
    #[arg(long, default_value_t = 0.5)]
    smoothing: f32,

    /// Debug: instead of feeding the virtual camera, process 180 frames (~6 s, so timing stats get logged), write the last one as raw
    /// YUYV to this file and exit. View it with
    /// `ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1280x720 -i FILE out.png`.
    #[arg(long, value_name = "FILE")]
    dump: Option<PathBuf>,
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
            let seg = segment::Segmenter::new(&args.model, &args.onnxruntime, args.threads)?;
            let refiner = MaskRefiner::new(seg.width, seg.height, w, h, args.smoothing);
            let raw = vec![0.0f32; (seg.width * seg.height) as usize];
            let bg = match mode {
                Mode::Image => Background::Image(effects::load_background_image(
                    args.image.as_deref().unwrap(),
                    w,
                    h,
                )?),
                _ => Background::Blur(Blur::new(w, h, args.blur_radius)),
            };
            Some((seg, refiner, raw, bg))
        }
    };

    let mut stats = Stats::default();
    log::info!("running ({:?}), press Ctrl+C to stop", args.mode);

    for frame in frames.iter() {
        let t0 = Instant::now();
        let (fw, fh) = (frame.width, frame.height);
        let yuyv = sink.next_frame()?;
        match &mut pipeline {
            None => effects::composite_to_yuyv(&frame.rgb, None, yuyv),
            Some((seg, refiner, raw, bg)) => {
                seg.run(&frame.rgb, fw, fh, raw)?;
                let t_seg = t0.elapsed();
                let mask = refiner.update(raw)?;
                let background = bg.render(&frame.rgb, fw, fh)?;
                effects::composite_to_yuyv(&frame.rgb, Some((background, mask)), yuyv);
                stats.seg += t_seg;
            }
        }
        let more = sink.submit()?;
        let _ = pool.send(frame.rgb);
        stats.total += t0.elapsed();
        stats.frames += 1;
        stats.maybe_report();
        if !more {
            return Ok(());
        }
    }
    bail!("camera capture stopped")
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
            "{:.1} fps | per frame: {:.2} ms total ({:.2} ms segmentation)",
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
    /// Writes `target/test-blur.png`, `target/test-image.png` and `target/test-mask.png`.
    #[test]
    #[ignore]
    fn render_still_image() -> Result<()> {
        let src = std::env::var("VCAM_TEST_IMAGE").expect("set VCAM_TEST_IMAGE");
        let (w, h) = (1280u32, 720u32);
        let frame = effects::load_background_image(std::path::Path::new(&src), w, h)?;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut seg = segment::Segmenter::new(
            &root.join("models/mediapipe_selfie_segmentation_landscape.onnx"),
            &root.join("lib/libonnxruntime.so"),
            2,
        )?;
        let mut raw = vec![0.0; (seg.width * seg.height) as usize];
        seg.run(&frame, w, h, &mut raw)?;
        let mut refiner = MaskRefiner::new(seg.width, seg.height, w, h, 0.0);
        let mask = refiner.update(&raw)?.to_vec();
        image::GrayImage::from_raw(w, h, mask.clone())
            .unwrap()
            .save(root.join("target/test-mask.png"))?;

        let gradient: Vec<u8> = (0..w * h)
            .flat_map(|i| [40, ((i % w) * 200 / w) as u8, 160])
            .collect();
        let mut blur = Background::Blur(Blur::new(w, h, 6));
        for (name, bg) in [
            ("blur", blur.render(&frame, w, h)?.to_vec()),
            ("image", gradient),
        ] {
            let mut yuyv = vec![0u8; (w * h * 2) as usize];
            effects::composite_to_yuyv(&frame, Some((&bg, &mask)), &mut yuyv);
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
