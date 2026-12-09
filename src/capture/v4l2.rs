// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Linux camera backend: V4L2 mmap streaming.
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
use crossbeam_channel::{Receiver, RecvTimeoutError};
use linuxvideo::controls::Cid;
use linuxvideo::format::{FrameIntervals, FrameSizes, PixFormat, PixelFormat};
use linuxvideo::{BufType, CapabilityFlags, Device, Fract};

use super::{
    CameraDevice, CameraFormat, CameraInfo, CameraSize, CameraStream, CaptureConfig, DeviceList,
    Encoding, InputFormat, Outlet, OutputDevice,
};

const NV12: PixelFormat = PixelFormat::from_fourcc(*b"NV12");
const GREY: PixelFormat = PixelFormat::from_fourcc(*b"GREY");

/// The value to request a given camera format, if vcam can read it.
fn input_format_of(pf: PixelFormat) -> Option<InputFormat> {
    if pf == PixelFormat::MJPG || pf == PixelFormat::JPEG {
        Some(InputFormat::Mjpeg)
    } else if pf == PixelFormat::YUYV {
        Some(InputFormat::Yuyv)
    } else if pf == NV12 {
        Some(InputFormat::Nv12)
    } else if pf == GREY {
        Some(InputFormat::Grey)
    } else {
        None
    }
}

/// The V4L2 formats to try for a requested format, best first.
fn pixel_formats(format: InputFormat) -> &'static [PixelFormat] {
    match format {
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

/// A camera streaming on the capture thread.
struct Stream {
    stop: Arc<AtomicBool>,
    /// Disconnects when the capture thread has exited (and closed the device).
    done: Receiver<()>,
    /// Declared after `done`: restores the camera's setting once the stream is closed.
    framerate: Option<FramerateControl>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if self.done.recv_timeout(Duration::from_secs(2)) == Err(RecvTimeoutError::Timeout) {
            log::warn!("camera thread did not stop in time; the device may stay busy briefly");
        }
        // `framerate` restores the camera's original setting when dropped.
    }
}

impl CameraStream for Stream {
    fn set_steady_framerate(&mut self, steady: bool) -> Result<()> {
        match &mut self.framerate {
            Some(fr) => fr.set(steady),
            None => Ok(()),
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
pub(super) fn open(
    cfg: &CaptureConfig<'_>,
    outlet: Outlet,
) -> Result<(CameraInfo, Box<dyn CameraStream>)> {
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
    let Some(&pixfmt) = pixel_formats(cfg.format)
        .iter()
        .find(|f| offered.contains(f))
    else {
        bail!(
            "{} does not offer {}; it offers: {}",
            cfg.device.display(),
            cfg.format.describe(),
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
            "camera: using {width}x{height} instead of {}x{} ({pixfmt} can't do that size at {} \
             fps)",
            cfg.width,
            cfg.height,
            cfg.fps
        );
    }

    let encoding = match input_format_of(pixfmt) {
        Some(InputFormat::Yuyv) => Encoding::Yuyv { stride },
        Some(InputFormat::Nv12) => Encoding::Nv12 { stride },
        Some(InputFormat::Grey) => Encoding::Grey { stride },
        _ => Encoding::Mjpeg,
    };
    let mut delivery = outlet.delivery(width, height, encoding);
    let stream = capture.into_stream()?;

    let (done_tx, done_rx) = crossbeam_channel::bounded::<()>(0);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    thread::Builder::new()
        .name("capture".into())
        .spawn(move || {
            // Locals drop in reverse order: the stream (and with it the device file) is closed
            // *before* `done` disconnects, so whoever waits on `done` can reopen the device.
            let _done = done_tx;
            let mut stream = stream;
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
                let res = stream.dequeue(|buf| Ok(buf.is_error() || delivery.deliver(&buf)));
                match res {
                    Ok(true) => {}
                    Ok(false) => return, // nobody wants frames any more
                    Err(e) => {
                        log::error!("camera stream error: {e}");
                        return;
                    }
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
    let stream = Stream {
        stop,
        done: done_rx,
        framerate,
    };
    Ok((info, Box::new(stream)))
}

/// Lists V4L2 capture devices (with formats, sizes and frame rates) and v4l2loopback outputs.
pub(super) fn list_devices() -> DeviceList {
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
                    input_format: input_format_of(pf),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_formats() {
        assert_eq!(input_format_of(GREY), Some(InputFormat::Grey));
        assert_eq!(input_format_of(PixelFormat::JPEG), Some(InputFormat::Mjpeg));
        assert_eq!(input_format_of(PixelFormat::from_fourcc(*b"H264")), None);
        for f in [
            InputFormat::Mjpeg,
            InputFormat::Yuyv,
            InputFormat::Nv12,
            InputFormat::Grey,
        ] {
            assert!(
                pixel_formats(f)
                    .iter()
                    .all(|&pf| input_format_of(pf) == Some(f))
            );
        }
    }
}
