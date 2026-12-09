// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The frames vcam hands to its Windows virtual camera.
//!
//! On Windows the virtual camera is a media source DLL (`vcam-camera-windows`) that the Camera
//! Frame Server service loads, in another process and session than vcam. The two share one named
//! memory section, laid out here:
//!
//! ```text
//! offset 0          Header (one page): magic, version, readers, frame sequence, heartbeat,
//!                   size of the frame in each slot
//! HEADER_SIZE       slot 0: one YUYV frame, up to MAX_WIDTH x MAX_HEIGHT
//! + SLOT_SIZE       slot 1
//! ```
//!
//! - The **DLL creates the section** (named objects in `Global\` need a privilege that services
//!   have and users don't), letting the user's session open it, and keeps `readers` up to date:
//!   how many apps are watching. vcam opens it when it exists and runs the real camera while
//!   `readers > 0`.
//! - **vcam writes frames** alternately into the two slots and then bumps `seq`; the slot of the
//!   latest frame is `seq % 2`. The DLL copies that slot whenever an app asks for a frame, so a
//!   frame is only overwritten two frames later, long after the copy (a few hundred µs) is done;
//!   `seq` is checked again after copying to be sure.
//! - `heartbeat_ms` is the writer's clock (milliseconds since boot, the same in every process)
//!   at the last frame: a stale one means vcam stopped, and the DLL shows a placeholder.
//!
//! The layout only uses plain integers and atomics, so the logic is tested on any OS.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};

#[cfg(windows)]
mod mapping;
#[cfg(windows)]
pub use mapping::{Mapping, now_ms};

/// COM class id of the virtual camera media source.
pub const CLSID: u128 = 0xf7c528e0_5fc8_4cff_9057_801b5bb1db30;
/// [`CLSID`] as Windows writes it, e.g. in the registry and for `MFCreateVirtualCamera`.
pub const CLSID_STR: &str = "{F7C528E0-5FC8-4CFF-9057-801B5BB1DB30}";
/// Name of the shared memory section.
pub const MAPPING_NAME: &str = "Global\\vcam-virtual-camera";
/// The camera name apps show.
pub const CAMERA_NAME: &str = "VCam";

pub const MAGIC: u32 = u32::from_le_bytes(*b"VCAM");
pub const VERSION: u32 = 1;
/// Largest frame vcam can send (the largest output size it accepts).
pub const MAX_WIDTH: u32 = 3840;
pub const MAX_HEIGHT: u32 = 2160;
pub const HEADER_SIZE: usize = 4096;
pub const SLOT_SIZE: usize = MAX_WIDTH as usize * MAX_HEIGHT as usize * 2;
/// Size of the whole section.
pub const SIZE: usize = HEADER_SIZE + 2 * SLOT_SIZE;
/// After this long without a frame, vcam is considered stopped.
pub const STALE_MS: u64 = 1000;

#[repr(C)]
struct SlotInfo {
    width: AtomicU32,
    height: AtomicU32,
}

#[repr(C)]
struct Header {
    magic: AtomicU32,
    version: AtomicU32,
    /// Apps watching the camera, kept by the DLL.
    readers: AtomicU32,
    _reserved: u32,
    /// Frames published so far; the latest is in slot `seq % 2`.
    seq: AtomicU64,
    /// Writer's clock (ms since boot) at the last frame.
    heartbeat_ms: AtomicU64,
    slots: [SlotInfo; 2],
}

const _: () = assert!(size_of::<Header>() <= HEADER_SIZE);

/// The latest frame, as copied by [`Shared::latest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    pub width: u32,
    pub height: u32,
    /// Its sequence number: a new frame has a higher one.
    pub seq: u64,
    /// The writer's clock when it was published.
    pub heartbeat_ms: u64,
}

/// A view of the shared section, wherever it is mapped.
pub struct Shared {
    base: *mut u8,
}

