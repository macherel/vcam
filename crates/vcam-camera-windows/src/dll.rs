// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! What makes this a COM DLL: the exported functions, the class factory and the registration.

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, HMODULE, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_SZ, RegDeleteTreeW, RegSetKeyValueW,
};
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, Interface, Ref, Result, implement};

use crate::activate::Activate;
use crate::source::guid;
use crate::trace::{check, trace};

/// This DLL, for finding its own path when registering.
static MODULE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Objects alive, and `LockServer` locks: the DLL may only be unloaded when both are zero.
static LIVE: AtomicUsize = AtomicUsize::new(0);
static LOCKS: AtomicUsize = AtomicUsize::new(0);

/// Held by every COM object of the DLL, so it isn't unloaded under them.
pub struct Live;

impl Live {
    pub fn new() -> Self {
        LIVE.fetch_add(1, Ordering::AcqRel);
        Live
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

#[unsafe(no_mangle)]
extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        MODULE.store(module.0, Ordering::Release);
    }
    true.into()
}

/// # Safety
/// Called by COM with valid pointers.
#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || clsid.is_null() || iid.is_null() {
        return E_POINTER;
    }
    unsafe {
        *out = std::ptr::null_mut();
        trace!("DllGetClassObject({:?}, {:?})", *clsid, *iid);
        if *clsid != GUID::from_u128(vcam_shm::CLSID) {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = Factory { _live: Live::new() }.into();
        factory.query(iid, out)
    }
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if LIVE.load(Ordering::Acquire) == 0 && LOCKS.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

/// Registers the class for all users (`regsvr32`, as administrator).
#[unsafe(no_mangle)]
extern "system" fn DllRegisterServer() -> HRESULT {
    match register() {
        Ok(()) => S_OK,
        Err(e) => e.code(),
    }
}

/// Removes the registration (`regsvr32 /u`, as administrator).
#[unsafe(no_mangle)]
extern "system" fn DllUnregisterServer() -> HRESULT {
    let key = HSTRING::from(class_key());
    let err = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, &key) };
    if err.is_ok() || err.0 == 2 {
        S_OK // removed, or wasn't there (ERROR_FILE_NOT_FOUND)
    } else {
        err.to_hresult()
    }
}

fn class_key() -> String {
    format!("SOFTWARE\\Classes\\CLSID\\{}", vcam_shm::CLSID_STR)
}

fn register() -> Result<()> {
    let mut buf = vec![0u16; 32768];
    let module = HMODULE(MODULE.load(Ordering::Acquire));
    let len = unsafe { GetModuleFileNameW(Some(module), &mut buf) } as usize;
    if len == 0 || len >= buf.len() {
        return Err(windows::core::Error::from_thread());
    }
    let path = String::from_utf16_lossy(&buf[..len]);
    trace!("registering {path}");
    let key = class_key();
    let server = format!("{key}\\InprocServer32");
    set_string(&key, None, "VCam virtual camera")?;
    set_string(&server, None, &path)?;
    set_string(&server, Some("ThreadingModel"), "Both")
}

fn set_string(key: &str, name: Option<&str>, value: &str) -> Result<()> {
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let key = HSTRING::from(key);
    let name = name.map(HSTRING::from);
    let err = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            name.as_ref().map_or(windows::core::PCWSTR::null(), |n| {
                windows::core::PCWSTR(n.as_ptr())
            }),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            (data.len() * 2) as u32,
        )
    };
    err.ok()
}

#[implement(IClassFactory)]
struct Factory {
    _live: Live,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if out.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *out = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        trace!("factory: CreateInstance({:?})", guid(iid));
        let activate: IUnknown = check("creating the activation object", Activate::new())?.into();
        check("factory: CreateInstance", unsafe {
            activate.query(iid, out).ok()
        })
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            LOCKS.fetch_add(1, Ordering::AcqRel);
        } else {
            let _ = LOCKS.try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1));
        }
        Ok(())
    }
}
