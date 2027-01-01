// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Linux virtual camera backend: streams YUYV frames to a v4l2loopback device using V4L2 mmap
//! streaming.
//!
//! Streaming I/O (REQBUFS/QBUF/STREAMON) is used rather than plain `write()`: with
//! `exclusive_caps=1`, v4l2loopback only treats an opener as the writer through the streaming path,
//! and after a `write()`-based producer exits the device can end up advertising neither capture nor
//! output until the module is reloaded. Frames are rendered straight into the driver's buffers.

use std::collections::VecDeque;
use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::{mem, ptr, slice};

use anyhow::{Context, Result, bail};

use super::VirtualCamera;

pub(super) fn open(
    device: &str,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<Box<dyn VirtualCamera>> {
    Ok(Box::new(VirtualCam::open(
        Path::new(device),
        width,
        height,
        fps,
    )?))
}

struct VirtualCam {
    fd: OwnedFd,
    buffers: Vec<MappedBuffer>,
    /// Buffers not currently owned by the driver, oldest frame first.
    free: VecDeque<u32>,
    /// Buffers handed to the driver, in that order.
    queued: VecDeque<u32>,
    current: Option<u32>,
    frame_size: usize,
    /// The client-usage event type the driver accepted, once subscribed.
    usage_event: Option<u32>,
}

struct MappedBuffer {
    ptr: *mut u8,
    len: usize,
}

const NUM_BUFFERS: u32 = 3;

impl VirtualCam {
    fn open(path: &Path, width: u32, height: u32, fps: u32) -> Result<Self> {
        let cpath = CString::new(path.as_os_str().as_bytes())?;
        // Non-blocking, so that VIDIOC_DQBUF can't wait forever: see `reclaim`.
        let flags = libc::O_RDWR | libc::O_CLOEXEC | libc::O_NONBLOCK;
        let raw = unsafe { libc::open(cpath.as_ptr(), flags) };
        if raw < 0 {
            return Err(io::Error::last_os_error()).with_context(|| {
                format!(
                    "opening virtual camera {} (is v4l2loopback loaded? see README)",
                    path.display()
                )
            });
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };

        let mut cap: sys::Capability = unsafe { mem::zeroed() };
        sys::ioctl(&fd, sys::VIDIOC_QUERYCAP, &mut cap).context("VIDIOC_QUERYCAP")?;
        let driver = sys::cstr(&cap.driver);
        let card = sys::cstr(&cap.card);
        if !driver.contains("loopback") {
            bail!(
                "{} is \"{card}\" ({driver}), not a v4l2loopback device",
                path.display()
            );
        }

        let mut fmt: sys::Format = unsafe { mem::zeroed() };
        fmt.type_ = sys::BUF_TYPE_VIDEO_OUTPUT;
        fmt.pix = sys::PixFormat {
            width,
            height,
            pixelformat: u32::from_le_bytes(*b"YUYV"),
            field: sys::FIELD_NONE,
            bytesperline: width * 2,
            sizeimage: width * height * 2,
            colorspace: sys::COLORSPACE_SRGB,
            ..unsafe { mem::zeroed() }
        };
        sys::ioctl(&fd, sys::VIDIOC_S_FMT, &mut fmt).with_context(|| {
            format!(
                "setting {width}x{height} YUYV on {}. If another program is writing to it, stop that \
                 program first",
                path.display()
            )
        })?;
        if fmt.pix.width != width
            || fmt.pix.height != height
            || &fmt.pix.pixelformat.to_le_bytes() != b"YUYV"
        {
            bail!(
                "virtual camera refused {width}x{height} YUYV (got {}x{}). Close any app that is \
                 using {} and try again",
                fmt.pix.width,
                fmt.pix.height,
                path.display()
            );
        }
        let frame_size = fmt.pix.sizeimage as usize;

        // Tell consumers the nominal frame rate (best effort).
        let mut parm: sys::StreamParm = unsafe { mem::zeroed() };
        parm.type_ = sys::BUF_TYPE_VIDEO_OUTPUT;
        parm.timeperframe = [1, fps.max(1)];
        if let Err(e) = sys::ioctl(&fd, sys::VIDIOC_S_PARM, &mut parm) {
            log::debug!("VIDIOC_S_PARM failed: {e}");
        }

        let mut req = sys::RequestBuffers {
            count: NUM_BUFFERS,
            type_: sys::BUF_TYPE_VIDEO_OUTPUT,
            memory: sys::MEMORY_MMAP,
            ..unsafe { mem::zeroed() }
        };
        sys::ioctl(&fd, sys::VIDIOC_REQBUFS, &mut req).context("VIDIOC_REQBUFS")?;
        if req.count == 0 {
            bail!("driver allocated no output buffers");
        }

        let mut cam = Self {
            fd,
            buffers: Vec::new(),
            free: VecDeque::new(),
            queued: VecDeque::new(),
            current: None,
            frame_size,
            usage_event: None,
        };
        for index in 0..req.count {
            let mut buf = sys::Buffer::new(index);
            sys::ioctl(&cam.fd, sys::VIDIOC_QUERYBUF, &mut buf).context("VIDIOC_QUERYBUF")?;
            let len = buf.length as usize;
            let p = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    cam.fd.as_raw_fd(),
                    buf.m as libc::off_t,
                )
            };
            if p == libc::MAP_FAILED {
                return Err(io::Error::last_os_error()).context("mmap of output buffer");
            }
            if len < frame_size {
                bail!("driver buffer ({len} B) smaller than a frame ({frame_size} B)");
            }
            cam.buffers.push(MappedBuffer { ptr: p.cast(), len });
            cam.free.push_back(index);
        }

        let mut ty = sys::BUF_TYPE_VIDEO_OUTPUT as libc::c_int;
        sys::ioctl(&cam.fd, sys::VIDIOC_STREAMON, &mut ty).context("VIDIOC_STREAMON")?;

        log::info!(
            "virtual camera: {} ({card}) {width}x{height} YUYV, {} buffers",
            path.display(),
            req.count
        );
        Ok(cam)
    }

    /// Takes buffers back from the driver. Never waits: v4l2loopback gives them back at any time.
    ///
    /// Ubuntu's v4l2loopback 0.15.3 (its fix-buffer-queue-management.patch) forgets the queued
    /// buffers whenever an app requests its own (REQBUFS). If that leaves its queue empty,
    /// VIDIOC_DQBUF fails with EFAULT. With the patch's newer version, proposed upstream
    /// (v4l2loopback/v4l2loopback#656), it fails with EAGAIN, or waits forever without O_NONBLOCK.
    /// If a frame was being rendered meanwhile, the queue then holds just that one, and the driver
    /// gives it back ahead of the older ones it forgot.
    fn reclaim(&mut self) -> Result<()> {
        let mut buf = sys::Buffer::new(0);
        let count = match sys::ioctl(&self.fd, sys::VIDIOC_DQBUF, &mut buf) {
            // The driver is done with this buffer, so also with the older ones: it forgot them, or
            // it always gives back the newest (0.12.7).
            Ok(()) => self
                .queued
                .iter()
                .position(|&i| i == buf.index)
                .map_or(self.queued.len(), |pos| pos + 1),
            Err(e) if matches!(e.raw_os_error(), Some(libc::EFAULT | libc::EAGAIN)) => {
                log::debug!("the driver forgot the queued buffers: reusing them");
                self.queued.len()
            }
            Err(e) => return Err(e).context("VIDIOC_DQBUF"),
        };
        self.free.extend(self.queued.drain(..count));
        Ok(())
    }

    /// Marks the buffers as mapped again if the driver forgot that they are.
    ///
    /// When an app requests its buffers, v4l2loopback 0.12.7 clears this flag on all of them until
    /// that app maps them. Meanwhile, VIDIOC_DQBUF fails with EINVAL for the other apps reading,
    /// and they stop (issue #7). Any new mapping sets the flag again, and it stays set afterwards.
    fn restore_mapped_flags(&self) {
        for index in 0..self.buffers.len() as u32 {
            let mut buf = sys::Buffer::new(index);
            if sys::ioctl(&self.fd, sys::VIDIOC_QUERYBUF, &mut buf).is_err()
                || buf.flags & sys::BUF_FLAG_MAPPED != 0
            {
                continue;
            }
            // Best effort: vcam itself doesn't need the flag.
            let len = buf.length as usize;
            unsafe {
                let p = libc::mmap(
                    ptr::null_mut(),
                    len,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    self.fd.as_raw_fd(),
                    buf.m as libc::off_t,
                );
                if p != libc::MAP_FAILED {
                    libc::munmap(p, len);
                }
            }
        }
    }
}

