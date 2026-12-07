// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Background images for `mode: image`: stills, animations (GIF, animated WebP, APNG) and videos.
//!
//! - Stills are fitted to the output size once.
//! - Animations are decoded in pure Rust; frames are kept at their native size and fitted to the
//!   output size as they play (cached when that fits in memory).
//! - Videos are decoded, looped, paced and scaled by an `ffmpeg` subprocess, which is only
//!   needed for videos.
//!
//! Animated backgrounds play on their own thread and publish the current frame; the video loop
//! just picks up the latest one, so it never waits. Playback pauses (and `ffmpeg` exits) while
//! the background isn't shown.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{AnimationDecoder, ImageFormat, RgbImage};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Largest total size of an animation's decoded frames (at their native size).
const MAX_ANIMATION_BYTES: usize = 512 * 1024 * 1024;
/// Fitted (output-size) frames of an animation are cached up to this total size.
const FIT_CACHE_BYTES: usize = 256 * 1024 * 1024;

/// What kind of background is set.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundKind {
    /// A still image.
    Image,
    /// An animated GIF, WebP or PNG.
    Animation,
    /// A video file (played with ffmpeg).
    Video,
}

/// A video file on disk; deleted on drop if it's a temporary copy.
pub struct VideoFile {
    pub path: PathBuf,
    pub temporary: bool,
}

impl Drop for VideoFile {
    fn drop(&mut self) {
        if self.temporary {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Where a background came from, to re-fit it when the output size changes.
#[derive(Clone)]
pub enum Source {
    /// An image or animation file's bytes.
    Bytes(Arc<Vec<u8>>),
    Video(Arc<VideoFile>),
}

pub struct Background {
    pub kind: BackgroundKind,
    /// Small JPEG for the UI.
    pub thumbnail_jpeg: Vec<u8>,
    pub source: Source,
    content: Content,
}

enum Content {
    Still(Arc<Vec<u8>>),
    Animated(Player),
}

impl Background {
    /// Decodes an image or animation file, fitted to `w x h`.
    pub fn from_image_bytes(bytes: Arc<Vec<u8>>, w: u32, h: u32) -> Result<Self, String> {
        let format = image::guess_format(&bytes)
            .map_err(|_| "not a supported image (JPEG, PNG, GIF or WebP)".to_string())?;
        let frames = decode_frames(&bytes, format)?;
        let thumbnail_jpeg = match &frames {
            Frames::Still(img) => thumbnail(img)?,
            Frames::Animated(f) => thumbnail(&f[0].0)?,
        };
        let (kind, content) = match frames {
            Frames::Still(img) => (
                BackgroundKind::Image,
                Content::Still(Arc::new(fit(&img, w, h))),
            ),
            Frames::Animated(frames) => (
                BackgroundKind::Animation,
                Content::Animated(Player::animation(frames, w, h)),
            ),
        };
        Ok(Self {
            kind,
            thumbnail_jpeg,
            source: Source::Bytes(bytes),
            content,
        })
    }

    /// Opens a video (validated by extracting its first frame), played at `fps`, fitted to `w x h`.
    pub fn from_video(file: Arc<VideoFile>, w: u32, h: u32, fps: u32) -> Result<Self, String> {
        if !ffmpeg_available() {
            return Err("video backgrounds need ffmpeg, which was not found in PATH".into());
        }
        let thumbnail_jpeg = video_thumbnail(&file.path)?;
        Ok(Self {
            kind: BackgroundKind::Video,
            thumbnail_jpeg,
            content: Content::Animated(Player::video(file.clone(), w, h, fps)),
            source: Source::Video(file),
        })
    }

    /// The same background fitted to a new output size.
    pub fn refit(&self, w: u32, h: u32, fps: u32) -> Result<Self, String> {
        match &self.source {
            Source::Bytes(b) => Self::from_image_bytes(b.clone(), w, h),
            Source::Video(f) => Self::from_video(f.clone(), w, h, fps),
        }
    }

    /// The current frame (RGB24 at the output size); `None` only if a video's first frame
    /// couldn't be extracted and playback hasn't produced one yet.
    pub fn frame(&self) -> Option<Arc<Vec<u8>>> {
        match &self.content {
            Content::Still(rgb) => Some(rgb.clone()),
            Content::Animated(p) => p.latest.lock().unwrap().clone(),
        }
    }

    /// Plays or pauses an animated background (no-op for stills).
    pub fn set_playing(&self, playing: bool) {
        if let Content::Animated(p) = &self.content {
            p.playing.store(playing, Ordering::Release);
        }
    }
}

enum Frames {
    Still(RgbImage),
    /// Full-canvas frames with their display duration.
    Animated(Vec<(RgbImage, Duration)>),
}

fn decode_frames(bytes: &[u8], format: ImageFormat) -> Result<Frames, String> {
    let bad = |e: image::ImageError| format!("could not decode the image: {e}");
    let animation = match format {
        ImageFormat::Gif => {
            let d = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(bad)?;
            Some(d.into_frames())
        }
        ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).map_err(bad)?;
            d.has_animation().then(|| d.into_frames())
        }
        ImageFormat::Png => {
            let d = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).map_err(bad)?;
            if d.is_apng().map_err(bad)? {
                Some(d.apng().map_err(bad)?.into_frames())
            } else {
                None
            }
        }
        _ => None,
    };
    let Some(frames) = animation else {
        let img = image::load_from_memory_with_format(bytes, format).map_err(bad)?;
        return Ok(Frames::Still(img.to_rgb8()));
    };
    let mut out = Vec::new();
    let mut total = 0usize;
    for frame in frames {
        let frame = frame.map_err(bad)?;
        let (num, den) = frame.delay().numer_denom_ms();
        // Browsers treat very short GIF delays (0 or 10 ms) as 100 ms; do the same.
        let ms = num.checked_div(den).unwrap_or(100);
        let delay = Duration::from_millis(if ms < 20 { 100 } else { ms as u64 });
        let rgb = image::DynamicImage::ImageRgba8(frame.into_buffer()).to_rgb8();
        total += rgb.as_raw().len();
        if total > MAX_ANIMATION_BYTES {
            return Err("animation too large to keep in memory; use a video file instead".into());
        }
        out.push((rgb, delay));
    }
    match out.len() {
        0 => Err("animation has no frames".into()),
        1 => Ok(Frames::Still(out.pop().unwrap().0)),
        _ => Ok(Frames::Animated(out)),
    }
}

