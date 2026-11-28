//! Real webcam input over V4L2 mmap streaming, converted to packed RGB24.
//!
//! Supported camera formats, in order of preference:
//! - **MJPEG** (`MJPG`/`JPEG`): what most USB webcams use for 720p/1080p at 30 fps.
//! - **YUYV** (YUV 4:2:2): the uncompressed format nearly every webcam also offers. Often limited
//!   to lower frame rates at high resolutions by USB bandwidth.
//! - **NV12** (YUV 4:2:0): typical of relay devices for MIPI laptop cameras (e.g. Intel IPU6
//!   with `v4l2-relayd`/libcamera).
//!
//! For each format, the frame size is the largest one within the requested size that still
//! reaches the requested frame rate (keeping the requested aspect ratio when possible), so an
//! uncompressed fallback prefers 640x360 @ 30 fps over 1280x720 @ 10 fps.

use std::path::Path;
use std::thread;

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use crossbeam_channel::{Receiver, Sender, TrySendError};
use linuxvideo::format::{FrameIntervals, FrameSizes, PixFormat, PixelFormat};
use linuxvideo::{BufType, CapabilityFlags, Device, Fract};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// A decoded RGB24 frame. The buffer is recycled through [`FramePool`] to avoid per-frame allocations.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Returns frame buffers from the consumer back to the capture thread.
pub type FramePool = Sender<Vec<u8>>;

/// What was negotiated with the camera.
#[derive(Clone, Debug)]
pub struct CameraInfo {
    /// Device name reported by the driver.
    pub name: String,
    /// Pixel format FourCC, e.g. "MJPG".
    pub format: String,
    pub width: u32,
    pub height: u32,
}

/// Camera pixel format to request.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum InputFormat {
    /// MJPEG if offered, else YUYV, else NV12.
    Auto,
    Mjpeg,
    Yuyv,
    Nv12,
}

const NV12: PixelFormat = PixelFormat::from_fourcc(*b"NV12");

impl InputFormat {
    fn pixel_formats(self) -> &'static [PixelFormat] {
        match self {
            InputFormat::Auto => &[
                PixelFormat::MJPG,
                PixelFormat::JPEG,
                PixelFormat::YUYV,
                NV12,
            ],
            InputFormat::Mjpeg => &[PixelFormat::MJPG, PixelFormat::JPEG],
            InputFormat::Yuyv => &[PixelFormat::YUYV],
            InputFormat::Nv12 => &[NV12],
        }
    }
}

pub struct CaptureConfig<'a> {
    pub device: &'a Path,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub format: InputFormat,
}