impl VirtualCamera for VirtualCam {
    /// Returns the next frame buffer to render into (`frame_size` bytes of YUYV). Never blocks.
    fn next_frame(&mut self) -> Result<&mut [u8]> {
        let index = match self.current {
            Some(i) => i,
            None => {
                if self.free.is_empty() {
                    self.reclaim()?;
                }
                let i = self.free.pop_front().context("no output buffers")?;
                self.current = Some(i);
                i
            }
        };
        let b = &self.buffers[index as usize];
        Ok(unsafe { slice::from_raw_parts_mut(b.ptr, self.frame_size) })
    }

    /// Hands the buffer returned by [`Self::next_frame`] to the driver.
    fn submit(&mut self) -> Result<()> {
        let Some(index) = self.current.take() else {
            return Ok(());
        };
        let mut buf = sys::Buffer::new(index);
        buf.bytesused = self.frame_size as u32;
        buf.field = sys::FIELD_NONE;
        let mut ts: libc::timespec = unsafe { mem::zeroed() };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
        buf.timestamp = libc::timeval {
            tv_sec: ts.tv_sec,
            tv_usec: ts.tv_nsec / 1000,
        };
        // Right before the apps waiting for this frame wake up.
        self.restore_mapped_flags();
        if let Err(e) = sys::ioctl(&self.fd, sys::VIDIOC_QBUF, &mut buf) {
            self.free.push_front(index);
            return Err(e).context("VIDIOC_QBUF");
        }
        self.queued.push_back(index);
        Ok(())
    }