/// Scales and crops to exactly `w x h` ("cover" fit), as RGB24.
pub fn fit(img: &RgbImage, w: u32, h: u32) -> Vec<u8> {
    let mut resizer = Resizer::new();
    fit_with(&mut resizer, img, w, h)
}

fn fit_with(resizer: &mut Resizer, img: &RgbImage, w: u32, h: u32) -> Vec<u8> {
    let mut dst = Image::new(w, h, PixelType::U8x3);
    let src = ImageRef::new(img.width(), img.height(), img.as_raw(), PixelType::U8x3)
        .expect("RgbImage buffer matches its size");
    let opts = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3))
        .fit_into_destination(None);
    resizer
        .resize(&src, &mut dst, &opts)
        .expect("same pixel type");
    dst.into_vec()
}

fn thumbnail(img: &RgbImage) -> Result<Vec<u8>, String> {
    let t = image::DynamicImage::ImageRgb8(img.clone())
        .thumbnail(320, 320)
        .to_rgb8();
    crate::api::encode_jpeg(&t)
}

/// Writes `bytes` to a new private (0600) file.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Whether the file starts like an image vcam can decode (by its magic bytes).
pub fn looks_like_image(header: &[u8]) -> bool {
    matches!(
        image::guess_format(header),
        Ok(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP)
    )
}

/// Whether `ffmpeg` can be run (checked once).
pub fn ffmpeg_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        Command::new("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn video_thumbnail(path: &Path) -> Result<Vec<u8>, String> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=320:-2",
            "-f",
            "image2pipe",
            "-c:v",
            "mjpeg",
        ])
        .arg("pipe:1")
        .output()
        .map_err(|e| format!("running ffmpeg: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.lines().last().unwrap_or("").trim();
        return Err(format!("not a supported image or video file ({err})"));
    }
    Ok(out.stdout)
}

