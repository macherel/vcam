//! Real webcam input over V4L2 mmap streaming, converted to packed RGB24.
//!
//! Supported camera formats, in order of preference:
//! - **MJPEG** (`MJPG`/`JPEG`): what most USB webcams use for 720p/1080p at 30 fps.
//! - **YUYV** (YUV 4:2:2): the uncompressed format nearly every webcam also offers. Often limited
//!   to lower frame rates at high resolutions by USB bandwidth.
//! - **NV12** (YUV 4:2:0): typical of relay devices for MIPI laptop cameras (e.g. Intel IPU6
//!   with `v4l2-relayd`/libcamera).
//! - **GREY** (8-bit greyscale): infrared face-login cameras, monochrome industrial/microscope
//!   cameras. Shown as black and white.
//!
//! For each format, the frame size is the largest one within the requested size that still
//! reaches the requested frame rate (keeping the requested aspect ratio when possible), so an
//! uncompressed fallback prefers 640x360 @ 30 fps over 1280x720 @ 10 fps.

use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use linuxvideo::controls::Cid;
use linuxvideo::format::{FrameIntervals, FrameSizes, PixFormat, PixelFormat};
use linuxvideo::{BufType, CapabilityFlags, Device, Fract};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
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

const NV12: PixelFormat = PixelFormat::from_fourcc(*b"NV12");
const GREY: PixelFormat = PixelFormat::from_fourcc(*b"GREY");

impl InputFormat {
    /// The value to request a given camera format, if vcam can read it.
    fn of(pf: PixelFormat) -> Option<Self> {
        if pf == PixelFormat::MJPG || pf == PixelFormat::JPEG {
            Some(Self::Mjpeg)
        } else if pf == PixelFormat::YUYV {
            Some(Self::Yuyv)
        } else if pf == NV12 {
            Some(Self::Nv12)
        } else if pf == GREY {
            Some(Self::Grey)
        } else {
            None
        }
    }

    fn pixel_formats(self) -> &'static [PixelFormat] {
        match self {
            InputFormat::Auto => &[
                PixelFormat::MJPG,
                PixelFormat::JPEG,
                PixelFormat::YUYV,
                NV12,
                GREY,
            ],
            InputFormat::Mjpeg => &[PixelFormat::MJPG, PixelFormat::JPEG],
            InputFormat::Yuyv => &[PixelFormat::YUYV],
            InputFormat::Nv12 => &[NV12],
            InputFormat::Grey => &[GREY],
        }
    }
}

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
    /// Keep the camera from lowering its frame rate in low light (see [`FramerateControl`]).
    pub steady_framerate: bool,
}

/// A running camera. Dropping it stops the capture thread and releases the device.
pub struct Capture {
    /// Frames at the output size. Disconnects if the camera fails (e.g. unplugged).
    pub frames: Receiver<Frame>,
    /// Returns frame buffers to the capture thread.
    pub pool: FramePool,
    pub info: CameraInfo,
    stop: Arc<AtomicBool>,
    /// Disconnects when the capture thread has exited.
    done: Receiver<()>,
    framerate: Option<FramerateControl>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if self.done.recv_timeout(Duration::from_secs(2)) == Err(RecvTimeoutError::Timeout) {
            log::warn!("camera thread did not stop in time; the device may stay busy briefly");
        }
        // `framerate` restores the camera's original setting when dropped.
    }
}

impl Capture {
    /// Keeps (or stops keeping) the camera from lowering its frame rate in low light, live.
    pub fn set_steady_framerate(&mut self, steady: bool) -> Result<()> {
        match &mut self.framerate {
            Some(fr) => fr.set(steady),
            None => Ok(()), // the camera has no such control
        }
    }
}

/// The UVC "exposure, auto priority" control (`exposure_dynamic_framerate` in v4l2-ctl): when
/// on, the camera may lower its frame rate in low light to expose longer. vcam turns it off by
/// default for a steady frame rate. The camera keeps this setting until it is unplugged, so the
/// original value is restored when the camera is closed.
struct FramerateControl {
    /// A second handle on the device, just for controls.
    dev: Device,
    /// The value before vcam changed it, if it did.
    original: Option<i32>,
}

impl FramerateControl {
    fn open(path: &Path, steady: bool) -> Option<Self> {
        let dev = Device::open(path).ok()?;
        dev.read_control_raw(Cid::EXPOSURE_AUTO_PRIORITY).ok()?; // not supported: None
        let mut fr = Self {
            dev,
            original: None,
        };
        if let Err(e) = fr.set(steady) {
            log::warn!("camera: could not set the low-light frame rate control: {e}");
        }
        Some(fr)
    }

