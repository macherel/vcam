// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The media source: one live video stream, described for the Frame Server.

use std::sync::Mutex;

use windows::Win32::Foundation::{E_FAIL, ERROR_SET_NOT_FOUND};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, IKsControl_Impl, KSIDENTIFIER, PINNAME_VIDEO_CAPTURE,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{ComObject, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

use crate::Mt;
use crate::convert::Format;
use crate::dll::Live;
use crate::feed::Feed;
use crate::stream::Stream;
use crate::trace::{check, trace};

/// Sizes offered besides vcam's current one, largest first.
const SIZES: [(u32, u32); 5] = [
    (1920, 1080),
    (1280, 720),
    (960, 540),
    (640, 480),
    (640, 360),
];

/// Media Foundation started for as long as the source lives.
struct MfStarted;

impl MfStarted {
    fn new() -> Result<Self> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE)? };
        Ok(Self)
    }
}

impl Drop for MfStarted {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

#[implement(IMFMediaSourceEx, IMFGetService, IKsControl)]
pub struct Source {
    queue: Mt<IMFMediaEventQueue>,
    attrs: Mt<IMFAttributes>,
    pd: Mt<IMFPresentationDescriptor>,
    sd: Mt<IMFStreamDescriptor>,
    /// Set right after creation; taken at shutdown (the stream also holds the source).
    stream: Mutex<Option<ComObject<Stream>>>,
    state: Mutex<State>,
    _live: Live,
    // Last: Media Foundation is shut down after everything else is released.
    _mf: MfStarted,
}

#[derive(Default)]
struct State {
    shutdown: bool,
    /// Whether MENewStream was sent (later starts send MEUpdatedStream).
    announced: bool,
}

impl Source {
    /// Creates the source, with `attrs` (from the activation object) as its attributes.
    pub fn create(attrs: &IMFAttributes) -> Result<IMFMediaSource> {
        check("creating the media source", Self::create_inner(attrs))
    }

    fn create_inner(attrs: &IMFAttributes) -> Result<IMFMediaSource> {
        let mf = check("MFStartup", MfStarted::new())?;
        let own_attrs = unsafe {
            let mut a = None;
            MFCreateAttributes(&mut a, 4)?;
            let a = a.ok_or(E_FAIL)?;
            attrs.CopyAllItems(&a)?;
            a
        };
        let mut feed = Feed::new();
        let vcam_size = feed.vcam_size();
        trace!("media source: vcam's frame size {vcam_size:?}");
        let sd = check(
            "creating the stream descriptor",
            stream_descriptor(vcam_size),
        )?;
        let pd = unsafe {
            let pd = MFCreatePresentationDescriptor(Some(&[Some(sd.clone())]))?;
            pd.SelectStream(0)?;
            pd
        };
        let source = ComObject::new(Source {
            queue: Mt(unsafe { MFCreateEventQueue()? }),
            attrs: Mt(own_attrs),
            pd: Mt(pd),
            sd: Mt(sd.clone()),
            stream: Mutex::new(None),
            state: Mutex::new(State::default()),
            _live: Live::new(),
            _mf: mf,
        });
        let iface: IMFMediaSource = source.to_interface::<IMFMediaSourceEx>().cast()?;
        let stream = ComObject::new(Stream::new(iface.clone(), sd, feed)?);
        *source.stream.lock().map_err(|_| E_FAIL)? = Some(stream);
        trace!("media source created");
        Ok(iface)
    }

    fn state(&self) -> Result<std::sync::MutexGuard<'_, State>> {
        let state = self.state.lock().map_err(|_| E_FAIL)?;
        if state.shutdown {
            return Err(MF_E_SHUTDOWN.into());
        }
        Ok(state)
    }

    /// Fails once the source is shut down.
    fn alive(&self) -> Result<()> {
        self.state().map(drop)
    }

    fn stream(&self) -> Result<ComObject<Stream>> {
        self.stream
            .lock()
            .map_err(|_| E_FAIL)?
            .clone()
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }
}

