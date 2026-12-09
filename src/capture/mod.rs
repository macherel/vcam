// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Real webcam input, converted to packed RGB24 at the output size.
//!
//! The code that talks to the camera depends on the OS and lives in a backend module:
//! - [`v4l2`] (Linux): V4L2 mmap streaming.
//! - [`mediafoundation`] (Windows): a Media Foundation source reader.
//! - [`unsupported`] (everything else, for now): no cameras.
//!
//! A backend negotiates a format with the camera and hands each raw camera buffer to a
//! [`Delivery`], which decodes it ([`Encoding`]), scales it to the output size and passes it on,
//! dropping frames rather than queueing them when the consumer is busy. Everything here but the
//! backends is the same on every OS.
//!
//! Supported camera encodings, in order of preference:
//! - **MJPEG**: what most USB webcams use for 720p/1080p at 30 fps.
//! - **YUYV** (YUV 4:2:2): the uncompressed format nearly every webcam also offers. Often limited
//!   to lower frame rates at high resolutions by USB bandwidth.
//! - **NV12** (YUV 4:2:0): typical of relay devices for MIPI laptop cameras (e.g. Intel IPU6
//!   with `v4l2-relayd`/libcamera), and the native format of many Windows/macOS cameras.
//! - **GREY** (8-bit greyscale): infrared face-login cameras, monochrome industrial/microscope
//!   cameras. Shown as black and white.

use std::path::Path;

use anyhow::Result;
use clap::ValueEnum;
use crossbeam_channel::{Receiver, Sender, TrySendError};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

#[cfg(windows)]
mod mediafoundation;
#[cfg(not(any(target_os = "linux", windows)))]
mod unsupported;
#[cfg(target_os = "linux")]
mod v4l2;

#[cfg(windows)]
use mediafoundation as backend;
#[cfg(not(any(target_os = "linux", windows)))]
use unsupported as backend;
#[cfg(target_os = "linux")]
use v4l2 as backend;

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
    /// Whether the camera can be kept from lowering its frame rate in low light.
    pub framerate_control: bool,
}

/// Camera pixel format to request.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum InputFormat {
    /// MJPEG if offered, else YUYV, else NV12, else GREY.
    Auto,
    Mjpeg,
    Yuyv,
    Nv12,
    Grey,
}

impl InputFormat {
    /// How to name the format(s) this value asks for in an error message.
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    fn describe(self) -> &'static str {
        match self {
            InputFormat::Auto => "any supported format (MJPEG, YUYV, NV12, GREY)",
            InputFormat::Mjpeg => "MJPEG",
            InputFormat::Yuyv => "YUYV",
            InputFormat::Nv12 => "NV12",
            InputFormat::Grey => "GREY",
        }
    }
}

// Windows doesn't read `steady_framerate` yet; other systems read nothing.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct CaptureConfig<'a> {
    pub device: &'a Path,
    /// Requested camera size and frame rate (the camera may pick something close).
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub format: InputFormat,
    /// Size of the delivered frames: camera images are scaled (and cropped to fill) to this.
    pub out_width: u32,
    pub out_height: u32,
    /// Keep the camera from lowering its frame rate in low light.
    pub steady_framerate: bool,
}

/// A camera that a backend has started streaming into a [`Delivery`].
///
/// Dropping it stops the stream and returns only once the device is released, so that it can be
/// reopened right away; then it undoes any camera setting it changed (cameras keep some settings
/// until they are unplugged).
pub(crate) trait CameraStream {
    /// Keeps (or stops keeping) the camera from lowering its frame rate in low light. Only
    /// called when [`CameraInfo::framerate_control`] is set.
    fn set_steady_framerate(&mut self, steady: bool) -> Result<()>;
}

/// A running camera. Dropping it stops the capture and releases the device.
pub struct Capture {
    /// Frames at the output size. Disconnects if the camera fails (e.g. unplugged).
    pub frames: Receiver<Frame>,
    /// Returns frame buffers to the capture thread.
    pub pool: FramePool,
    pub info: CameraInfo,
    stream: Box<dyn CameraStream>,
}

