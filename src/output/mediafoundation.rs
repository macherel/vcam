// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Windows virtual camera backend: a Windows 11 virtual camera, fed through shared memory.
//!
//! vcam registers the "VCam" camera with `MFCreateVirtualCamera`, for as long as it runs. The
//! camera's media source is vcam's DLL (`vcam-camera-windows`), which the Camera Frame Server
//! service loads when an app opens the camera. The DLL creates the shared memory
//! ([`vcam_shm`]); vcam opens it once it exists, copies each frame into it, and reads how many
//! apps are watching from it.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use vcam_shm::Mapping;
use windows::Win32::Media::MediaFoundation::{
    IMFVirtualCamera, MFVirtualCameraAccess, MFVirtualCameraAccess_CurrentUser,
    MFVirtualCameraLifetime, MFVirtualCameraLifetime_Session, MFVirtualCameraType,
    MFVirtualCameraType_SoftwareCameraSource,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{GUID, HRESULT, HSTRING, Interface, PCWSTR, s, w};

use super::VirtualCamera;

/// How often to look for the shared memory while it doesn't exist (no app opened the camera).
const RETRY: Duration = Duration::from_millis(500);

/// `MFCreateVirtualCamera`, which only Windows 11 has: looked up at run time, so that vcam still
/// starts on older Windows (and can render with `--dump`).
type CreateVirtualCamera = unsafe extern "system" fn(
    MFVirtualCameraType,
    MFVirtualCameraLifetime,
    MFVirtualCameraAccess,
    PCWSTR,
    PCWSTR,
    *const GUID,
    u32,
    *mut *mut c_void,
) -> HRESULT;

fn create_virtual_camera() -> Result<IMFVirtualCamera> {
    let create: CreateVirtualCamera = unsafe {
        let lib = LoadLibraryW(w!("mfsensorgroup.dll"))
            .context("virtual cameras need Windows 11 (mfsensorgroup.dll not found)")?;
        let Some(f) = GetProcAddress(lib, s!("MFCreateVirtualCamera")) else {
            bail!("virtual cameras need Windows 11 (MFCreateVirtualCamera not found)");
        };
        std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateVirtualCamera>(f)
    };
    let name = HSTRING::from(vcam_shm::CAMERA_NAME);
    let source = HSTRING::from(vcam_shm::CLSID_STR);
    let mut raw = std::ptr::null_mut();
    unsafe {
        create(
            MFVirtualCameraType_SoftwareCameraSource,
            // Gone when vcam exits; only visible to this user.
            MFVirtualCameraLifetime_Session,
            MFVirtualCameraAccess_CurrentUser,
            PCWSTR(name.as_ptr()),
            PCWSTR(source.as_ptr()),
            std::ptr::null(),
            0,
            &mut raw,
        )
        .ok()
        .context(
            "creating the virtual camera (is vcam_camera.dll registered? run install.ps1 as \
             administrator)",
        )?;
        Ok(IMFVirtualCamera::from_raw(raw))
    }
}

/// What may explain a failure to start the camera: the DLL registration, and administrator
/// rights.
fn diagnose() -> String {
    let mut notes = Vec::new();
    match crate::mf::camera_dll_path() {
        None => notes.push(
            "vcam_camera.dll is not registered: reinstall vcam, or run regsvr32 on it as \
             administrator"
                .to_string(),
        ),
        Some(path) if !std::path::Path::new(&path).exists() => notes.push(format!(
            "vcam_camera.dll is registered as {path}, which doesn't exist"
        )),
        Some(path) => notes.push(format!("camera DLL: {path}")),
    }
    if crate::mf::is_elevated() {
        notes.push(
            "vcam runs as administrator: try from a normal (not elevated) terminal".to_string(),
        );
    }
    let log = std::env::var_os("ProgramData").map(|d| {
        std::path::PathBuf::from(d)
            .join("vcam")
            .join("vcam_camera.log")
    });
    if let Some(log) = log {
        notes.push(format!("the camera DLL's log: {}", log.display()));
    }
    notes.join("; ")
}

struct WindowsCamera {
    camera: IMFVirtualCamera,
    width: u32,
    height: u32,
    frame: Vec<u8>,
    shm: RefCell<Option<Mapping>>,
    last_attempt: Cell<Option<Instant>>,
}

pub(super) fn open(
    _device: &str,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<Box<dyn VirtualCamera>> {
    if width > vcam_shm::MAX_WIDTH || height > vcam_shm::MAX_HEIGHT {
        bail!(
            "the virtual camera takes at most {}x{}",
            vcam_shm::MAX_WIDTH,
            vcam_shm::MAX_HEIGHT
        );
    }
    crate::mf::init()?;
    let camera = create_virtual_camera()?;
    if let Err(e) = unsafe { camera.Start(None) } {
        return Err(
            anyhow::Error::new(e).context(format!("starting the virtual camera ({})", diagnose()))
        );
    }
    log::info!(
        "virtual camera: \"{}\" {width}x{height} YUYV at {fps} fps",
        vcam_shm::CAMERA_NAME
    );
    let cam = WindowsCamera {
        camera,
        width,
        height,
        frame: vec![0; width as usize * height as usize * 2],
        shm: RefCell::new(None),
        last_attempt: Cell::new(None),
    };
    cam.connect();
    Ok(Box::new(cam))
}

impl WindowsCamera {
    /// Opens the shared memory if the DLL created it (and it wasn't tried just now).
    fn connect(&self) {
        if self.shm.borrow().is_some()
            || self.last_attempt.get().is_some_and(|t| t.elapsed() < RETRY)
        {
            return;
        }
        self.last_attempt.set(Some(Instant::now()));
        if let Ok(m) = Mapping::open() {
            if m.is_valid() {
                log::info!("virtual camera: connected to the camera service");
                *self.shm.borrow_mut() = Some(m);
            } else {
                log::warn!("virtual camera: the camera DLL is from another vcam version");
            }
        }
    }
}

impl VirtualCamera for WindowsCamera {
    fn next_frame(&mut self) -> Result<&mut [u8]> {
        Ok(&mut self.frame)
    }

    fn submit(&mut self) -> Result<()> {
        self.connect();
        if let Some(shm) = &*self.shm.borrow() {
            shm.publish(self.width, self.height, &self.frame, vcam_shm::now_ms());
        }
        Ok(())
    }

    fn watch_readers(&mut self) -> bool {
        true
    }

    fn poll_readers(&self) -> Option<u32> {
        self.connect();
        Some(self.shm.borrow().as_ref().map_or(0, |shm| shm.readers()))
    }
}

impl Drop for WindowsCamera {
    fn drop(&mut self) {
        unsafe {
            let _ = self.camera.Shutdown();
        }
    }
}