    /// Asks v4l2loopback to report how many apps are reading this device ("client usage"
    /// events). Returns `false` if the driver doesn't support it.
    ///
    /// The event's type differs between versions: upstream uses PRIVATE_START + 0x08E00000 + 1,
    /// while e.g. Ubuntu's 0.12.7 build uses PRIVATE_START itself; both are tried.
    fn watch_readers(&mut self) -> bool {
        for ty in sys::EVENT_CLIENT_USAGE_TYPES {
            let mut sub: sys::EventSubscription = unsafe { mem::zeroed() };
            sub.type_ = ty;
            sub.flags = sys::EVENT_SUB_FL_SEND_INITIAL; // also send the current count right away
            if sys::ioctl(&self.fd, sys::VIDIOC_SUBSCRIBE_EVENT, &mut sub).is_ok() {
                self.usage_event = Some(ty);
                return true;
            }
        }
        false
    }

    /// The latest reader count reported since the last call, if any (never blocks).
    fn poll_readers(&self) -> Option<u32> {
        let mut latest = None;
        loop {
            let mut pfd = libc::pollfd {
                fd: self.fd.as_raw_fd(),
                events: libc::POLLPRI,
                revents: 0,
            };
            if unsafe { libc::poll(&mut pfd, 1, 0) } <= 0 || pfd.revents & libc::POLLPRI == 0 {
                return latest;
            }
            let mut ev: sys::Event = unsafe { mem::zeroed() };
            if sys::ioctl(&self.fd, sys::VIDIOC_DQEVENT, &mut ev).is_err() {
                return latest;
            }
            if Some(ev.type_) == self.usage_event {
                latest = Some(u32::from_ne_bytes(ev.data[..4].try_into().unwrap()));
            }
        }
    }
}

