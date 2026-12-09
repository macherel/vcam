// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Windows camera backend: Media Foundation, with a synchronous source reader.
//!
//! Cameras are named by their symbolic link (a long `\\?\usb#...` string, stable for a given
//! camera and port); `default` (or nothing) means the first camera that isn't VCam itself.
//! Each camera offers a list of media types (format, size, frame rate); vcam picks one the same
//! way as on Linux and reads frames on its own thread, where every COM object of the camera
//! lives.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use crossbeam_channel::{Receiver, RecvTimeoutError};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::GUID;

use super::{
    CameraDevice, CameraFormat, CameraInfo, CameraSize, CameraStream, CaptureConfig, DeviceList,
    Encoding, InputFormat, Outlet, OutputDevice,
};

/// The video stream of a source reader.
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// The camera formats vcam reads, and their names.
const FORMATS: [(GUID, InputFormat, &str); 4] = [
    (MFVideoFormat_MJPG, InputFormat::Mjpeg, "MJPG"),
    (MFVideoFormat_YUY2, InputFormat::Yuyv, "YUY2"),
    (MFVideoFormat_NV12, InputFormat::Nv12, "NV12"),
    (MFVideoFormat_L8, InputFormat::Grey, "L8"),
];

/// The formats to try for a requested format, best first.
fn wanted(format: InputFormat) -> Vec<InputFormat> {
    match format {
        InputFormat::Auto => FORMATS.iter().map(|f| f.1).collect(),
        f => vec![f],
    }
}

fn input_format_of(subtype: &GUID) -> Option<InputFormat> {
    FORMATS.iter().find(|f| &f.0 == subtype).map(|f| f.1)
}

fn fourcc(subtype: &GUID) -> String {
    match FORMATS.iter().find(|f| &f.0 == subtype) {
        Some(f) => f.2.to_string(),
        // Most video subtypes are a FourCC in the first field of a standard GUID.
        None => String::from_utf8_lossy(&subtype.data1.to_le_bytes())
            .trim_end_matches('\0')
            .to_string(),
    }
}

/// One of a camera's media types.
struct Mode {
    media_type: IMFMediaType,
    subtype: GUID,
    width: u32,
    height: u32,
    /// Frame rate (frames per second).
    fps: f32,
    /// Bytes per row (uncompressed formats), if the camera says.
    stride: Option<usize>,
}

fn modes(reader: &IMFSourceReader) -> Vec<Mode> {
    let mut modes = Vec::new();
    for i in 0.. {
        let Ok(t) = (unsafe { reader.GetNativeMediaType(VIDEO, i) }) else {
            break; // MF_E_NO_MORE_TYPES
        };
        let mode = unsafe {
            let (Ok(subtype), Ok(size)) =
                (t.GetGUID(&MF_MT_SUBTYPE), t.GetUINT64(&MF_MT_FRAME_SIZE))
            else {
                continue;
            };
            let fps = t
                .GetUINT64(&MF_MT_FRAME_RATE)
                .map(|r| (r >> 32) as f32 / (r as u32).max(1) as f32)
                .unwrap_or(0.0);
            let stride = t
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .ok()
                .map(|s| (s as i32).unsigned_abs() as usize);
            Mode {
                media_type: t,
                subtype,
                width: (size >> 32) as u32,
                height: size as u32,
                fps,
                stride,
            }
        };
        modes.push(mode);
    }
    modes
}

/// A camera found on the system.
struct Device {
    activate: IMFActivate,
    name: String,
    link: String,
}

fn devices() -> Result<Vec<Device>> {
    crate::mf::init()?;
    let mut list = Vec::new();
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(|| anyhow!("no attribute store"))?;
        attrs.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let mut array = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attrs, &mut array, &mut count)?;
        if array.is_null() {
            return Ok(list);
        }
        for i in 0..count as usize {
            // Take ownership of each element, so it is released.
            let Some(activate) = std::ptr::read(array.add(i)) else {
                continue;
            };
            let name = crate::mf::string_attr(&activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                .unwrap_or_default();
            let Some(link) = crate::mf::string_attr(
                &activate,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            ) else {
                continue;
            };
            list.push(Device {
                activate,
                name,
                link,
            });
        }
        windows::Win32::System::Com::CoTaskMemFree(Some(array as *const _));
    }
    Ok(list)
}

/// Whether this camera is vcam's own virtual camera.
fn is_vcam(device: &Device) -> bool {
    device.name == vcam_shm::CAMERA_NAME
}

/// Opens the camera's media source and a reader on it.
fn open_reader(device: &Device) -> Result<(IMFMediaSource, IMFSourceReader)> {
    unsafe {
        let source: IMFMediaSource = device
            .activate
            .ActivateObject()
            .with_context(|| format!("opening camera {}", device.name))?;
        match MFCreateSourceReaderFromMediaSource(&source, None) {
            Ok(reader) => Ok((source, reader)),
            Err(e) => {
                let _ = source.Shutdown();
                Err(e).context("creating a camera reader")
            }
        }
    }
}