/// Opens the camera and spawns the capture/decode thread.
///
/// Frames are delivered through a channel holding at most one frame: if the consumer falls behind,
/// new frames are dropped instead of queued, so latency never builds up.
pub fn spawn(cfg: CaptureConfig<'_>) -> Result<(Receiver<Frame>, FramePool, CameraInfo)> {
    let device = Device::open(cfg.device)
        .with_context(|| format!("opening camera {}", cfg.device.display()))?;
    let caps = device.capabilities()?;
    log::info!("camera: {} ({})", caps.card(), caps.driver());
    if !caps
        .device_capabilities()
        .contains(CapabilityFlags::VIDEO_CAPTURE)
    {
        bail!("{} is not a video capture device", cfg.device.display());
    }

    let offered: Vec<PixelFormat> = device
        .formats(BufType::VIDEO_CAPTURE)
        .filter_map(|f| f.ok())
        .map(|f| f.pixel_format())
        .collect();
    let Some(&pixfmt) = cfg
        .format
        .pixel_formats()
        .iter()
        .find(|f| offered.contains(f))
    else {
        let wanted = match cfg.format {
            InputFormat::Auto => "any supported format (MJPEG, YUYV, NV12)",
            InputFormat::Mjpeg => "MJPEG",
            InputFormat::Yuyv => "YUYV",
            InputFormat::Nv12 => "NV12",
        };
        bail!(
            "{} does not offer {wanted}; it offers: {}",
            cfg.device.display(),
            offered
                .iter()
                .map(|f| f.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    };

    let (req_w, req_h) = pick_size(&device, pixfmt, cfg.width, cfg.height, cfg.fps);
    let capture = device.video_capture(PixFormat::new(req_w, req_h, pixfmt))?;
    let fmt = capture.format();
    if fmt.pixel_format() != pixfmt {
        bail!("camera refused {pixfmt} (got {})", fmt.pixel_format());
    }
    let (width, height, stride) = (fmt.width(), fmt.height(), fmt.bytes_per_line() as usize);
    if width % 2 != 0 || height % 2 != 0 {
        bail!("camera negotiated an odd frame size {width}x{height}");
    }
    match capture.set_frame_interval(Fract::new(1, cfg.fps)) {
        Ok(f) => log::info!("camera: {width}x{height} {pixfmt}, frame interval {f:?}"),
        Err(e) => log::warn!("camera: {width}x{height} {pixfmt}, could not set frame rate: {e}"),
    }
    if (width, height) != (cfg.width, cfg.height) {
        log::info!(
            "camera: using {width}x{height} instead of {}x{} ({pixfmt} can't do that size at \
             {} fps); the virtual camera uses the same size",
            cfg.width,
            cfg.height,
            cfg.fps
        );
    }

    let mut decoder = if pixfmt == PixelFormat::YUYV {
        Decoder::Yuyv {
            stride: stride.max(width as usize * 2),
        }
    } else if pixfmt == NV12 {
        Decoder::Nv12 {
            stride: stride.max(width as usize),
        }
    } else {
        Decoder::Jpeg {
            opts: DecoderOptions::default()
                .jpeg_set_out_colorspace(ColorSpace::RGB)
                .set_strict_mode(false),
            errors: 0,
        }
    };
    let mut stream = capture.into_stream()?;

    let (frame_tx, frame_rx) = crossbeam_channel::bounded::<Frame>(1);
    let (pool_tx, pool_rx) = crossbeam_channel::unbounded::<Vec<u8>>();
    let frame_len = width as usize * height as usize * 3;

    thread::Builder::new()
        .name("capture".into())
        .spawn(move || {
            let mut spare: Option<Vec<u8>> = None;
            loop {
                let mut rgb = spare
                    .take()
                    .or_else(|| pool_rx.try_recv().ok())
                    .unwrap_or_else(|| vec![0; frame_len]);
                let res = stream.dequeue(|buf| {
                    Ok(!buf.is_error() && decoder.decode(&buf, width, height, &mut rgb))
                });
                match res {
                    Ok(true) => {}
                    Ok(false) => {
                        spare = Some(rgb);
                        continue;
                    }
                    Err(e) => {
                        log::error!("camera stream error: {e}");
                        return;
                    }
                }
                match frame_tx.try_send(Frame { width, height, rgb }) {
                    Ok(()) => {}
                    // Consumer is busy: drop this frame and reuse its buffer.
                    Err(TrySendError::Full(f)) => spare = Some(f.rgb),
                    Err(TrySendError::Disconnected(_)) => return,
                }
            }
        })?;

    let info = CameraInfo {
        name: caps.card().to_string(),
        format: pixfmt.to_string(),
        width,
        height,
    };
    Ok((frame_rx, pool_tx, info))
}

/// Chooses the frame size to request for `fmt`, among sizes within the requested one: those that
/// reach `fps` first, then the same aspect ratio as requested, then the largest. Falls back to the
/// requested size (the driver then picks the closest it supports).
fn pick_size(device: &Device, fmt: PixelFormat, want_w: u32, want_h: u32, fps: u32) -> (u32, u32) {
    let sizes: Vec<(u32, u32)> = match device.frame_sizes(fmt) {
        Ok(FrameSizes::Discrete(list)) => list.iter().map(|s| (s.width(), s.height())).collect(),
        // Stepwise/continuous ranges: the driver adjusts the requested size itself.
        _ => return (want_w, want_h),
    };
    let fast_enough = |(w, h): (u32, u32)| match device.frame_intervals(fmt, w, h) {
        Ok(ivals) => 1.0 / interval_secs(&ivals) >= fps as f32 * 0.95,
        Err(_) => true, // unknown: assume it's fine
    };
    let want_aspect = want_w as f32 / want_h as f32;
    sizes
        .into_iter()
        .filter(|&(w, h)| w <= want_w && h <= want_h && w % 2 == 0 && h % 2 == 0)
        .max_by_key(|&(w, h)| {
            let same_aspect = (w as f32 / h as f32 - want_aspect).abs() < 0.02;
            (fast_enough((w, h)), same_aspect, w as u64 * h as u64)
        })
        .unwrap_or((want_w, want_h))
}

/// Shortest frame interval (fastest rate) in seconds.
fn interval_secs(ivals: &FrameIntervals) -> f32 {
    let min = ivals.min();
    min.numerator() as f32 / min.denominator().max(1) as f32
}

enum Decoder {
    Jpeg { opts: DecoderOptions, errors: u32 },
    Yuyv { stride: usize },
    Nv12 { stride: usize },
}

impl Decoder {
    /// Converts one camera buffer to RGB24. Returns `false` (frame dropped) on corrupt/short data.
    fn decode(&mut self, src: &[u8], w: u32, h: u32, rgb: &mut [u8]) -> bool {
        let (w, h) = (w as usize, h as usize);
        match self {
            Decoder::Jpeg { opts, errors } => {
                match JpegDecoder::new_with_options(src, *opts).decode_into(rgb) {
                    Ok(()) => true,
                    Err(e) => {
                        *errors += 1;
                        if *errors <= 5 {
                            log::warn!("dropping frame: JPEG decode error: {e:?}");
                        }
                        false
                    }
                }
            }
            Decoder::Yuyv { stride } => {
                if src.len() < *stride * (h - 1) + w * 2 {
                    return false;
                }
                yuyv_to_rgb(src, *stride, w, h, rgb);
                true
            }
            Decoder::Nv12 { stride } => {
                if src.len() < *stride * h + *stride * (h / 2 - 1) + w {
                    return false;
                }
                nv12_to_rgb(src, *stride, w, h, rgb);
                true
            }
        }
    }
}

/// BT.601 limited-range YCbCr -> RGB, the colour space webcams use for YUV formats.
#[inline(always)]
fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let c = 298 * (y as i32 - 16);
    let (d, e) = (u as i32 - 128, v as i32 - 128);
    let clamp = |x: i32| ((x + 128) >> 8).clamp(0, 255) as u8;
    [
        clamp(c + 409 * e),
        clamp(c - 100 * d - 208 * e),
        clamp(c + 516 * d),
    ]
}

/// Packed YUYV (Y0 U Y1 V per pixel pair) -> RGB24.
pub fn yuyv_to_rgb(src: &[u8], stride: usize, w: usize, h: usize, rgb: &mut [u8]) {
    for (y, out_row) in rgb.chunks_exact_mut(w * 3).take(h).enumerate() {
        let row = &src[y * stride..y * stride + w * 2];
        for (p, out) in row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out_row.as_chunks_mut::<6>().0)
        {
            let [y0, u, y1, v] = *p;
            let (a, b) = (yuv_to_rgb(y0, u, v), yuv_to_rgb(y1, u, v));
            *out = [a[0], a[1], a[2], b[0], b[1], b[2]];
        }
    }
}