impl Drop for VirtualCam {
    fn drop(&mut self) {
        let mut ty = sys::BUF_TYPE_VIDEO_OUTPUT as libc::c_int;
        let _ = sys::ioctl(&self.fd, sys::VIDIOC_STREAMOFF, &mut ty);
        for b in &self.buffers {
            unsafe { libc::munmap(b.ptr.cast(), b.len) };
        }
    }
}

/// Minimal V4L2 UAPI definitions (x86_64 / aarch64 layout, see linux/videodev2.h).
mod sys {
    use std::io;
    use std::os::fd::{AsRawFd, OwnedFd};

    pub const BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
    pub const MEMORY_MMAP: u32 = 1;
    pub const BUF_FLAG_MAPPED: u32 = 1;
    pub const FIELD_NONE: u32 = 1;
    pub const COLORSPACE_SRGB: u32 = 8;

    const fn iowr(nr: u64, size: usize) -> u64 {
        (3 << 30) | ((size as u64) << 16) | ((b'V' as u64) << 8) | nr
    }
    const fn ior(nr: u64, size: usize) -> u64 {
        (2 << 30) | ((size as u64) << 16) | ((b'V' as u64) << 8) | nr
    }
    const fn iow(nr: u64, size: usize) -> u64 {
        (1 << 30) | ((size as u64) << 16) | ((b'V' as u64) << 8) | nr
    }

    pub const VIDIOC_QUERYCAP: u64 = ior(0, size_of::<Capability>());
    pub const VIDIOC_S_FMT: u64 = iowr(5, size_of::<Format>());
    pub const VIDIOC_REQBUFS: u64 = iowr(8, size_of::<RequestBuffers>());
    pub const VIDIOC_QUERYBUF: u64 = iowr(9, size_of::<Buffer>());
    pub const VIDIOC_QBUF: u64 = iowr(15, size_of::<Buffer>());
    pub const VIDIOC_DQBUF: u64 = iowr(17, size_of::<Buffer>());
    pub const VIDIOC_STREAMON: u64 = iow(18, size_of::<libc::c_int>());
    pub const VIDIOC_STREAMOFF: u64 = iow(19, size_of::<libc::c_int>());
    pub const VIDIOC_S_PARM: u64 = iowr(22, size_of::<StreamParm>());
    pub const VIDIOC_DQEVENT: u64 = ior(89, size_of::<Event>());
    pub const VIDIOC_SUBSCRIBE_EVENT: u64 = iow(90, size_of::<EventSubscription>());

    /// v4l2loopback's "client usage" event type, carrying the number of readers as a u32:
    /// upstream (V4L2_EVENT_PRIVATE_START + 0x08E00000 + 1), then older builds (PRIVATE_START).
    pub const EVENT_CLIENT_USAGE_TYPES: [u32; 2] = [0x0800_0000 + 0x08E0_0000 + 1, 0x0800_0000];
    pub const EVENT_SUB_FL_SEND_INITIAL: u32 = 1;

    #[repr(C)]
    pub struct EventSubscription {
        pub type_: u32,
        pub id: u32,
        pub flags: u32,
        pub reserved: [u32; 5],
    }

    /// `struct v4l2_event` (the 64-byte payload union is 8-byte aligned).
    #[repr(C)]
    pub struct Event {
        pub type_: u32,
        _pad: u32,
        pub data: [u8; 64],
        pub pending: u32,
        pub sequence: u32,
        pub timestamp: libc::timespec,
        pub id: u32,
        pub reserved: [u32; 8],
    }

    #[repr(C)]
    pub struct Capability {
        pub driver: [u8; 16],
        pub card: [u8; 32],
        pub bus_info: [u8; 32],
        pub version: u32,
        pub capabilities: u32,
        pub device_caps: u32,
        pub reserved: [u32; 3],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct PixFormat {
        pub width: u32,
        pub height: u32,
        pub pixelformat: u32,
        pub field: u32,
        pub bytesperline: u32,
        pub sizeimage: u32,
        pub colorspace: u32,
        pub priv_: u32,
        pub flags: u32,
        pub ycbcr_enc: u32,
        pub quantization: u32,
        pub xfer_func: u32,
    }