impl Capture {
    /// Keeps (or stops keeping) the camera from lowering its frame rate in low light, live.
    pub fn set_steady_framerate(&mut self, steady: bool) -> Result<()> {
        if !self.info.framerate_control {
            return Ok(()); // the camera has no such control
        }
        self.stream.set_steady_framerate(steady)
    }
}

/// Opens the camera and starts delivering frames.
///
/// Frames are delivered through a channel holding at most one frame: if the consumer falls behind,
/// new frames are dropped instead of queued, so latency never builds up.
pub fn spawn(cfg: CaptureConfig<'_>) -> Result<Capture> {
    let (frame_tx, frame_rx) = crossbeam_channel::bounded::<Frame>(1);
    let (pool_tx, pool_rx) = crossbeam_channel::unbounded::<Vec<u8>>();
    let outlet = Outlet {
        frames: frame_tx,
        pool: pool_rx,
        width: cfg.out_width,
        height: cfg.out_height,
    };
    let (info, stream) = backend::open(&cfg, outlet)?;
    Ok(Capture {
        frames: frame_rx,
        pool: pool_tx,
        info,
        stream,
    })
}

/// Lists the cameras (with formats, sizes and frame rates) and the virtual cameras vcam can
/// write to. Only queries the devices; listing a device that is in use is fine.
pub fn list_devices() -> DeviceList {
    backend::list_devices()
}

/// Chooses the frame size to request among the camera's `sizes` (width, height, highest frame
/// rate if known), within the requested size: those that reach `fps` first (unknown rates are
/// assumed to), then the same aspect ratio as requested, then the largest. `None` if no size
/// fits.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
pub(crate) fn pick_size(
    sizes: &[(u32, u32, Option<f32>)],
    want_w: u32,
    want_h: u32,
    fps: u32,
) -> Option<(u32, u32)> {
    let want_aspect = want_w as f32 / want_h as f32;
    sizes
        .iter()
        .filter(|&&(w, h, _)| w <= want_w && h <= want_h && w % 2 == 0 && h % 2 == 0)
        .max_by_key(|&&(w, h, max_fps)| {
            let fast_enough = max_fps.is_none_or(|f| f >= fps as f32 * 0.95);
            let same_aspect = (w as f32 / h as f32 - want_aspect).abs() < 0.02;
            (fast_enough, same_aspect, w as u64 * h as u64)
        })
        .map(|&(w, h, _)| (w, h))
}

// ---------------------------------------------------------------------------------------------
// Delivery: shared by the backends
// ---------------------------------------------------------------------------------------------

/// How the camera encodes its frames, with the row stride (bytes per line) of uncompressed ones.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
pub(crate) enum Encoding {
    Mjpeg,
    Yuyv { stride: usize },
    Nv12 { stride: usize },
    Grey { stride: usize },
}

/// Where a backend's frames go, before the camera's format is known.
pub(crate) struct Outlet {
    frames: Sender<Frame>,
    pool: Receiver<Vec<u8>>,
    width: u32,
    height: u32,
}

#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
impl Outlet {
    /// Starts delivering frames of `width` x `height` in `encoding`.
    pub fn delivery(self, width: u32, height: u32, encoding: Encoding) -> Delivery {
        let (out_w, out_h) = (self.width, self.height);
        if (width, height) != (out_w, out_h) {
            log::info!("camera: scaling {width}x{height} to the {out_w}x{out_h} output");
        }
        let decoder = match encoding {
            Encoding::Mjpeg => Decoder::Jpeg {
                opts: DecoderOptions::default()
                    .jpeg_set_out_colorspace(ColorSpace::RGB)
                    .set_strict_mode(false),
                errors: 0,
            },
            Encoding::Yuyv { stride } => Decoder::Yuyv {
                stride: stride.max(width as usize * 2),
            },
            Encoding::Nv12 { stride } => Decoder::Nv12 {
                stride: stride.max(width as usize),
            },
            Encoding::Grey { stride } => Decoder::Grey {
                stride: stride.max(width as usize),
            },
        };
        // Scaling: decode into a camera-size buffer, then resize into the output-size frame.
        let scaler = ((width, height) != (out_w, out_h)).then(|| Scaler {
            buf: vec![0u8; width as usize * height as usize * 3],
            resizer: Resizer::new(),
            opts: ResizeOptions::new()
                .resize_alg(ResizeAlg::Convolution(FilterType::Bilinear))
                .fit_into_destination(None),
        });
        Delivery {
            outlet: self,
            width,
            height,
            decoder,
            scaler,
            spare: None,
        }
    }
}

