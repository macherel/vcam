// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The shared section on Windows: a named, pagefile-backed file mapping.

use std::ops::Deref;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::core::{HSTRING, Result};

use crate::{MAPPING_NAME, SIZE, Shared};

/// Who may use the section: the system, the Frame Server's service account (Local Service),
/// administrators, and users logged in at the computer (vcam).
const SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GA;;;IU)";

/// Milliseconds since boot: the clock for [`Shared::publish`]'s heartbeat, the same in every
/// process.
pub fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// The section, mapped into this process. Derefs to [`Shared`].
pub struct Mapping {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    shared: Shared,
}

// SAFETY: the handle and view are process-wide; Shared is Send + Sync.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    /// Creates the section, or opens it if it exists (the virtual camera DLL). Creating a
    /// `Global\` object needs the "create global objects" privilege, which services have.
    pub fn create() -> Result<Self> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(SDDL),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )?;
        }
        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&attrs),
                PAGE_READWRITE,
                (SIZE as u64 >> 32) as u32,
                SIZE as u32,
                &HSTRING::from(MAPPING_NAME),
            )
        };
        unsafe { LocalFree(Some(HLOCAL(sd.0))) };
        let mapping = Self::map(handle?)?;
        mapping.shared.init();
        Ok(mapping)
    }

    /// Opens the section, if the virtual camera DLL created it (vcam).
    pub fn open() -> Result<Self> {
        let handle = unsafe {
            OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &HSTRING::from(MAPPING_NAME))?
        };
        Self::map(handle)
    }

    fn map(handle: HANDLE) -> Result<Self> {
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, SIZE) };
        if view.Value.is_null() {
            let e = windows::core::Error::from_thread();
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(e);
        }
        // SAFETY: the view is SIZE bytes, page aligned, and lives as long as `self`.
        let shared = unsafe { Shared::new(view.Value.cast()) };
        Ok(Self {
            handle,
            view,
            shared,
        })
    }
}

impl Deref for Mapping {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        &self.shared
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}