    /// `struct v4l2_format`: the 200-byte union is 8-byte aligned because it contains pointers.
    #[repr(C)]
    pub struct Format {
        pub type_: u32,
        _pad: u32,
        pub pix: PixFormat,
        _rest: [u8; 200 - size_of::<PixFormat>()],
    }

    /// `struct v4l2_streamparm` with the `v4l2_outputparm` member of the union.
    #[repr(C)]
    pub struct StreamParm {
        pub type_: u32,
        pub capability: u32,
        pub outputmode: u32,
        pub timeperframe: [u32; 2],
        pub extendedmode: u32,
        pub writebuffers: u32,
        _reserved: [u32; 4],
        _rest: [u8; 200 - 40],
    }

    #[repr(C)]
    pub struct RequestBuffers {
        pub count: u32,
        pub type_: u32,
        pub memory: u32,
        pub capabilities: u32,
        pub flags: u8,
        pub reserved: [u8; 3],
    }

    #[repr(C)]
    pub struct Buffer {
        pub index: u32,
        pub type_: u32,
        pub bytesused: u32,
        pub flags: u32,
        pub field: u32,
        pub timestamp: libc::timeval,
        pub timecode: [u32; 4],
        pub sequence: u32,
        pub memory: u32,
        /// `m` union: `offset` for MMAP buffers.
        pub m: u64,
        pub length: u32,
        pub reserved2: u32,
        pub request_fd: i32,
    }

    impl Buffer {
        pub fn new(index: u32) -> Self {
            let mut b: Self = unsafe { std::mem::zeroed() };
            b.index = index;
            b.type_ = BUF_TYPE_VIDEO_OUTPUT;
            b.memory = MEMORY_MMAP;
            b
        }
    }

    // Guard the hand-written layouts against the kernel's sizes.
    const _: () = assert!(size_of::<Capability>() == 104);
    const _: () = assert!(size_of::<Format>() == 208);
    const _: () = assert!(size_of::<StreamParm>() == 204);
    const _: () = assert!(size_of::<RequestBuffers>() == 20);
    const _: () = assert!(size_of::<Buffer>() == 88);
    const _: () = assert!(size_of::<EventSubscription>() == 32);
    const _: () = assert!(size_of::<Event>() == 136);