/// Plays an animated background on a thread, publishing the current frame in `latest`.
struct Player {
    latest: Arc<Mutex<Option<Arc<Vec<u8>>>>>,
    playing: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    /// The running ffmpeg (videos), so dropping the player can end it right away.
    child: Arc<Mutex<Option<Child>>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(c) = self.child.lock().unwrap().as_mut() {
            let _ = c.kill();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Player {
    /// `first`: the frame shown until playback starts. Ready as soon as the background is
    /// created, even while paused, so it shows from the first camera frame (the blur would
    /// otherwise stand in while playback starts, e.g. while ffmpeg starts up).
    fn new(first: Option<Arc<Vec<u8>>>, run: impl FnOnce(PlayerCtx) + Send + 'static) -> Self {
        let latest = Arc::new(Mutex::new(first));
        let playing = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let child = Arc::new(Mutex::new(None));
        let ctx = PlayerCtx {
            latest: latest.clone(),
            playing: playing.clone(),
            stop: stop.clone(),
            child: child.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("background".into())
            .spawn(move || run(ctx))
            .ok();
        Self {
            latest,
            playing,
            stop,
            child,
            thread,
        }
    }

    fn animation(frames: Vec<(RgbImage, Duration)>, w: u32, h: u32) -> Self {
        let mut resizer = Resizer::new();
        let first = Arc::new(fit_with(&mut resizer, &frames[0].0, w, h));
        Self::new(Some(first.clone()), move |ctx| {
            let cache_ok = frames.len() * (w * h * 3) as usize <= FIT_CACHE_BYTES;
            let mut cache: Vec<Option<Arc<Vec<u8>>>> = vec![None; frames.len()];
            if cache_ok {
                cache[0] = Some(first);
            }
            let mut i = 0;
            while !ctx.stopped() {
                if !ctx.wait_until_playing() {
                    return;
                }
                let started = Instant::now();
                let (img, delay) = &frames[i];
                let fitted = match &cache[i] {
                    Some(f) => f.clone(),
                    None => {
                        let f = Arc::new(fit_with(&mut resizer, img, w, h));
                        if cache_ok {
                            cache[i] = Some(f.clone());
                        }
                        f
                    }
                };
                ctx.publish(fitted);
                ctx.sleep(delay.saturating_sub(started.elapsed()));
                i = (i + 1) % frames.len();
            }
        })
    }

    fn video(file: Arc<VideoFile>, w: u32, h: u32, fps: u32) -> Self {
        let frame_len = (w * h * 3) as usize;
        let first = video_poster(&file.path, w, h, frame_len)
            .inspect_err(|e| log::warn!("background video: first frame: {e}"))
            .ok()
            .map(Arc::new);
        Self::new(first, move |ctx| {
            let mut failures = 0u32;
            while !ctx.stopped() {
                if !ctx.wait_until_playing() {
                    return;
                }
                let mut child = match spawn_ffmpeg(&file.path, w, h, fps) {
                    Ok(c) => c,
                    Err(e) => {
                        log::error!("background video: {e}");
                        return;
                    }
                };
                let mut stdout = child.stdout.take().expect("piped");
                *ctx.child.lock().unwrap() = Some(child);
                let mut frames = 0u64;
                // Read frames until paused, stopped, or ffmpeg ends.
                while ctx.playing.load(Ordering::Acquire) && !ctx.stopped() {
                    let mut buf = vec![0u8; frame_len];
                    if stdout.read_exact(&mut buf).is_err() {
                        break;
                    }
                    frames += 1;
                    ctx.publish(Arc::new(buf));
                }
                if let Some(mut c) = ctx.child.lock().unwrap().take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                if ctx.playing.load(Ordering::Acquire) && !ctx.stopped() {
                    // ffmpeg ended on its own (it loops forever, so that's an error).
                    failures = if frames == 0 { failures + 1 } else { 0 };
                    if failures >= 3 {
                        log::error!("background video: ffmpeg keeps failing, giving up");
                        return;
                    }
                    ctx.sleep(Duration::from_secs(1));
                }
            }
        })
    }
}

/// State shared between a [`Player`] and its thread.
struct PlayerCtx {
    latest: Arc<Mutex<Option<Arc<Vec<u8>>>>>,
    playing: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

impl PlayerCtx {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Blocks while paused; returns `false` if stopped meanwhile.
    fn wait_until_playing(&self) -> bool {
        while !self.playing.load(Ordering::Acquire) {
            if self.stopped() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.stopped()
    }

    fn publish(&self, frame: Arc<Vec<u8>>) {
        *self.latest.lock().unwrap() = Some(frame);
    }

    /// Sleeps in small steps so a stop request is noticed quickly.
    fn sleep(&self, d: Duration) {
        let end = Instant::now() + d;
        while !self.stopped() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
    }
}

/// ffmpeg filter scaling and cropping to exactly `w x h` ("cover" fit), as RGB24.
fn fit_filter(w: u32, h: u32) -> String {
    format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},format=rgb24")
}

/// The video's first frame as RGB24, fitted to `w x h` (`frame_len` bytes).
fn video_poster(path: &Path, w: u32, h: u32, frame_len: usize) -> Result<Vec<u8>, String> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-an", "-sn", "-frames:v", "1", "-vf"])
        .arg(fit_filter(w, h))
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("running ffmpeg: {e}"))?;
    if !out.status.success() || out.stdout.len() < frame_len {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "ffmpeg failed: {}",
            err.lines().last().unwrap_or("").trim()
        ));
    }
    let mut frame = out.stdout;
    frame.truncate(frame_len);
    Ok(frame)
}