/// Our one stream: what it offers and how the Frame Server should treat it.
fn stream_descriptor(vcam_size: Option<(u32, u32)>) -> Result<IMFStreamDescriptor> {
    let mut sizes: Vec<(u32, u32)> = Vec::new();
    if let Some((w, h)) = vcam_size.filter(|&(w, h)| w >= 2 && h >= 2 && w % 2 == 0 && h % 2 == 0) {
        sizes.push((w, h));
    }
    for s in SIZES {
        if !sizes.contains(&s) {
            sizes.push(s);
        }
    }
    let mut types = Vec::new();
    for &(w, h) in &sizes {
        for format in [Format::Nv12, Format::Yuy2] {
            types.push(Some(media_type(format, w, h)?));
        }
    }
    unsafe {
        let sd = MFCreateStreamDescriptor(0, &types)?;
        let handler = sd.GetMediaTypeHandler()?;
        if let Some(Some(first)) = types.first() {
            handler.SetCurrentMediaType(first)?;
        }
        sd.SetGUID(&MF_DEVICESTREAM_STREAM_CATEGORY, &PINNAME_VIDEO_CAPTURE)?;
        sd.SetUINT32(&MF_DEVICESTREAM_STREAM_ID, 0)?;
        sd.SetUINT32(&MF_DEVICESTREAM_FRAMESERVER_SHARED, 1)?;
        sd.SetUINT32(
            &MF_DEVICESTREAM_ATTRIBUTE_FRAMESOURCE_TYPES,
            MFFrameSourceTypes_Color.0 as u32,
        )?;
        Ok(sd)
    }
}

fn media_type(format: Format, width: u32, height: u32) -> Result<IMFMediaType> {
    let subtype = match format {
        Format::Nv12 => MFVideoFormat_NV12,
        Format::Yuy2 => MFVideoFormat_YUY2,
    };
    let pack = |hi: u32, lo: u32| ((hi as u64) << 32) | lo as u64;
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(30, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        t.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1)?;
        t.SetUINT32(&MF_MT_SAMPLE_SIZE, format.frame_len(width, height) as u32)?;
        t.SetUINT32(&MF_MT_DEFAULT_STRIDE, format.stride(width))?;
        Ok(t)
    }
}

/// The format and size a media type describes, if it is one we offer.
pub fn parse_media_type(t: &IMFMediaType) -> Result<(Format, u32, u32)> {
    unsafe {
        let subtype = t.GetGUID(&MF_MT_SUBTYPE)?;
        let format = if subtype == MFVideoFormat_NV12 {
            Format::Nv12
        } else if subtype == MFVideoFormat_YUY2 {
            Format::Yuy2
        } else {
            return Err(MF_E_INVALIDMEDIATYPE.into());
        };
        let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((size >> 32) as u32, size as u32);
        if w < 2 || h < 2 || w % 2 != 0 || h % 2 != 0 || w > 8192 || h > 8192 {
            return Err(MF_E_INVALIDMEDIATYPE.into());
        }
        Ok((format, w, h))
    }
}

impl IMFMediaEventGenerator_Impl for Source_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        // Not under any lock: this may block until an event comes.
        unsafe { self.queue.GetEvent(flags.0) }
    }
    fn BeginGetEvent(&self, cb: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        unsafe { self.queue.BeginGetEvent(cb.as_ref(), state.as_ref()) }
    }
    fn EndGetEvent(&self, result: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        unsafe { self.queue.EndGetEvent(result.as_ref()) }
    }
    fn QueueEvent(
        &self,
        met: u32,
        ext: *const GUID,
        status: HRESULT,
        value: *const PROPVARIANT,
    ) -> Result<()> {
        unsafe { self.queue.QueueEventParamVar(met, ext, status, value) }
    }
}

impl IMFMediaSource_Impl for Source_Impl {
    fn GetCharacteristics(&self) -> Result<u32> {
        trace!("source: GetCharacteristics");
        self.alive()?;
        Ok(MFMEDIASOURCE_IS_LIVE.0 as u32)
    }

    fn CreatePresentationDescriptor(&self) -> Result<IMFPresentationDescriptor> {
        trace!("source: CreatePresentationDescriptor");
        self.alive()?;
        check("cloning the presentation descriptor", unsafe {
            self.pd.Clone()
        })
    }

    fn Start(
        &self,
        pd: Ref<IMFPresentationDescriptor>,
        time_format: *const GUID,
        start: *const PROPVARIANT,
    ) -> Result<()> {
        trace!("source: Start");
        check("source: Start", self.start(pd, time_format, start))
    }

    fn Stop(&self) -> Result<()> {
        trace!("source: Stop");
        check("source: Stop", self.stop())
    }

    fn Pause(&self) -> Result<()> {
        trace!("source: Pause (refused: a live camera can't pause)");
        self.alive()?;
        Err(MF_E_INVALID_STATE_TRANSITION.into())
    }

    fn Shutdown(&self) -> Result<()> {
        trace!("source: Shutdown");
        let mut state = self.state.lock().map_err(|_| E_FAIL)?;
        if std::mem::replace(&mut state.shutdown, true) {
            return Ok(());
        }
        if let Some(stream) = self.stream.lock().map_err(|_| E_FAIL)?.take() {
            stream.shutdown();
        }
        unsafe { self.queue.Shutdown() }
    }
}

