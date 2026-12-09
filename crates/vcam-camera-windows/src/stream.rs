// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The video stream: hands out a sample each time the Frame Server asks for one.

use std::sync::Mutex;

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HRESULT, IUnknown, Ref, Result, implement};

use crate::Mt;
use crate::convert::Format;
use crate::dll::Live;
use crate::feed::Feed;
use crate::source::parse_media_type;
use crate::trace::{check, trace};

#[implement(IMFMediaStream2)]
pub struct Stream {
    /// Taken at shutdown, which breaks the source <-> stream reference cycle.
    source: Mutex<Option<Mt<IMFMediaSource>>>,
    sd: Mt<IMFStreamDescriptor>,
    queue: Mt<IMFMediaEventQueue>,
    inner: Mutex<Inner>,
    _live: Live,
}

struct Inner {
    running: bool,
    /// Frames requested since the start (for the log).
    requests: u64,
    shutdown: bool,
    state: MF_STREAM_STATE,
    /// What the app chose at the last start.
    format: (Format, u32, u32),
    feed: Feed,
}

impl Stream {
    pub fn new(source: IMFMediaSource, sd: IMFStreamDescriptor, feed: Feed) -> Result<Self> {
        Ok(Self {
            source: Mutex::new(Some(Mt(source))),
            sd: Mt(sd),
            queue: Mt(unsafe { MFCreateEventQueue()? }),
            inner: Mutex::new(Inner {
                running: false,
                requests: 0,
                shutdown: false,
                state: MF_STREAM_STATE_STOPPED,
                format: (Format::Nv12, 1280, 720),
                feed,
            }),
            _live: Live::new(),
        })
    }

    fn inner(&self) -> Result<std::sync::MutexGuard<'_, Inner>> {
        let inner = self.inner.lock().map_err(|_| E_FAIL)?;
        if inner.shutdown {
            return Err(MF_E_SHUTDOWN.into());
        }
        Ok(inner)
    }

    /// Fails once the stream is shut down.
    fn alive(&self) -> Result<()> {
        self.inner().map(drop)
    }

    /// Starts streaming in `media_type` (called by the source).
    pub fn start(&self, media_type: &IMFMediaType, start: *const PROPVARIANT) -> Result<()> {
        let mut inner = self.inner()?;
        inner.format = check("reading the chosen format", parse_media_type(media_type))?;
        inner.requests = 0;
        trace!("stream: start in {:?}", inner.format);
        inner.running = true;
        inner.state = MF_STREAM_STATE_RUNNING;
        inner.feed.set_watched(true);
        unsafe {
            self.queue.QueueEventParamVar(
                MEStreamStarted.0 as u32,
                &GUID::zeroed(),
                HRESULT(0),
                start,
            )
        }
    }

    /// Stops streaming (called by the source).
    pub fn stop(&self) -> Result<()> {
        let mut inner = self.inner()?;
        trace!("stream: stop after {} frames", inner.requests);
        inner.running = false;
        inner.state = MF_STREAM_STATE_STOPPED;
        inner.feed.set_watched(false);
        unsafe {
            self.queue.QueueEventParamVar(
                MEStreamStopped.0 as u32,
                &GUID::zeroed(),
                HRESULT(0),
                std::ptr::null(),
            )
        }
    }

    /// Ends the stream for good (called by the source's shutdown).
    pub fn shutdown(&self) {
        trace!("stream: shutdown");
        if let Ok(mut inner) = self.inner.lock() {
            inner.running = false;
            inner.shutdown = true;
            inner.feed.set_watched(false);
        }
        unsafe {
            let _ = self.queue.Shutdown();
        }
        if let Ok(mut source) = self.source.lock() {
            source.take();
        }
    }
}

impl IMFMediaEventGenerator_Impl for Stream_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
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

impl IMFMediaStream_Impl for Stream_Impl {
    fn GetMediaSource(&self) -> Result<IMFMediaSource> {
        trace!("stream: GetMediaSource");
        self.source
            .lock()
            .map_err(|_| E_FAIL)?
            .as_ref()
            .map(|s| s.0.clone())
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }

    fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
        trace!("stream: GetStreamDescriptor");
        self.alive()?;
        Ok(self.sd.0.clone())
    }

    fn RequestSample(&self, token: Ref<IUnknown>) -> Result<()> {
        let sample = {
            let mut inner = self.inner()?;
            if !inner.running {
                trace!("stream: RequestSample while stopped");
                return Err(MF_E_MEDIA_SOURCE_WRONGSTATE.into());
            }
            inner.requests += 1;
            if inner.requests == 1 || inner.requests.is_multiple_of(900) {
                trace!("stream: frame {}", inner.requests);
            }
            let (format, w, h) = inner.format;
            check("making a sample", inner.feed.sample(format, w, h))?
        };
        unsafe {
            if let Some(token) = token.as_ref() {
                sample.SetUnknown(&MFSampleExtension_Token, token)?;
            }
            self.queue.QueueEventParamUnk(
                MEMediaSample.0 as u32,
                &GUID::zeroed(),
                HRESULT(0),
                &sample,
            )
        }
    }
}

impl IMFMediaStream2_Impl for Stream_Impl {
    fn SetStreamState(&self, value: MF_STREAM_STATE) -> Result<()> {
        trace!("stream: SetStreamState({})", value.0);
        self.inner()?.state = value;
        Ok(())
    }

    fn GetStreamState(&self) -> Result<MF_STREAM_STATE> {
        Ok(self.inner()?.state)
    }
}
