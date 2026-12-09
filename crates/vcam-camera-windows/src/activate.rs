// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The registered COM class: an activation object that creates the media source on demand.
//!
//! The Frame Server creates this object, may set attributes on it, then asks it for the media
//! source ([`IMFActivate_Impl::ActivateObject`]). Its attributes are a real attribute store
//! that every [`IMFAttributes`] call is forwarded to; the source gets a copy of them.

use std::ffi::c_void;
use std::sync::Mutex;

use windows::Win32::Foundation::{E_FAIL, E_POINTER};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFActivate_Impl, IMFAttributes, IMFAttributes_Impl, IMFMediaSource,
    MF_ATTRIBUTE_TYPE, MF_ATTRIBUTES_MATCH_TYPE, MFCreateAttributes,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{BOOL, GUID, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement};

use crate::Mt;
use crate::dll::Live;
use crate::source::{Source, guid};
use crate::trace::{check, trace};

#[implement(IMFActivate)]
pub struct Activate {
    attrs: Mt<IMFAttributes>,
    source: Mutex<Option<Mt<IMFMediaSource>>>,
    _live: Live,
}

impl Activate {
    pub fn new() -> Result<Self> {
        let mut attrs = None;
        unsafe { MFCreateAttributes(&mut attrs, 4)? };
        Ok(Self {
            attrs: Mt(attrs.ok_or(E_FAIL)?),
            source: Mutex::new(None),
            _live: Live::new(),
        })
    }

    fn take_source(&self) -> Option<IMFMediaSource> {
        self.source.lock().ok()?.take().map(|s| s.0)
    }
}

impl IMFActivate_Impl for Activate_Impl {
    fn ActivateObject(&self, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if out.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        trace!("activate: ActivateObject({:?})", guid(iid));
        let source = {
            let mut slot = self.source.lock().map_err(|_| E_FAIL)?;
            match &*slot {
                Some(s) => s.0.clone(),
                None => {
                    let s = Source::create(&self.attrs)?;
                    *slot = Some(Mt(s.clone()));
                    s
                }
            }
        };
        check("handing out the media source", unsafe {
            source.query(iid, out).ok()
        })
    }

    fn ShutdownObject(&self) -> Result<()> {
        trace!("activate: ShutdownObject");
        if let Some(s) = self.take_source() {
            unsafe { s.Shutdown()? };
        }
        Ok(())
    }

    fn DetachObject(&self) -> Result<()> {
        trace!("activate: DetachObject");
        self.take_source();
        Ok(())
    }
}

