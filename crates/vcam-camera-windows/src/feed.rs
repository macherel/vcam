// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Frames for the stream: vcam's latest one from shared memory, converted for the app, or black
//! while vcam isn't sending any. Also tells vcam whether this stream is being watched.

use std::time::{Duration, Instant};

use vcam_shm::{Mapping, STALE_MS, now_ms};
use windows::Win32::Media::MediaFoundation::{
    IMFSample, MFCreateMemoryBuffer, MFCreateSample, MFGetSystemTime,
};
use windows::core::Result;

use crate::convert::{self, Format};
use crate::trace::trace;

/// How often to try again to set up the shared memory when that failed.
const RETRY: Duration = Duration::from_secs(1);
/// Duration of a frame at the 30 fps the stream announces, in 100 ns units.
pub const FRAME_DURATION: i64 = 10_000_000 / 30;

pub struct Feed {
    shm: Option<Mapping>,
    last_attempt: Option<Instant>,
    /// Whether this stream is being watched, and whether vcam was told so.
    watched: bool,
    counted: bool,
    latest: Vec<u8>,
    scratch: Vec<u8>,
}

impl Feed {
    pub fn new() -> Self {
        let mut feed = Self {
            shm: None,
            last_attempt: None,
            watched: false,
            counted: false,
            latest: Vec::new(),
            scratch: Vec::new(),
        };
        feed.connect();
        feed
    }

    /// Sets up the shared memory if it isn't yet (and wasn't tried just now). The Frame Server
    /// can create it; anywhere else, opening one that exists is the best that can be done.
    fn connect(&mut self) {
        if self.shm.is_some() || self.last_attempt.is_some_and(|t| t.elapsed() < RETRY) {
            return;
        }
        self.last_attempt = Some(Instant::now());
        self.shm = match Mapping::create() {
            Ok(m) => {
                trace!("shared memory created");
                Some(m)
            }
            Err(e) => match Mapping::open() {
                Ok(m) => {
                    trace!("shared memory opened (creating it failed: {e})");
                    Some(m)
                }
                Err(e2) => {
                    trace!("no shared memory: creating failed ({e}), opening failed ({e2})");
                    None
                }
            },
        };
        self.sync_watched();
    }

    fn sync_watched(&mut self) {
        let Some(shm) = &self.shm else { return };
        match (self.watched, self.counted) {
            (true, false) => shm.add_reader(),
            (false, true) => shm.remove_reader(),
            _ => return,
        }
        self.counted = self.watched;
    }

    /// Starts or stops counting this stream among the apps watching vcam's camera.
    pub fn set_watched(&mut self, watched: bool) {
        self.watched = watched;
        self.connect();
        self.sync_watched();
    }

    /// The size of the frames vcam sends, if it is sending any.
    pub fn vcam_size(&mut self) -> Option<(u32, u32)> {
        self.connect();
        self.shm.as_ref()?.latest_size()
    }

    /// A sample holding the next frame, as `format` at `width` x `height`.
    pub fn sample(&mut self, format: Format, width: u32, height: u32) -> Result<IMFSample> {
        self.connect();
        let len = format.frame_len(width, height);
        let buffer = unsafe { MFCreateMemoryBuffer(len as u32)? };
        let mut ptr = std::ptr::null_mut();
        let mut max = 0u32;
        unsafe { buffer.Lock(&mut ptr, Some(&mut max), None)? };
        if ptr.is_null() || (max as usize) < len {
            unsafe { buffer.Unlock()? };
            return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
        }
        // SAFETY: the buffer is locked and holds at least `len` bytes.
        let out = unsafe { std::slice::from_raw_parts_mut(ptr, len) };
        let fresh = self.shm.as_ref().and_then(|shm| {
            shm.latest(&mut self.latest)
                .filter(|f| now_ms().saturating_sub(f.heartbeat_ms) < STALE_MS)
        });
        match fresh {
            Some(f) if f.width >= 2 && f.height >= 2 => convert::convert(
                &self.latest,
                (f.width, f.height),
                format,
                (width, height),
                out,
                &mut self.scratch,
            ),
            _ => convert::fill_black(format, width, height, out),
        }
        unsafe {
            buffer.Unlock()?;
            buffer.SetCurrentLength(len as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(MFGetSystemTime())?;
            sample.SetSampleDuration(FRAME_DURATION)?;
            Ok(sample)
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.watched = false;
        self.sync_watched();
    }
}
