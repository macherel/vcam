// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Media Foundation setup shared by the Windows camera and virtual camera backends.

use std::sync::OnceLock;

use anyhow::{Context, Result};
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFStartup};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

/// Gets the calling thread ready for Media Foundation: joins the multithreaded COM apartment
/// (once per thread; repeating it is harmless) and starts Media Foundation (once per process,
/// left running until exit).
pub fn init() -> Result<()> {
    // S_FALSE (already initialized) is fine, and so is RPC_E_CHANGED_MODE: the thread is in
    // another apartment, where Media Foundation's free-threaded objects work too.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    STARTED
        .get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|e| e.to_string()))
        .clone()
        .map_err(anyhow::Error::msg)
        .context("starting Media Foundation")
}

/// Reads a string attribute (device names, symbolic links...).
pub fn string_attr(
    attrs: &windows::Win32::Media::MediaFoundation::IMFAttributes,
    key: &windows::core::GUID,
) -> Option<String> {
    let mut ptr = windows::core::PWSTR::null();
    let mut len = 0u32;
    unsafe {
        attrs.GetAllocatedString(key, &mut ptr, &mut len).ok()?;
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr.0, len as usize));
        windows::Win32::System::Com::CoTaskMemFree(Some(ptr.0 as *const _));
        Some(s)
    }
}

/// Where vcam's virtual camera DLL is registered (machine-wide, by the installer), if it is.
pub fn camera_dll_path() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key = windows::core::HSTRING::from(format!(
        "SOFTWARE\\Classes\\CLSID\\{}\\InprocServer32",
        vcam_shm::CLSID_STR
    ));
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            windows::core::PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let len = (size as usize / 2).saturating_sub(1).min(buf.len()); // without the final NUL
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Whether vcam runs with administrator rights (elevated).
pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}