/// NV12 (full-res Y plane, then a half-res interleaved UV plane, same stride) -> RGB24.
fn nv12_to_rgb(src: &[u8], stride: usize, w: usize, h: usize, rgb: &mut [u8]) {
    let (luma, chroma) = src.split_at(stride * h);
    for (y, out_row) in rgb.chunks_exact_mut(w * 3).take(h).enumerate() {
        let yrow = &luma[y * stride..y * stride + w];
        let uvrow = &chroma[(y / 2) * stride..(y / 2) * stride + w];
        for ((ys, uv), out) in yrow
            .as_chunks::<2>()
            .0
            .iter()
            .zip(uvrow.as_chunks::<2>().0)
            .zip(out_row.as_chunks_mut::<6>().0)
        {
            let (a, b) = (
                yuv_to_rgb(ys[0], uv[0], uv[1]),
                yuv_to_rgb(ys[1], uv[0], uv[1]),
            );
            *out = [a[0], a[1], a[2], b[0], b[1], b[2]];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Limited-range YUV for white, black, and pure red (BT.601).
    const WHITE: (u8, u8, u8) = (235, 128, 128);
    const BLACK: (u8, u8, u8) = (16, 128, 128);
    const RED: (u8, u8, u8) = (81, 90, 240);

    fn close(a: &[u8], b: &[u8]) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(*y) <= 2)
    }

    #[test]
    fn yuv_reference_colours() {
        assert!(close(
            &yuv_to_rgb(WHITE.0, WHITE.1, WHITE.2),
            &[255, 255, 255]
        ));
        assert!(close(&yuv_to_rgb(BLACK.0, BLACK.1, BLACK.2), &[0, 0, 0]));
        assert!(close(&yuv_to_rgb(RED.0, RED.1, RED.2), &[255, 0, 0]));
    }

    #[test]
    fn yuyv_with_row_padding() {
        // 2x2 image, stride 6 (2 bytes of padding per row): white pair on top, red pair below.
        let src = [
            WHITE.0, WHITE.1, WHITE.0, WHITE.2, 0xAA, 0xAA, //
            RED.0, RED.1, RED.0, RED.2, 0xAA, 0xAA,
        ];
        let mut rgb = [0u8; 12];
        yuyv_to_rgb(&src, 6, 2, 2, &mut rgb);
        assert!(close(&rgb[..6], &[255; 6]));
        assert!(close(&rgb[6..], &[255, 0, 0, 255, 0, 0]));
    }

    #[test]
    fn nv12_planes_and_chroma_subsampling() {
        // 4x2 image, stride 4: left 2x2 block red, right 2x2 block black.
        let (r, k) = (RED, BLACK);
        let src = [
            r.0, r.0, k.0, k.0, // Y row 0
            r.0, r.0, k.0, k.0, // Y row 1
            r.1, r.2, k.1, k.2, // UV row (shared by both Y rows)
        ];
        let mut rgb = [0u8; 24];
        nv12_to_rgb(&src, 4, 4, 2, &mut rgb);
        for row in rgb.as_chunks::<12>().0 {
            assert!(close(&row[..6], &[255, 0, 0, 255, 0, 0]));
            assert!(close(&row[6..], &[0; 6]));
        }
    }
}