impl Source {
    fn start(
        &self,
        pd: Ref<IMFPresentationDescriptor>,
        time_format: *const GUID,
        start: *const PROPVARIANT,
    ) -> Result<()> {
        let mut state = self.state()?;
        if !time_format.is_null() && unsafe { *time_format } != GUID::zeroed() {
            return Err(MF_E_UNSUPPORTED_TIME_FORMAT.into());
        }
        // The format the app chose, on the descriptor it passes (or on ours).
        let sd = match pd.as_ref() {
            Some(pd) => unsafe {
                let mut selected = false.into();
                let mut sd = None;
                pd.GetStreamDescriptorByIndex(0, &mut selected, &mut sd)?;
                sd.ok_or(E_FAIL)?
            },
            None => self.sd.0.clone(),
        };
        let media_type = unsafe { sd.GetMediaTypeHandler()?.GetCurrentMediaType()? };
        let stream = self.stream()?;
        let iface: IMFMediaStream = stream.to_interface::<IMFMediaStream2>().cast()?;
        let met = if std::mem::replace(&mut state.announced, true) {
            MEUpdatedStream
        } else {
            MENewStream
        };
        unsafe {
            self.queue
                .QueueEventParamUnk(met.0 as u32, &GUID::zeroed(), HRESULT(0), &iface)?;
        }
        stream.start(&media_type, start)?;
        unsafe {
            self.queue.QueueEventParamVar(
                MESourceStarted.0 as u32,
                &GUID::zeroed(),
                HRESULT(0),
                start,
            )
        }
    }

    fn stop(&self) -> Result<()> {
        let _state = self.state()?;
        self.stream()?.stop()?;
        unsafe {
            self.queue.QueueEventParamVar(
                MESourceStopped.0 as u32,
                &GUID::zeroed(),
                HRESULT(0),
                std::ptr::null(),
            )
        }
    }
}

impl IMFMediaSourceEx_Impl for Source_Impl {
    fn GetSourceAttributes(&self) -> Result<IMFAttributes> {
        trace!("source: GetSourceAttributes");
        self.alive()?;
        Ok(self.attrs.0.clone())
    }

    fn GetStreamAttributes(&self, id: u32) -> Result<IMFAttributes> {
        trace!("source: GetStreamAttributes({id})");
        self.alive()?;
        if id != 0 {
            return Err(MF_E_INVALIDSTREAMNUMBER.into());
        }
        self.sd.cast()
    }

    fn SetD3DManager(&self, _manager: Ref<IUnknown>) -> Result<()> {
        trace!("source: SetD3DManager (ignored)");
        Ok(()) // frames are in system memory
    }
}

impl IMFGetService_Impl for Source_Impl {
    fn GetService(
        &self,
        service: *const GUID,
        iid: *const GUID,
        _out: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        trace!(
            "source: GetService({:?}, {:?}): unsupported",
            guid(service),
            guid(iid)
        );
        Err(MF_E_UNSUPPORTED_SERVICE.into())
    }
}

/// No camera controls (exposure, zoom...): every property set is unknown.
impl IKsControl_Impl for Source_Impl {
    fn KsProperty(
        &self,
        p: *const KSIDENTIFIER,
        _pl: u32,
        _d: *mut core::ffi::c_void,
        _dl: u32,
        _r: *mut u32,
    ) -> Result<()> {
        trace!("source: KsProperty({}): not supported", ks(p));
        Err(ERROR_SET_NOT_FOUND.to_hresult().into())
    }
    fn KsMethod(
        &self,
        m: *const KSIDENTIFIER,
        _ml: u32,
        _d: *mut core::ffi::c_void,
        _dl: u32,
        _r: *mut u32,
    ) -> Result<()> {
        trace!("source: KsMethod({}): not supported", ks(m));
        Err(ERROR_SET_NOT_FOUND.to_hresult().into())
    }
    fn KsEvent(
        &self,
        e: *const KSIDENTIFIER,
        _el: u32,
        _d: *mut core::ffi::c_void,
        _dl: u32,
        _r: *mut u32,
    ) -> Result<()> {
        trace!("source: KsEvent({}): not supported", ks(e));
        Err(ERROR_SET_NOT_FOUND.to_hresult().into())
    }
}

/// A GUID passed by pointer, for the log.
pub fn guid(p: *const GUID) -> Option<GUID> {
    (!p.is_null()).then(|| unsafe { *p })
}

/// A kernel-streaming property, method or event, for the log: set, id and flags.
fn ks(p: *const KSIDENTIFIER) -> String {
    if p.is_null() {
        return "null".into();
    }
    let k = unsafe { (*p).Anonymous.Anonymous };
    format!("{:?} #{} flags {:#x}", k.Set, k.Id, k.Flags)
}