/// A camera streaming on the capture thread.
struct Stream {
    stop: Arc<AtomicBool>,
    /// Disconnects when the capture thread has exited (and released the camera).
    done: Receiver<()>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if self.done.recv_timeout(Duration::from_secs(2)) == Err(RecvTimeoutError::Timeout) {
            log::warn!("camera thread did not stop in time; the camera may stay busy briefly");
        }
    }
}

impl CameraStream for Stream {
    fn set_steady_framerate(&mut self, _steady: bool) -> Result<()> {
        Ok(()) // not offered on Windows (yet): CameraInfo::framerate_control is false
    }
}

/// Opens the camera and spawns the capture thread, which does the opening and negotiation and
/// reports the outcome before reading frames.
pub(super) fn open(
    cfg: &CaptureConfig<'_>,
    outlet: Outlet,
) -> Result<(CameraInfo, Box<dyn CameraStream>)> {
    let device = cfg.device.to_string_lossy().into_owned();
    let (want_w, want_h, fps, format) = (cfg.width, cfg.height, cfg.fps, cfg.format);
    let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<CameraInfo>>(1);
    let (done_tx, done_rx) = crossbeam_channel::bounded::<()>(0);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    thread::Builder::new()
        .name("capture".into())
        .spawn(move || {
            let _done = done_tx;
            let (source, reader, info, encoding) =
                match negotiate(&device, want_w, want_h, fps, format) {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
            let mut delivery = outlet.delivery(info.width, info.height, encoding);
            let _ = ready_tx.send(Ok(info));
            while !stop_thread.load(Ordering::Acquire) {
                let mut flags = 0u32;
                let mut sample = None;
                let res = unsafe {
                    reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))
                };
                if let Err(e) = res {
                    log::error!("camera read error: {e}");
                    break;
                }
                if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0
                {
                    log::error!("camera stream ended (flags {flags:#x})");
                    break;
                }
                let Some(sample) = sample else { continue }; // a gap in the stream
                match deliver(&sample, &mut delivery) {
                    Ok(true) => {}
                    Ok(false) => break, // nobody wants frames any more
                    Err(e) => log::warn!("dropping frame: {e}"),
                }
            }
            // Release the camera before `done` disconnects, so it can be reopened right away.
            drop(reader);
            unsafe {
                let _ = source.Shutdown();
            }
        })?;
    let info = match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(res) => res?,
        Err(_) => bail!("the camera did not start in time"),
    };
    Ok((
        info,
        Box::new(Stream {
            stop,
            done: done_rx,
        }),
    ))
}

/// Passes one sample's frame to the delivery.
fn deliver(sample: &IMFSample, delivery: &mut super::Delivery) -> Result<bool> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        buffer.Lock(&mut ptr, None, Some(&mut len))?;
        // SAFETY: the buffer is locked and holds `len` bytes.
        let ok = delivery.deliver(std::slice::from_raw_parts(ptr, len as usize));
        buffer.Unlock()?;
        Ok(ok)
    }
}