    pub fn ioctl<T>(fd: &OwnedFd, req: u64, arg: &mut T) -> io::Result<()> {
        loop {
            let r = unsafe { libc::ioctl(fd.as_raw_fd(), req as libc::c_ulong, arg as *mut T) };
            if r >= 0 {
                return Ok(());
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }

    pub fn cstr(b: &[u8]) -> String {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;

    /// The device to test on. The guard keeps the tests from using it at the same time.
    fn test_device() -> (String, MutexGuard<'static, ()>) {
        static IN_USE: Mutex<()> = Mutex::new(());
        let guard = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        let device = std::env::var("VCAM_TEST_OUTPUT").expect("set VCAM_TEST_OUTPUT");
        (device, guard)
    }

    const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;

    /// Opens the device like an app that is about to read it, and requests buffers.
    fn join_as_reader(device: &str) -> Result<OwnedFd> {
        let app: OwnedFd = std::fs::File::options()
            .read(true)
            .write(true)
            .open(device)?
            .into();
        let mut req = sys::RequestBuffers {
            count: 4,
            type_: BUF_TYPE_VIDEO_CAPTURE,
            memory: sys::MEMORY_MMAP,
            ..unsafe { mem::zeroed() }
        };
        sys::ioctl(&app, sys::VIDIOC_REQBUFS, &mut req).context("the reader's REQBUFS")?;
        Ok(app)
    }

    /// An app that starts reading must not stop the virtual camera: some v4l2loopback builds
    /// forget the queued buffers when it requests its own, and the next VIDIOC_DQBUF fails with
    /// EFAULT. Needs a v4l2loopback device that nothing else uses:
    /// `VCAM_TEST_OUTPUT=/dev/video10 cargo test survives_new_readers -- --ignored`
    #[test]
    #[ignore]
    fn survives_new_readers() -> Result<()> {
        let (device, _guard) = test_device();
        let mut cam = VirtualCam::open(Path::new(&device), 640, 480, 30)?;
        // More frames than there are buffers, so that some must come back from the driver.
        let mut send_frames = |when: &str| -> Result<()> {
            for _ in 0..2 * NUM_BUFFERS {
                cam.next_frame().with_context(|| when.to_string())?.fill(0);
                cam.submit().with_context(|| when.to_string())?;
            }
            Ok(())
        };
        send_frames("without a reader")?;
        for reader in 1..=2 {
            let app = join_as_reader(&device)?;
            send_frames(&format!("after reader {reader} requested its buffers"))?;
            drop(app);
            send_frames(&format!("after reader {reader} left"))?;
        }
        Ok(())
    }

    /// An app that starts reading while a frame is being rendered must not cost the virtual
    /// camera its other buffers: it would then render into the frame apps are reading (issue #3).
    /// Needs a v4l2loopback device that nothing else uses:
    /// `VCAM_TEST_OUTPUT=/dev/video10 cargo test keeps_buffers_when_reader_joins_mid_frame -- --ignored`
    #[test]
    #[ignore]
    fn keeps_buffers_when_reader_joins_mid_frame() -> Result<()> {
        /// Sends some frames and returns how many different buffers they used.
        fn buffers_used(cam: &mut VirtualCam) -> Result<usize> {
            let mut used = HashSet::new();
            for _ in 0..4 * NUM_BUFFERS {
                cam.next_frame()?.fill(0);
                used.insert(cam.current);
                cam.submit()?;
            }
            Ok(used.len())
        }

        let (device, _guard) = test_device();
        let mut cam = VirtualCam::open(Path::new(&device), 640, 480, 30)?;
        buffers_used(&mut cam)?; // from here on, buffers come back from the driver
        let before = buffers_used(&mut cam)?;
        assert!(
            before > 1,
            "this driver always gives back the same buffer, even without a reader: can't test"
        );

        cam.next_frame()?;
        let _app = join_as_reader(&device)?;
        cam.submit()?;
        let after = buffers_used(&mut cam)?;
        assert_eq!(after, before, "buffers in use after a reader joined");
        Ok(())
    }

    /// An app that starts reading must not stop the ones that already are (issue #7).
    /// Needs a v4l2loopback device that nothing else uses:
    /// `VCAM_TEST_OUTPUT=/dev/video10 cargo test readers_survive_others_joining -- --ignored`
    #[test]
    #[ignore]
    fn readers_survive_others_joining() -> Result<()> {
        let capture_buffer = |index| {
            let mut buf = sys::Buffer::new(index);
            buf.type_ = BUF_TYPE_VIDEO_CAPTURE;
            buf
        };
        let (device, _guard) = test_device();
        let mut cam = VirtualCam::open(Path::new(&device), 640, 480, 30)?;
        cam.next_frame()?.fill(0);
        cam.submit()?;

        let app = join_as_reader(&device)?;
        let mut ty = BUF_TYPE_VIDEO_CAPTURE as libc::c_int;
        sys::ioctl(&app, sys::VIDIOC_STREAMON, &mut ty).context("the reader's STREAMON")?;
        for frame in 0..4 * NUM_BUFFERS {
            // An app that has requested its buffers, but not mapped them yet.
            let _other = match join_as_reader(&device) {
                Ok(other) => other,
                // Since 0.14.0, only one app can read at a time.
                Err(e)
                    if e.root_cause()
                        .downcast_ref::<io::Error>()
                        .is_some_and(|e| e.raw_os_error() == Some(libc::EBUSY)) =>
                {
                    println!("this driver allows only one reader: nothing to check");
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            cam.next_frame()?.fill(0);
            cam.submit()?;
            let mut buf = capture_buffer(0);
            sys::ioctl(&app, sys::VIDIOC_DQBUF, &mut buf)
                .with_context(|| format!("the reader's DQBUF, frame {frame}"))?;
            sys::ioctl(&app, sys::VIDIOC_QBUF, &mut buf).context("the reader's QBUF")?;
        }
        Ok(())
    }
}
