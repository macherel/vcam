//! Real webcam input: MJPEG capture over V4L2 mmap streaming, decoded to packed RGB24.

use std::path::Path;
use std::thread;

use anyhow::{Context, Result, bail};
use crossbeam_channel::{Receiver, Sender, TrySendError};
use linuxvideo::format::{PixFormat, PixelFormat};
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

pub struct CaptureConfig<'a> {
    pub device: &'a Path,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// Opens the camera and spawns the capture/decode thread.
///
/// Frames are delivered through a channel holding at most one frame: if the consumer falls behind,
/// new frames are dropped instead of queued, so latency never builds up.
pub fn spawn(cfg: CaptureConfig<'_>) -> Result<(Receiver<Frame>, FramePool, u32, u32)> {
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

    let has_mjpeg = device
        .formats(BufType::VIDEO_CAPTURE)
        .filter_map(|f| f.ok())
        .any(|f| f.pixel_format() == PixelFormat::MJPG);
    if !has_mjpeg {
        bail!("{} does not offer MJPEG output", cfg.device.display());
    }

    let capture = device.video_capture(PixFormat::new(cfg.width, cfg.height, PixelFormat::MJPG))?;
    let fmt = capture.format();
    if fmt.pixel_format() != PixelFormat::MJPG {
        bail!("camera refused MJPEG (got {:?})", fmt.pixel_format());
    }
    let (width, height) = (fmt.width(), fmt.height());
    match capture.set_frame_interval(Fract::new(1, cfg.fps)) {
        Ok(f) => log::info!("camera: {width}x{height} MJPEG, frame interval {f:?}"),
        Err(e) => log::warn!("camera: could not set frame rate: {e}"),
    }
    let mut stream = capture.into_stream()?;

    let (frame_tx, frame_rx) = crossbeam_channel::bounded::<Frame>(1);
    let (pool_tx, pool_rx) = crossbeam_channel::unbounded::<Vec<u8>>();
    let frame_len = width as usize * height as usize * 3;

    thread::Builder::new()
        .name("capture".into())
        .spawn(move || {
            let opts = DecoderOptions::default()
                .jpeg_set_out_colorspace(ColorSpace::RGB)
                .set_strict_mode(false);
            let mut decode_errors = 0u32;
            let mut spare: Option<Vec<u8>> = None;
            loop {
                let mut rgb = spare
                    .take()
                    .or_else(|| pool_rx.try_recv().ok())
                    .unwrap_or_else(|| vec![0; frame_len]);
                let res = stream.dequeue(|buf| {
                    if buf.is_error() {
                        return Ok(false);
                    }
                    let mut dec = JpegDecoder::new_with_options(&*buf, opts);
                    match dec.decode_into(&mut rgb) {
                        Ok(()) => Ok(true),
                        Err(e) => {
                            decode_errors += 1;
                            if decode_errors <= 5 {
                                log::warn!("dropping frame: JPEG decode error: {e:?}");
                            }
                            Ok(false)
                        }
                    }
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

    Ok((frame_rx, pool_tx, width, height))
}