/// Starts ffmpeg decoding `path` in a loop, in real time at `fps`, scaled/cropped to `w x h`,
/// as raw RGB24 frames on stdout.
fn spawn_ffmpeg(path: &Path, w: u32, h: u32, fps: u32) -> Result<Child, String> {
    Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args(["-re", "-stream_loop", "-1", "-i"])
        .arg(path)
        .args(["-an", "-sn", "-vf"])
        .arg(format!("fps={fps},{}", fit_filter(w, h)))
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("starting ffmpeg: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for_frame(bg: &Background) -> Option<Arc<Vec<u8>>> {
        for _ in 0..100 {
            if let Some(f) = bg.frame() {
                return Some(f);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// A 2-frame animated GIF: red then blue, 50 ms each.
    fn gif() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            enc.set_repeat(image::codecs::gif::Repeat::Infinite)
                .unwrap();
            for c in [[255, 0, 0, 255], [0, 0, 255, 255]] {
                let img = image::RgbaImage::from_pixel(8, 6, image::Rgba(c));
                let delay = image::Delay::from_numer_denom_ms(50, 1);
                enc.encode_frame(image::Frame::from_parts(img, 0, 0, delay))
                    .unwrap();
            }
        }
        out
    }

    #[test]
    fn animated_gif_plays_and_pauses() {
        let bg = Background::from_image_bytes(Arc::new(gif()), 16, 12).unwrap();
        assert_eq!(bg.kind, BackgroundKind::Animation);
        // The first frame is ready right away, and stays put until shown.
        let first = bg.frame().expect("a frame while paused");
        assert_eq!(first.len(), 16 * 12 * 3);
        assert!(first[0] > 200 && first[2] < 50, "the first (red) frame");
        std::thread::sleep(Duration::from_millis(150));
        assert!(
            Arc::ptr_eq(&first, &bg.frame().unwrap()),
            "paused until shown"
        );
        bg.set_playing(true);
        // Both colours show up within a few frame delays.
        let mut seen_red = false;
        let mut seen_blue = false;
        for _ in 0..40 {
            let f = bg.frame().unwrap();
            seen_red |= f[0] > 200 && f[2] < 50;
            seen_blue |= f[2] > 200 && f[0] < 50;
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen_red && seen_blue);
    }

    #[test]
    fn single_frame_gif_and_png_are_stills() {
        let mut png = Vec::new();
        RgbImage::from_pixel(4, 4, image::Rgb([1, 2, 3]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let bg = Background::from_image_bytes(Arc::new(png), 8, 8).unwrap();
        assert_eq!(bg.kind, BackgroundKind::Image);
        assert_eq!(bg.frame().unwrap().len(), 8 * 8 * 3);
        assert!(Background::from_image_bytes(Arc::new(b"not an image".to_vec()), 8, 8).is_err());
    }

    #[test]
    fn video_plays_through_ffmpeg() {
        if !ffmpeg_available() {
            eprintln!("skipping: ffmpeg not installed");
            return;
        }
        let dir = crate::persist::testutil::TempDir::new("video");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join("clip.mp4");
        let ok = Command::new("ffmpeg")
            .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("testsrc=size=160x90:rate=10:duration=1")
            .arg(&path)
            .status()
            .unwrap()
            .success();
        assert!(ok, "creating the test clip");
        let file = Arc::new(VideoFile {
            path,
            temporary: false,
        });
        let bg = Background::from_video(file, 64, 48, 10).unwrap();
        assert_eq!(bg.kind, BackgroundKind::Video);
        assert_eq!(&bg.thumbnail_jpeg[..2], &[0xFF, 0xD8]);
        // The first frame is ready right away, before playback starts.
        let poster = bg.frame().expect("a frame while paused");
        assert_eq!(poster.len(), 64 * 48 * 3);
        bg.set_playing(true);
        assert_eq!(wait_for_frame(&bg).expect("a frame").len(), 64 * 48 * 3);

        let bad = dir.0.join("bad.mp4");
        std::fs::write(&bad, b"garbage").unwrap();
        let bad = Arc::new(VideoFile {
            path: bad,
            temporary: false,
        });
        assert!(Background::from_video(bad, 64, 48, 10).is_err());
    }
}