/// Every call goes to the attribute store.
impl IMFAttributes_Impl for Activate_Impl {
    fn GetItem(&self, key: *const GUID, value: *mut PROPVARIANT) -> Result<()> {
        unsafe { self.attrs.GetItem(key, (!value.is_null()).then_some(value)) }
    }
    fn GetItemType(&self, key: *const GUID) -> Result<MF_ATTRIBUTE_TYPE> {
        unsafe { self.attrs.GetItemType(key) }
    }
    fn CompareItem(&self, key: *const GUID, value: *const PROPVARIANT) -> Result<BOOL> {
        unsafe { self.attrs.CompareItem(key, value) }
    }
    fn Compare(&self, theirs: Ref<IMFAttributes>, how: MF_ATTRIBUTES_MATCH_TYPE) -> Result<BOOL> {
        unsafe { self.attrs.Compare(theirs.as_ref(), how) }
    }
    fn GetUINT32(&self, key: *const GUID) -> Result<u32> {
        unsafe { self.attrs.GetUINT32(key) }
    }
    fn GetUINT64(&self, key: *const GUID) -> Result<u64> {
        unsafe { self.attrs.GetUINT64(key) }
    }
    fn GetDouble(&self, key: *const GUID) -> Result<f64> {
        unsafe { self.attrs.GetDouble(key) }
    }
    fn GetGUID(&self, key: *const GUID) -> Result<GUID> {
        unsafe { self.attrs.GetGUID(key) }
    }
    fn GetStringLength(&self, key: *const GUID) -> Result<u32> {
        unsafe { self.attrs.GetStringLength(key) }
    }
    fn GetString(&self, key: *const GUID, buf: PWSTR, size: u32, len: *mut u32) -> Result<()> {
        if buf.is_null() {
            return Err(E_POINTER.into());
        }
        let buf = unsafe { std::slice::from_raw_parts_mut(buf.0, size as usize) };
        unsafe {
            self.attrs
                .GetString(key, buf, (!len.is_null()).then_some(len))
        }
    }
    fn GetAllocatedString(&self, key: *const GUID, value: *mut PWSTR, len: *mut u32) -> Result<()> {
        unsafe { self.attrs.GetAllocatedString(key, value, len) }
    }
    fn GetBlobSize(&self, key: *const GUID) -> Result<u32> {
        unsafe { self.attrs.GetBlobSize(key) }
    }
    fn GetBlob(&self, key: *const GUID, buf: *mut u8, size: u32, len: *mut u32) -> Result<()> {
        if buf.is_null() {
            return Err(E_POINTER.into());
        }
        let buf = unsafe { std::slice::from_raw_parts_mut(buf, size as usize) };
        unsafe {
            self.attrs
                .GetBlob(key, buf, (!len.is_null()).then_some(len))
        }
    }
    fn GetAllocatedBlob(&self, key: *const GUID, buf: *mut *mut u8, size: *mut u32) -> Result<()> {
        unsafe { self.attrs.GetAllocatedBlob(key, buf, size) }
    }
    fn GetUnknown(&self, key: *const GUID, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        // The method's generic wrapper can't take a runtime IID: call through the vtable.
        unsafe {
            (Interface::vtable(&*self.attrs).GetUnknown)(
                Interface::as_raw(&*self.attrs),
                key,
                iid,
                out,
            )
            .ok()
        }
    }
    fn SetItem(&self, key: *const GUID, value: *const PROPVARIANT) -> Result<()> {
        unsafe { self.attrs.SetItem(key, value) }
    }
    fn DeleteItem(&self, key: *const GUID) -> Result<()> {
        unsafe { self.attrs.DeleteItem(key) }
    }
    fn DeleteAllItems(&self) -> Result<()> {
        unsafe { self.attrs.DeleteAllItems() }
    }
    fn SetUINT32(&self, key: *const GUID, value: u32) -> Result<()> {
        unsafe { self.attrs.SetUINT32(key, value) }
    }
    fn SetUINT64(&self, key: *const GUID, value: u64) -> Result<()> {
        unsafe { self.attrs.SetUINT64(key, value) }
    }
    fn SetDouble(&self, key: *const GUID, value: f64) -> Result<()> {
        unsafe { self.attrs.SetDouble(key, value) }
    }
    fn SetGUID(&self, key: *const GUID, value: *const GUID) -> Result<()> {
        unsafe { self.attrs.SetGUID(key, value) }
    }
    fn SetString(&self, key: *const GUID, value: &PCWSTR) -> Result<()> {
        unsafe { self.attrs.SetString(key, *value) }
    }
    fn SetBlob(&self, key: *const GUID, buf: *const u8, size: u32) -> Result<()> {
        if buf.is_null() && size > 0 {
            return Err(E_POINTER.into());
        }
        let buf = if size == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(buf, size as usize) }
        };
        unsafe { self.attrs.SetBlob(key, buf) }
    }
    fn SetUnknown(&self, key: *const GUID, value: Ref<IUnknown>) -> Result<()> {
        unsafe { self.attrs.SetUnknown(key, value.as_ref()) }
    }
    fn LockStore(&self) -> Result<()> {
        unsafe { self.attrs.LockStore() }
    }
    fn UnlockStore(&self) -> Result<()> {
        unsafe { self.attrs.UnlockStore() }
    }
    fn GetCount(&self) -> Result<u32> {
        unsafe { self.attrs.GetCount() }
    }
    fn GetItemByIndex(&self, index: u32, key: *mut GUID, value: *mut PROPVARIANT) -> Result<()> {
        unsafe {
            self.attrs
                .GetItemByIndex(index, key, (!value.is_null()).then_some(value))
        }
    }
    fn CopyAllItems(&self, dest: Ref<IMFAttributes>) -> Result<()> {
        unsafe { self.attrs.CopyAllItems(dest.as_ref()) }
    }
}