/// Opens the camera and picks a media type: the first wanted format the camera offers, at the
/// size [`super::pick_size`] chooses, at the lowest frame rate that reaches `fps` (else the
/// highest one).
fn negotiate(
    device: &str,
    want_w: u32,
    want_h: u32,
    fps: u32,
    format: InputFormat,
) -> Result<(IMFMediaSource, IMFSourceReader, CameraInfo, Encoding)> {
    let devices = devices()?;
    let dev = if device.is_empty() || device == "default" {
        devices
            .iter()
            .find(|d| !is_vcam(d))
            .ok_or_else(|| anyhow!("no camera found"))?
    } else {
        devices
            .iter()
            .find(|d| d.link.eq_ignore_ascii_case(device))
            .ok_or_else(|| anyhow!("camera {device} not found"))?
    };
    log::info!("camera: {}", dev.name);
    let (source, reader) = open_reader(dev)?;
    let result = (|| {
        let modes = modes(&reader);
        let wanted = wanted(format);
        let Some(input) = wanted.iter().copied().find(|f| {
            modes
                .iter()
                .any(|m| input_format_of(&m.subtype) == Some(*f))
        }) else {
            let mut offered: Vec<String> = modes.iter().map(|m| fourcc(&m.subtype)).collect();
            offered.dedup();
            bail!(
                "{} does not offer {}; it offers: {}",
                dev.name,
                format.describe(),
                offered.join(", ")
            );
        };
        let of_format: Vec<&Mode> = modes
            .iter()
            .filter(|m| input_format_of(&m.subtype) == Some(input))
            .collect();
        let mut sizes: Vec<(u32, u32, Option<f32>)> = Vec::new();
        for m in &of_format {
            match sizes.iter_mut().find(|s| (s.0, s.1) == (m.width, m.height)) {
                Some(s) => s.2 = Some(s.2.unwrap_or(0.0).max(m.fps)),
                None => sizes.push((m.width, m.height, Some(m.fps))),
            }
        }
        // Nothing within the requested size: the smallest one.
        let (w, h) = super::pick_size(&sizes, want_w, want_h, fps)
            .or_else(|| sizes.iter().map(|s| (s.0, s.1)).min_by_key(|&(w, h)| w * h))
            .ok_or_else(|| anyhow!("{} offers no frame size", dev.name))?;
        let at_size = of_format.iter().filter(|m| (m.width, m.height) == (w, h));
        let mode = at_size
            .clone()
            .filter(|m| m.fps >= fps as f32 * 0.95)
            .min_by(|a, b| a.fps.total_cmp(&b.fps))
            .or_else(|| at_size.max_by(|a, b| a.fps.total_cmp(&b.fps)))
            .ok_or_else(|| anyhow!("no media type at {w}x{h}"))?;
        unsafe { reader.SetCurrentMediaType(VIDEO, None, &mode.media_type) }
            .context("setting the camera format")?;
        let name = fourcc(&mode.subtype);
        log::info!("camera: {w}x{h} {name} at {:.0} fps", mode.fps);
        if (w, h) != (want_w, want_h) {
            log::info!(
                "camera: using {w}x{h} instead of {want_w}x{want_h} ({name} can't do that size at \
                 {fps} fps)"
            );
        }
        let encoding = match input {
            InputFormat::Yuyv => Encoding::Yuyv {
                stride: mode.stride.unwrap_or(w as usize * 2),
            },
            InputFormat::Nv12 => Encoding::Nv12 {
                stride: mode.stride.unwrap_or(w as usize),
            },
            InputFormat::Grey => Encoding::Grey {
                stride: mode.stride.unwrap_or(w as usize),
            },
            _ => Encoding::Mjpeg,
        };
        let info = CameraInfo {
            name: dev.name.clone(),
            format: name,
            width: w,
            height: h,
            framerate_control: false,
        };
        Ok((info, encoding))
    })();
    match result {
        Ok((info, encoding)) => Ok((source, reader, info, encoding)),
        Err(e) => {
            unsafe {
                let _ = source.Shutdown();
            }
            Err(e)
        }
    }
}

/// Lists the cameras with their formats, and the VCam virtual camera if its DLL is registered.
pub(super) fn list_devices() -> DeviceList {
    let mut list = DeviceList::default();
    if crate::mf::camera_dll_path().is_some() {
        list.outputs.push(OutputDevice {
            path: vcam_shm::CAMERA_NAME.into(),
            name: format!("{} (virtual camera)", vcam_shm::CAMERA_NAME),
        });
    }
    let devices = match devices() {
        Ok(d) => d,
        Err(e) => {
            log::warn!("listing cameras: {e:#}");
            return list;
        }
    };
    for dev in devices {
        let loopback = is_vcam(&dev);
        // Reading VCam's formats would start it (and vcam's own camera): skip.
        let formats = if loopback {
            Vec::new()
        } else {
            match open_reader(&dev) {
                Ok((source, reader)) => {
                    let formats = describe(&modes(&reader));
                    unsafe {
                        let _ = source.Shutdown();
                    }
                    formats
                }
                Err(e) => {
                    log::debug!("{}: {e:#}", dev.name);
                    Vec::new()
                }
            }
        };
        list.cameras.push(CameraDevice {
            path: dev.link,
            name: dev.name,
            loopback,
            formats,
        });
    }
    list
}

/// Groups media types by format, then size, with each size's frame rates.
fn describe(modes: &[Mode]) -> Vec<CameraFormat> {
    let mut formats: Vec<CameraFormat> = Vec::new();
    for m in modes {
        let fourcc = fourcc(&m.subtype);
        let i = match formats.iter().position(|f| f.fourcc == fourcc) {
            Some(i) => i,
            None => {
                formats.push(CameraFormat {
                    fourcc,
                    input_format: input_format_of(&m.subtype),
                    sizes: Vec::new(),
                });
                formats.len() - 1
            }
        };
        let sizes = &mut formats[i].sizes;
        let j = match sizes
            .iter()
            .position(|s| (s.width, s.height) == (m.width, m.height))
        {
            Some(j) => j,
            None => {
                sizes.push(CameraSize {
                    width: m.width,
                    height: m.height,
                    max_fps: None,
                    fps: Vec::new(),
                });
                sizes.len() - 1
            }
        };
        let size = &mut sizes[j];
        size.max_fps = Some(size.max_fps.unwrap_or(0.0).max(m.fps));
        let rounded = m.fps.round() as u32;
        if rounded > 0 && !size.fps.contains(&rounded) {
            size.fps.push(rounded);
            size.fps.sort_unstable_by(|a, b| b.cmp(a));
        }
    }
    formats
}
