// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Virtual camera output: the camera that video apps pick, fed with vcam's rendered frames.
//!
//! How a virtual camera is made depends on the OS, so the code for it lives in a backend module:
//! - [`v4l2loopback`] (Linux): a v4l2loopback device.
//! - [`mediafoundation`] (Windows 11): a Media Foundation virtual camera, whose media source is
//!   vcam's DLL (`crates/vcam-camera-windows`), fed through shared memory.
//! - [`unsupported`] (everything else, for now): fails to open. macOS will need a CoreMediaIO
//!   Camera Extension.

use anyhow::Result;

#[cfg(windows)]
mod mediafoundation;
#[cfg(not(any(target_os = "linux", windows)))]
mod unsupported;
#[cfg(target_os = "linux")]
mod v4l2loopback;

#[cfg(windows)]
use mediafoundation as backend;
#[cfg(not(any(target_os = "linux", windows)))]
use unsupported as backend;
#[cfg(target_os = "linux")]
use v4l2loopback as backend;

/// An open virtual camera, streaming YUYV (YUV 4:2:2, `width * height * 2` bytes a frame).
pub trait VirtualCamera {
    /// The buffer to render the next frame into. Blocks only if the backend holds every buffer.
    /// Calling it again before [`submit`](Self::submit) returns the same buffer.
    fn next_frame(&mut self) -> Result<&mut [u8]>;

    /// Hands the frame rendered into [`next_frame`](Self::next_frame)'s buffer to the apps.
    fn submit(&mut self) -> Result<()>;

    /// Starts tracking how many apps are watching this camera, so that the real camera only
    /// runs while someone is. Returns `false` if the backend can't tell, in which case the real
    /// camera stays on all the time.
    fn watch_readers(&mut self) -> bool;

    /// The latest number of watching apps reported since the last call, if it changed (never
    /// blocks). Only meaningful after [`watch_readers`](Self::watch_readers) returned `true`.
    fn poll_readers(&self) -> Option<u32>;
}

/// Opens the virtual camera `device` (a v4l2loopback device path on Linux; ignored on Windows,
/// where there is only VCam) for frames of
/// `width` x `height`, announcing `fps` frames per second to the apps.
pub fn open(device: &str, width: u32, height: u32, fps: u32) -> Result<Box<dyn VirtualCamera>> {
    backend::open(device, width, height, fps)
}
