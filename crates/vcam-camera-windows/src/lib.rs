// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The VCam virtual camera on Windows: a Media Foundation media source, in a DLL.
//!
//! vcam asks Windows (11 and later) for a virtual camera with `MFCreateVirtualCamera`, naming
//! this DLL's COM class ([`vcam_shm::CLSID`]). When an app opens the camera, the Windows Camera
//! Frame Server service loads the DLL and creates the class, an [`IMFActivate`] that makes the
//! [`Source`](source::Source): one video stream offering NV12 and YUY2 in the usual sizes.
//! Each time the app wants a frame, the stream copies vcam's latest one out of the memory both
//! share ([`vcam_shm`]), converted to the format and size the app chose ([`convert`]), and tells
//! vcam how many apps are watching so that it only runs the real camera while someone is.
//!
//! The DLL has to be registered for all users (`regsvr32 vcam_camera.dll`, as administrator),
//! because the service only reads machine-wide registrations, and stored where the service can
//! read it (e.g. under Program Files).
//!
//! Everything but [`convert`] is Windows-only; [`convert`] is plain Rust, tested on any OS.
//!
//! [`IMFActivate`]: windows::Win32::Media::MediaFoundation::IMFActivate

#![cfg_attr(not(windows), allow(dead_code))]

mod convert;

#[cfg(windows)]
mod activate;
#[cfg(windows)]
mod dll;
#[cfg(windows)]
mod feed;
#[cfg(windows)]
mod source;
#[cfg(windows)]
mod stream;
#[cfg(windows)]
mod trace;

/// Makes a Media Foundation object storable in a COM object, which must be `Send + Sync`.
///
/// Media Foundation objects are free-threaded (MF only runs in the multithreaded apartment), but
/// the bindings don't mark their interfaces `Send`/`Sync`.
#[cfg(windows)]
#[derive(Clone)]
struct Mt<T>(T);

// SAFETY: see above.
#[cfg(windows)]
unsafe impl<T> Send for Mt<T> {}
#[cfg(windows)]
unsafe impl<T> Sync for Mt<T> {}

#[cfg(windows)]
impl<T> std::ops::Deref for Mt<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