    fn set(&mut self, steady: bool) -> Result<()> {
        let want = if steady { 0 } else { 1 };
        let current = self.dev.read_control_raw(Cid::EXPOSURE_AUTO_PRIORITY)?;
        if current != want {
            self.dev
                .write_control_raw(Cid::EXPOSURE_AUTO_PRIORITY, want)?;
            self.original.get_or_insert(current);
            log::info!(
                "camera: {} its frame rate in low light",
                if steady {
                    "keeping"
                } else {
                    "allowing it to lower"
                }
            );
        }
        Ok(())
    }
}

impl Drop for FramerateControl {
    fn drop(&mut self) {
        if let Some(v) = self.original
            && let Err(e) = self.dev.write_control_raw(Cid::EXPOSURE_AUTO_PRIORITY, v)
        {
            log::warn!("camera: could not restore the low-light frame rate control: {e}");
        }
    }
}

/// Opens the camera and spawns the capture/decode thread.
///
/// Frames are delivered through a channel holding at most one frame: if the consumer falls behind,
/// new frames are dropped instead of queued, so latency never builds up.
pub fn spawn(cfg: CaptureConfig<'_>) -> Result<Capture> {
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
            InputFormat::Auto => "any supported format (MJPEG, YUYV, NV12, GREY)",
            InputFormat::Mjpeg => "MJPEG",
            InputFormat::Yuyv => "YUYV",
            InputFormat::Nv12 => "NV12",
            InputFormat::Grey => "GREY",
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
    let (out_w, out_h) = (cfg.out_width, cfg.out_height);
    if (width, height) != (cfg.width, cfg.height) {
        log::info!(
            "camera: using {width}x{height} instead of {}x{} ({pixfmt} can't do that size at {}              fps)",
            cfg.width,
            cfg.height,
            cfg.fps
        );
    }
    if (width, height) != (out_w, out_h) {
        log::info!("camera: scaling {width}x{height} to the {out_w}x{out_h} output");
    }

    let mut decoder = if pixfmt == PixelFormat::YUYV {
        Decoder::Yuyv {
            stride: stride.max(width as usize * 2),
        }
    } else if pixfmt == NV12 {
        Decoder::Nv12 {
            stride: stride.max(width as usize),
        }
    } else if pixfmt == GREY {
        Decoder::Grey {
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
    let stream = capture.into_stream()?;

    let (frame_tx, frame_rx) = crossbeam_channel::bounded::<Frame>(1);
    let (pool_tx, pool_rx) = crossbeam_channel::unbounded::<Vec<u8>>();
    let (done_tx, done_rx) = crossbeam_channel::bounded::<()>(0);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let frame_len = out_w as usize * out_h as usize * 3;
    // Scaling: decode into a camera-size buffer, then resize into the output-size frame.
    let mut scaler = ((width, height) != (out_w, out_h)).then(|| {
        (
            vec![0u8; width as usize * height as usize * 3],
            Resizer::new(),
            ResizeOptions::new()
                .resize_alg(ResizeAlg::Convolution(FilterType::Bilinear))
                .fit_into_destination(None),
        )
    });

    thread::Builder::new()
        .name("capture".into())
        .spawn(move || {
            // Locals drop in reverse order: the stream (and with it the device file) is closed
            // *before* `done` disconnects, so whoever waits on `done` can reopen the device.
            let _done = done_tx;
            let mut stream = stream;
            let mut spare: Option<Vec<u8>> = None;
            while !stop_thread.load(Ordering::Acquire) {
                // Wait for a frame with a timeout, so a stop request is noticed even if the
                // camera stalls.
                let mut pfd = libc::pollfd {
                    fd: stream.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                match unsafe { libc::poll(&mut pfd, 1, 200) } {
                    0 => continue,
                    r if r < 0 => {
                        let e = std::io::Error::last_os_error();
                        if e.kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        log::error!("camera poll error: {e}");
                        return;
                    }
                    _ => {}
                }
                let mut rgb = spare
                    .take()
                    .or_else(|| pool_rx.try_recv().ok())
                    .filter(|b| b.len() == frame_len)
                    .unwrap_or_else(|| vec![0; frame_len]);
                let res = stream.dequeue(|buf| {
                    if buf.is_error() {
                        return Ok(false);
                    }
                    Ok(match &mut scaler {
                        None => decoder.decode(&buf, width, height, &mut rgb),
                        Some((cam, resizer, opts)) => {
                            decoder.decode(&buf, width, height, cam)
                                && scale(
                                    resizer,
                                    opts,
                                    cam,
                                    (width, height),
                                    &mut rgb,
                                    (out_w, out_h),
                                )
                        }
                    })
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
                let frame = Frame {
                    width: out_w,
                    height: out_h,
                    rgb,
                };
                match frame_tx.try_send(frame) {
                    Ok(()) => {}
                    // Consumer is busy: drop this frame and reuse its buffer.
                    Err(TrySendError::Full(f)) => spare = Some(f.rgb),
                    Err(TrySendError::Disconnected(_)) => return,
                }
            }
        })?;

    let framerate = FramerateControl::open(cfg.device, cfg.steady_framerate);
    let info = CameraInfo {
        name: caps.card().to_string(),
        format: pixfmt.to_string(),
        width,
        height,
        framerate_control: framerate.is_some(),
    };
    Ok(Capture {
        frames: frame_rx,
        pool: pool_tx,
        info,
        stop,
        done: done_rx,
        framerate,
    })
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
    /// v4l2loopback devices vcam can write to.
    pub outputs: Vec<OutputDevice>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CameraDevice {
    /// Device path, e.g. `/dev/video0`.
    pub path: String,
    pub name: String,
    /// A v4l2loopback (virtual) device rather than a real camera.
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

/// Lists V4L2 capture devices (with formats, sizes and frame rates) and v4l2loopback outputs.
/// Only queries the devices; opening a device that is in use for this is fine.
pub fn list_devices() -> DeviceList {
    let mut list = DeviceList::default();
    let Ok(devices) = linuxvideo::list() else {
        return list;
    };
    let mut devices: Vec<Device> = devices.filter_map(|d| d.ok()).collect();
    devices.sort_by_key(|d| {
        d.path().ok().map(|p| {
            // /dev/video2 before /dev/video10
            let s = p.display().to_string();
            let n: u32 = s
                .trim_start_matches(|c: char| !c.is_ascii_digit())
                .parse()
                .unwrap_or(0);
            (n, s)
        })
    });
    for dev in devices {
        let (Ok(path), Ok(caps)) = (dev.path(), dev.capabilities()) else {
            continue;
        };
        let path = path.display().to_string();
        let loopback = caps.driver().contains("loopback");
        let name = caps.card().to_string();
        if loopback {
            list.outputs.push(OutputDevice {
                path: path.clone(),
                name: name.clone(),
            });
        }
        if !caps
            .device_capabilities()
            .contains(CapabilityFlags::VIDEO_CAPTURE)
        {
            continue;
        }
        let formats: Vec<CameraFormat> = dev
            .formats(BufType::VIDEO_CAPTURE)
            .filter_map(|f| f.ok())
            .map(|f| {
                let pf = f.pixel_format();
                CameraFormat {
                    fourcc: pf.to_string(),
                    input_format: InputFormat::of(pf),
                    sizes: match dev.frame_sizes(pf) {
                        Ok(FrameSizes::Discrete(sizes)) => sizes
                            .iter()
                            .map(|s| {
                                let ivals = dev.frame_intervals(pf, s.width(), s.height()).ok();
                                CameraSize {
                                    width: s.width(),
                                    height: s.height(),
                                    max_fps: ivals.as_ref().map(|i| 1.0 / interval_secs(i)),
                                    fps: ivals.as_ref().map(frame_rates).unwrap_or_default(),
                                }
                            })
                            .collect(),
                        _ => Vec::new(),
                    },
                }
            })
            .collect();
        // Metadata nodes of UVC cameras advertise capture but no video formats.
        if formats.is_empty() {
            continue;
        }
        list.cameras.push(CameraDevice {
            path,
            name,
            loopback,
            formats,
        });
    }
    list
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

/// The frame rates a camera offers for one size, highest first, as whole fps. For a range
/// (stepwise/continuous intervals), the usual rates that fall inside it.
fn frame_rates(ivals: &FrameIntervals) -> Vec<u32> {
    let fps = |f: &Fract| f.denominator() as f32 / f.numerator().max(1) as f32;
    let mut rates: Vec<u32> = match ivals {
        FrameIntervals::Discrete(list) => {
            list.iter().map(|i| fps(i.fract()).round() as u32).collect()
        }
        FrameIntervals::Stepwise(range) | FrameIntervals::Continuous(range) => {
            // min interval = max fps, and vice versa.
            let (hi, lo) = (fps(range.min()), fps(range.max()));
            [60, 50, 30, 25, 24, 20, 15, 10, 5]
                .into_iter()
                .filter(|&r| (lo - 0.5..=hi + 0.5).contains(&(r as f32)))
                .collect()
        }
    };
    rates.retain(|&r| r > 0);
    rates.sort_unstable_by(|a, b| b.cmp(a));
    rates.dedup();
    rates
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
        assert_eq!(InputFormat::of(GREY), Some(InputFormat::Grey));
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
}