struct Scaler {
    /// The decoded camera-size image.
    buf: Vec<u8>,
    resizer: Resizer,
    opts: ResizeOptions,
}

/// Turns raw camera buffers into output frames. Owned by the backend's capture thread (or
/// callback).
pub(crate) struct Delivery {
    outlet: Outlet,
    /// Camera frame size.
    width: u32,
    height: u32,
    decoder: Decoder,
    scaler: Option<Scaler>,
    /// A frame buffer kept from a dropped frame, to reuse for the next one.
    spare: Option<Vec<u8>>,
}

#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
impl Delivery {
    /// Decodes one camera buffer, scales it to the output size and passes it on. Corrupt buffers
    /// are dropped, and so are frames that arrive while the consumer is still busy with the
    /// previous one. Returns `false` once the consumer is gone: time to stop the camera.
    pub fn deliver(&mut self, buf: &[u8]) -> bool {
        let frame_len = self.outlet.width as usize * self.outlet.height as usize * 3;
        let mut rgb = self
            .spare
            .take()
            .or_else(|| self.outlet.pool.try_recv().ok())
            .filter(|b| b.len() == frame_len)
            .unwrap_or_else(|| vec![0; frame_len]);
        let (w, h) = (self.width, self.height);
        let ok = match &mut self.scaler {
            None => self.decoder.decode(buf, w, h, &mut rgb),
            Some(s) => {
                self.decoder.decode(buf, w, h, &mut s.buf)
                    && scale(
                        &mut s.resizer,
                        &s.opts,
                        &s.buf,
                        (w, h),
                        &mut rgb,
                        (self.outlet.width, self.outlet.height),
                    )
            }
        };
        if !ok {
            self.spare = Some(rgb);
            return true;
        }
        let frame = Frame {
            width: self.outlet.width,
            height: self.outlet.height,
            rgb,
        };
        match self.outlet.frames.try_send(frame) {
            Ok(()) => true,
            // Consumer is busy: drop this frame and reuse its buffer.
            Err(TrySendError::Full(f)) => {
                self.spare = Some(f.rgb);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

fn scale(
    resizer: &mut Resizer,
    opts: &ResizeOptions,
    src: &[u8],
    (sw, sh): (u32, u32),
    dst: &mut [u8],
    (dw, dh): (u32, u32),
) -> bool {
    let res = (|| -> Result<()> {
        let src = ImageRef::new(sw, sh, src, PixelType::U8x3)?;
        let mut dst = Image::from_slice_u8(dw, dh, dst, PixelType::U8x3)?;
        resizer.resize(&src, &mut dst, opts)?;
        Ok(())
    })();
    res.inspect_err(|e| log::warn!("dropping frame: scaling failed: {e}"))
        .is_ok()
}

// ---------------------------------------------------------------------------------------------
// Device discovery
// ---------------------------------------------------------------------------------------------

/// Video devices found on the system.
#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct DeviceList {
    pub cameras: Vec<CameraDevice>,
    /// Virtual cameras vcam can write to (v4l2loopback devices on Linux).
    pub outputs: Vec<OutputDevice>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CameraDevice {
    /// Device path, e.g. `/dev/video0`.
    pub path: String,
    pub name: String,
    /// A virtual device (e.g. v4l2loopback) rather than a real camera.
    pub loopback: bool,
    pub formats: Vec<CameraFormat>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CameraFormat {
    /// FourCC, e.g. `MJPG`.
    pub fourcc: String,
    /// Value for `camera.format` in `PATCH /api/config`, `null` if vcam can't read this format.
    pub input_format: Option<InputFormat>,
    /// Discrete sizes (empty if the camera accepts a range).
    pub sizes: Vec<CameraSize>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CameraSize {
    pub width: u32,
    pub height: u32,
    /// Highest frame rate at this size, if known.
    pub max_fps: Option<f32>,
    /// Frame rates the camera offers at this size, highest first, rounded to whole frames per
    /// second (the values to use for `camera.fps`). Empty if unknown.
    pub fps: Vec<u32>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct OutputDevice {
    pub path: String,
    pub name: String,
}

// ---------------------------------------------------------------------------------------------
// Pixel conversion
// ---------------------------------------------------------------------------------------------

enum Decoder {
    Jpeg { opts: DecoderOptions, errors: u32 },
    Yuyv { stride: usize },
    Nv12 { stride: usize },
    Grey { stride: usize },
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
            Decoder::Grey { stride } => {
                if src.len() < *stride * (h - 1) + w {
                    return false;
                }
                grey_to_rgb(src, *stride, w, h, rgb);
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

/// 8-bit greyscale (full range, as V4L2 GREY cameras deliver it) -> RGB24 with R = G = B.
fn grey_to_rgb(src: &[u8], stride: usize, w: usize, h: usize, rgb: &mut [u8]) {
    for (y, out_row) in rgb.chunks_exact_mut(w * 3).take(h).enumerate() {
        let row = &src[y * stride..y * stride + w];
        for (&v, out) in row.iter().zip(out_row.as_chunks_mut::<3>().0) {
            *out = [v, v, v];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_with_row_padding() {
        // 3x2 image, stride 4 (1 byte of padding per row).
        let src = [0, 128, 255, 0xAA, 10, 20, 30, 0xAA];
        let mut rgb = [0u8; 18];
        grey_to_rgb(&src, 4, 3, 2, &mut rgb);
        assert_eq!(
            rgb,
            [
                0, 0, 0, 128, 128, 128, 255, 255, 255, 10, 10, 10, 20, 20, 20, 30, 30, 30
            ]
        );
    }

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

    #[test]
    fn size_choice_prefers_frame_rate_then_aspect_then_area() {
        let sizes = [
            (1920, 1080, Some(30.0)), // too large
            (1280, 720, Some(10.0)),  // too slow
            (960, 720, Some(30.0)),   // 4:3
            (640, 360, Some(30.0)),
            (800, 450, None), // unknown rate: assumed fast enough
        ];
        assert_eq!(pick_size(&sizes, 1280, 720, 30), Some((800, 450)));
        assert_eq!(pick_size(&sizes[..4], 1280, 720, 30), Some((640, 360)));
        assert_eq!(pick_size(&sizes[..4], 1280, 720, 10), Some((1280, 720)));
        assert_eq!(pick_size(&sizes, 320, 240, 30), None);
    }

    /// Frames go out at the output size, and one arriving while the consumer is busy is dropped
    /// (its buffer kept for the next one) rather than queued.
    #[test]
    fn delivery_scales_and_drops_when_busy() {
        let (frame_tx, frame_rx) = crossbeam_channel::bounded(1);
        let (_pool_tx, pool_rx) = crossbeam_channel::unbounded();
        let outlet = Outlet {
            frames: frame_tx,
            pool: pool_rx,
            width: 2,
            height: 2,
        };
        let mut d = outlet.delivery(4, 4, Encoding::Grey { stride: 4 });
        let grey = [200u8; 16];
        assert!(d.deliver(&grey));
        assert!(d.deliver(&grey)); // consumer busy: dropped
        assert!(d.spare.is_some());
        let f = frame_rx.try_recv().unwrap();
        assert_eq!((f.width, f.height, f.rgb.len()), (2, 2, 12));
        assert!(close(&f.rgb, &[200; 12]));
        assert!(frame_rx.try_recv().is_err());
        assert!(d.deliver(&[1, 2, 3])); // too short: dropped, not delivered
        assert!(frame_rx.try_recv().is_err());
        drop(frame_rx);
        assert!(!d.deliver(&grey)); // consumer gone
    }
}