// SAFETY: all shared state is accessed through atomics, or (frame bytes) guarded by `seq`.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Shared {
    /// # Safety
    /// `base` must point to at least [`SIZE`] bytes, aligned to 8, valid as long as the returned
    /// value lives.
    pub unsafe fn new(base: *mut u8) -> Self {
        debug_assert!((base as usize).is_multiple_of(8));
        Self { base }
    }

    fn header(&self) -> &Header {
        // SAFETY: see `new`; Header is only atomics and padding.
        unsafe { &*(self.base as *const Header) }
    }

    fn slot(&self, i: usize) -> *mut u8 {
        // SAFETY: within the section (see `new`).
        unsafe { self.base.add(HEADER_SIZE + i * SLOT_SIZE) }
    }

    /// Sets up a new section (zeroed by the OS), or one left with an older layout. Leaves a
    /// section in use alone. Called by the creator, the DLL.
    pub fn init(&self) {
        let h = self.header();
        if h.magic.load(Ordering::Acquire) == MAGIC && h.version.load(Ordering::Acquire) == VERSION
        {
            return;
        }
        h.readers.store(0, Ordering::Relaxed);
        h.seq.store(0, Ordering::Relaxed);
        h.heartbeat_ms.store(0, Ordering::Relaxed);
        h.version.store(VERSION, Ordering::Relaxed);
        h.magic.store(MAGIC, Ordering::Release);
    }

    /// Whether the section has the layout this code knows.
    pub fn is_valid(&self) -> bool {
        let h = self.header();
        h.magic.load(Ordering::Acquire) == MAGIC && h.version.load(Ordering::Acquire) == VERSION
    }

    pub fn readers(&self) -> u32 {
        self.header().readers.load(Ordering::Acquire)
    }

    /// One more app watching (DLL).
    pub fn add_reader(&self) {
        self.header().readers.fetch_add(1, Ordering::AcqRel);
    }

    /// One app fewer (DLL). Never goes below zero.
    pub fn remove_reader(&self) {
        let _ = self
            .header()
            .readers
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1));
    }

    /// Publishes a YUYV frame (writer: vcam). Frames larger than [`MAX_WIDTH`] x
    /// [`MAX_HEIGHT`], or with odd widths or the wrong length, are refused.
    pub fn publish(&self, width: u32, height: u32, yuyv: &[u8], now_ms: u64) -> bool {
        let len = width as usize * height as usize * 2;
        if width > MAX_WIDTH || height > MAX_HEIGHT || !width.is_multiple_of(2) || yuyv.len() != len
        {
            return false;
        }
        let h = self.header();
        let seq = h.seq.load(Ordering::Relaxed);
        let i = ((seq + 1) % 2) as usize;
        // SAFETY: the slot holds SLOT_SIZE >= len bytes. Readers only read slot `seq % 2`, the
        // other one, until `seq` is bumped below.
        unsafe { std::ptr::copy_nonoverlapping(yuyv.as_ptr(), self.slot(i), len) };
        h.slots[i].width.store(width, Ordering::Relaxed);
        h.slots[i].height.store(height, Ordering::Relaxed);
        h.heartbeat_ms.store(now_ms, Ordering::Relaxed);
        h.seq.store(seq + 1, Ordering::Release);
        true
    }

    /// Size of the latest frame, if any was published.
    pub fn latest_size(&self) -> Option<(u32, u32)> {
        let h = self.header();
        let seq = h.seq.load(Ordering::Acquire);
        let slot = &h.slots[(seq % 2) as usize];
        (seq > 0).then(|| {
            (
                slot.width.load(Ordering::Relaxed),
                slot.height.load(Ordering::Relaxed),
            )
        })
    }

    /// Copies the latest frame into `dst` (resized to fit), if any was published (reader: DLL).
    pub fn latest(&self, dst: &mut Vec<u8>) -> Option<FrameInfo> {
        let h = self.header();
        for _ in 0..3 {
            let seq = h.seq.load(Ordering::Acquire);
            if seq == 0 {
                return None;
            }
            let i = (seq % 2) as usize;
            let (width, height) = (
                h.slots[i].width.load(Ordering::Relaxed),
                h.slots[i].height.load(Ordering::Relaxed),
            );
            let heartbeat_ms = h.heartbeat_ms.load(Ordering::Relaxed);
            let len = (width as usize * height as usize * 2).min(SLOT_SIZE);
            dst.resize(len, 0);
            // SAFETY: the slot holds SLOT_SIZE >= len bytes.
            unsafe { std::ptr::copy_nonoverlapping(self.slot(i), dst.as_mut_ptr(), len) };
            fence(Ordering::Acquire);
            // The writer only touches this slot again when publishing frame seq + 2, i.e. after
            // bumping seq to seq + 1 first.
            if h.seq.load(Ordering::Relaxed) <= seq + 1 {
                return Some(FrameInfo {
                    width,
                    height,
                    seq,
                    heartbeat_ms,
                });
            }
        }
        None // the writer is far faster than this copy: give up for this frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zeroed, 8-aligned buffer of SIZE bytes, like a new mapping.
    fn section() -> Vec<u64> {
        vec![0u64; SIZE / 8]
    }

    #[test]
    fn frames_alternate_slots_and_come_back_whole() {
        let mut mem = section();
        let shm = unsafe { Shared::new(mem.as_mut_ptr().cast()) };
        assert!(!shm.is_valid());
        shm.init();
        assert!(shm.is_valid());
        let mut out = Vec::new();
        assert_eq!(shm.latest(&mut out), None);

        let a = vec![1u8; 4 * 2 * 2];
        let b = vec![2u8; 6 * 4 * 2];
        assert!(shm.publish(4, 2, &a, 100));
        assert!(shm.publish(6, 4, &b, 133));
        let info = shm.latest(&mut out).unwrap();
        assert_eq!(
            info,
            FrameInfo {
                width: 6,
                height: 4,
                seq: 2,
                heartbeat_ms: 133
            }
        );
        assert_eq!(out, b);
        assert_eq!(shm.latest_size(), Some((6, 4)));
        // The previous frame's slot was not touched by the second one.
        assert_eq!(unsafe { *shm.slot(1) }, 1);
    }

    #[test]
    fn bad_frames_are_refused() {
        let mut mem = section();
        let shm = unsafe { Shared::new(mem.as_mut_ptr().cast()) };
        shm.init();
        assert!(!shm.publish(3, 2, &[0; 12], 0)); // odd width
        assert!(!shm.publish(4, 2, &[0; 10], 0)); // wrong length
        assert!(!shm.publish(MAX_WIDTH + 2, 2, &vec![0; (MAX_WIDTH as usize + 2) * 4], 0));
        assert_eq!(shm.latest(&mut Vec::new()), None);
    }

    #[test]
    fn readers_never_go_negative_and_init_keeps_a_live_section() {
        let mut mem = section();
        let shm = unsafe { Shared::new(mem.as_mut_ptr().cast()) };
        shm.init();
        shm.remove_reader();
        assert_eq!(shm.readers(), 0);
        shm.add_reader();
        shm.add_reader();
        shm.remove_reader();
        assert_eq!(shm.readers(), 1);
        shm.init(); // e.g. the DLL loaded again while vcam holds the section
        assert_eq!(shm.readers(), 1);
    }
}
