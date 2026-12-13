// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The maneki-neko: a cat with a waving paw, placed in the scene behind the person.
//!
//! The artwork (a built-in SVG or the user's own image, see [`crate::nekos`]) is rendered at the
//! current size into a small cycle of frames (the paw at different angles, or an animation's
//! frames) on a background thread. Per output frame the current sprite is blended into the new background (RGB, before
//! the person is composited over it, so the person passes in front of the cat), or, when there is
//! no segmentation (passthrough), straight into the YUYV output (premultiplied YUV, precomputed
//! per sprite). Either costs a fraction of a millisecond.

use std::f32::consts::TAU;
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, TryRecvError};

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use resvg::tiny_skia;
use resvg::usvg;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::nekos::{self, Art, Library};

/// Frames in one wave cycle, cycle length, and how far the paw swings (toward the face).
const WAVE_FRAMES: usize = 20;
const WAVE_SECONDS: f32 = 1.4;
const WAVE_DEGREES: f32 = 16.0;
/// How often a user image is checked for changes while it's shown.
const RECHECK: Duration = Duration::from_secs(2);

/// Where and how the cat is drawn. Position and size are relative to the output frame, so they
/// survive resolution changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OverlaySettings {
    pub enabled: bool,
    /// Left edge, as a fraction of the frame width (0 = left border).
    #[schema(minimum = 0.0, maximum = 1.0, example = 0.76)]
    pub x: f32,
    /// Top edge, as a fraction of the frame height (0 = top border).
    #[schema(minimum = 0.0, maximum = 1.0, example = 0.62)]
    pub y: f32,
    /// Height, as a fraction of the frame height.
    #[schema(minimum = 0.05, maximum = 1.0, example = 0.34)]
    pub size: f32,
    /// Whether the paw beckons (or, for an animated image, whether the animation plays; off
    /// shows its first frame).
    pub wave: bool,
    /// Which cat: a built-in style or the file name of a user image (see `GET /api/nekos`).
    #[serde(default = "default_style")]
    #[schema(example = "classic")]
    pub style: String,
    /// Whether to switch to another, random, style each time the camera turns on (while the cat
    /// is shown).
    #[serde(default)]
    pub random: bool,
    /// Styles switched off (built-in or the user's): left out of the web UI's menu and never
    /// picked at random. The style shown may still be one of them if set through the API.
    #[serde(default)]
    #[schema(example = json!(["spooky"]))]
    pub disabled: Vec<String>,
}

impl Default for OverlaySettings {
    /// Off, in the bottom-right corner.
    fn default() -> Self {
        Self {
            enabled: false,
            x: 0.76,
            y: 0.62,
            size: 0.34,
            wave: true,
            style: default_style(),
            random: false,
            disabled: Vec::new(),
        }
    }
}

fn default_style() -> String {
    nekos::DEFAULT_STYLE.into()
}

pub const SIZE_RANGE: std::ops::RangeInclusive<f32> = 0.05..=1.0;

/// One rendered frame of the cat, ready to blend into YUYV.
struct Sprite {
    /// Width (even) and height in pixels.
    w: usize,
    h: usize,
    /// Premultiplied RGBA, for drawing into an RGB background.
    rgba: Vec<u8>,
    /// Per pixel: premultiplied luma (with the +16 offset scaled by alpha) and alpha.
    y: Vec<u8>,
    a: Vec<u8>,
    /// Per horizontal pixel pair: premultiplied chroma and the pair's mean alpha.
    u: Vec<u8>,
    v: Vec<u8>,
    a2: Vec<u8>,
    /// How long an animation frame is shown (zero when not an animation).
    delay: Duration,
}

/// What a set of sprites is (or is being) rendered for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SpriteKey {
    style: String,
    /// Height, and the largest width (the frame's).
    h: usize,
    max_w: usize,
    /// When the user image was last changed, to re-render edits.
    modified: Option<SystemTime>,
}

pub struct Overlay {
    library: Library,
    /// The last style checked for changes: its id, modification time, and when it was checked.
    checked: Option<(String, Option<SystemTime>, Instant)>,
    /// The sprites being drawn (one per wave or animation frame; none if the artwork failed to
    /// load), and what they were rendered for.
    sprites: Vec<Sprite>,
    key: Option<SpriteKey>,
    /// A render running on a background thread (at most one at a time).
    pending: Option<(SpriteKey, Receiver<Vec<Sprite>>)>,
    start: Instant,
}

impl Overlay {
    pub fn new(library: Library) -> Self {
        Self {
            library,
            checked: None,
            sprites: Vec::new(),
            key: None,
            pending: None,
            start: Instant::now(),
        }
    }

    /// Draws the cat into a YUYV frame of `w x h` (no-op when disabled).
    ///
    /// Sprites are rendered on a background thread when the style, its file or the size changes
    /// (Neon's glow takes a while); meanwhile the previous sprites keep being drawn, so the video never stalls.
    pub fn draw(&mut self, yuyv: &mut [u8], w: u32, h: u32, s: &OverlaySettings) {
        if let Some((sp, x0, y0)) = self.place(w as usize, h as usize, s) {
            blend(yuyv, w as usize, x0, y0, sp);
        }
    }

    /// Draws the cat into an RGB24 background of `w x h` (no-op when disabled). Used before the
    /// person is composited, so the cat sits behind them.
    pub fn draw_rgb(&mut self, rgb: &mut [u8], w: u32, h: u32, s: &OverlaySettings) {
        if let Some((sp, x0, y0)) = self.place(w as usize, h as usize, s) {
            blend_rgb(rgb, w as usize, x0, y0, sp);
        }
    }

    /// Renders the sprites for a frame of `w x h` ahead of time (in the background), so the cat
    /// shows up right away once frames are drawn again.
    pub fn prepare(&mut self, w: u32, h: u32, s: &OverlaySettings) {
        let _ = self.place(w as usize, h as usize, s);
    }

    /// The current sprite and its top-left corner, if the cat is shown and rendered.
    fn place(
        &mut self,
        w: usize,
        h: usize,
        s: &OverlaySettings,
    ) -> Option<(&Sprite, usize, usize)> {
        if !s.enabled {
            return None;
        }
        let sprite_h = ((s.size.clamp(*SIZE_RANGE.start(), *SIZE_RANGE.end()) * h as f32) as usize)
            .clamp(8, h);
        let wanted = SpriteKey {
            style: s.style.clone(),
            h: sprite_h,
            max_w: w & !1,
            modified: self.modified(&s.style),
        };
        self.update_sprites(wanted);
        if self.sprites.is_empty() {
            return None; // first render still running, or the artwork can't be used
        }
        let n = self.sprites.len();
        let animation: Duration = self.sprites.iter().map(|sp| sp.delay).sum();
        let frame = if !animation.is_zero() && s.wave {
            // An animation plays in a loop, at its own pace (`wave` off: its first frame only).
            let mut t = self.start.elapsed().as_millis() % animation.as_millis().max(1);
            let mut i = 0;
            while i + 1 < n && t >= self.sprites[i].delay.as_millis() {
                t -= self.sprites[i].delay.as_millis();
                i += 1;
            }
            i
        } else if s.wave && n > 1 {
            let t = self.start.elapsed().as_secs_f32() / WAVE_SECONDS;
            ((t.fract() * n as f32) as usize).min(n - 1)
        } else {
            0
        };
        let sp = &self.sprites[frame];
        if sp.w > w || sp.h > h {
            return None; // rendered for a larger frame than the current one
        }
        // Top-left corner, kept inside the frame; x even so pixel pairs line up with YUYV.
        let x0 = ((s.x.clamp(0.0, 1.0) * w as f32) as usize).min(w - sp.w) & !1;
        let y0 = ((s.y.clamp(0.0, 1.0) * h as f32) as usize).min(h - sp.h);
        Some((sp, x0, y0))
    }

    /// A user image's modification time, checked every [`RECHECK`] (not on every frame).
    fn modified(&mut self, style: &str) -> Option<SystemTime> {
        if nekos::builtin_svg(style).is_some() {
            return None;
        }
        match &self.checked {
            Some((id, t, at)) if id == style && at.elapsed() < RECHECK => *t,
            _ => {
                let t = self.library.modified(style);
                self.checked = Some((style.to_string(), t, Instant::now()));
                t
            }
        }
    }

    /// Swaps in finished renders and starts a new one when the wanted sprites differ.
    fn update_sprites(&mut self, wanted: SpriteKey) {
        if let Some((key, rx)) = &self.pending {
            match rx.try_recv() {
                Ok(sprites) => {
                    self.sprites = sprites;
                    self.key = Some(key.clone());
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.pending = None,
            }
        }
        if self.key.as_ref() == Some(&wanted) || self.pending.is_some() {
            // Up to date, or a render is running: when it finishes, the next call starts another
            // one if the wanted sprites changed meanwhile (e.g. during a resize drag).
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let (library, key) = (self.library.clone(), wanted.clone());
        let spawned = std::thread::Builder::new()
            .name("overlay-render".into())
            .spawn(move || {
                let sprites = render(&library, &key).unwrap_or_else(|e| {
                    log::warn!("maneki-neko {:?} can't be shown: {e}", key.style);
                    Vec::new()
                });
                let _ = tx.send(sprites);
            });
        if spawned.is_ok() {
            self.pending = Some((wanted, rx));
        }
    }

    /// Test helper: draws until the sprites for `s` are ready (renders are asynchronous).
    #[cfg(test)]
    fn draw_ready(&mut self, yuyv: &mut [u8], w: u32, h: u32, s: &OverlaySettings) {
        for _ in 0..400 {
            let mut scratch = yuyv.to_vec();
            self.draw(&mut scratch, w, h, s);
            if self.pending.is_none() && self.key.as_ref().is_some_and(|k| k.style == s.style) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.draw(yuyv, w, h, s);
    }
}

/// The sprite size for artwork of `aspect` (width / height) at height `h`, at most `max_w` wide.
fn sprite_size(aspect: f32, h: usize, max_w: usize) -> (usize, usize) {
    let w = (((h as f32 * aspect) as usize).max(2) & !1).min(max_w.max(2));
    // Too wide for the frame: shrink the height to keep the proportions.
    let h = if (h as f32 * aspect) as usize > w {
        ((w as f32 / aspect) as usize).max(1)
    } else {
        h
    };
    (w, h)
}

/// Renders the sprites for `key`: one per wave frame when the artwork has a paw rig, one per frame
/// of an animation, else one.
fn render(library: &Library, key: &SpriteKey) -> Result<Vec<Sprite>, String> {
    let art = library.load(&key.style)?;
    match &art {
        Art::Svg { paw, .. } => {
            let opts = usvg::Options {
                resources_dir: library.dir().map(std::path::Path::to_path_buf),
                ..Default::default()
            };
            let frames = if paw.is_some() { WAVE_FRAMES } else { 1 };
            (0..frames)
                .map(|i| {
                    // Smooth back-and-forth: 0 at rest, WAVE_DEGREES at the bottom of the beckon.
                    let phase = i as f32 / frames as f32;
                    let angle = WAVE_DEGREES * (1.0 - (phase * TAU).cos()) / 2.0;
                    let svg = art.svg_with_paw(angle).expect("an SVG");
                    let tree = usvg::Tree::from_str(&svg, &opts).map_err(|e| e.to_string())?;
                    let size = tree.size();
                    let (w, h) = sprite_size(size.width() / size.height(), key.h, key.max_w);
                    Ok(rasterize(&tree, w, h))
                })
                .collect()
        }
        Art::Raster(img) => {
            let aspect = img.width() as f32 / img.height() as f32;
            let (w, h) = sprite_size(aspect, key.h, key.max_w);
            Ok(vec![raster_sprite(img, w, h)])
        }
        Art::Animated(frames) => {
            let first = &frames[0].0;
            let aspect = first.width() as f32 / first.height() as f32;
            let (w, h) = sprite_size(aspect, key.h, key.max_w);
            Ok(frames
                .iter()
                .map(|(img, delay)| Sprite {
                    delay: *delay,
                    ..raster_sprite(img, w, h)
                })
                .collect())
        }
    }
}

fn rasterize(tree: &usvg::Tree, w: usize, h: usize) -> Sprite {
    let mut pixmap = tiny_skia::Pixmap::new(w as u32, h as u32).expect("non-zero size");
    let size = tree.size();
    let scale = (w as f32 / size.width()).min(h as f32 / size.height());
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    sprite(pixmap.data(), w, h)
}

/// Scales a bitmap to exactly `w x h` (its proportions are already kept by the caller).
fn raster_sprite(img: &image::RgbaImage, w: usize, h: usize) -> Sprite {
    let src = ImageRef::new(img.width(), img.height(), img.as_raw(), PixelType::U8x4)
        .expect("RgbaImage buffer matches its size");
    let mut dst = Image::new(w as u32, h as u32, PixelType::U8x4);
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    Resizer::new()
        .resize(&src, &mut dst, &opts)
        .expect("same pixel type");
    let mut px = dst.into_vec();
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    sprite(&px, w, h)
}

/// Builds a sprite from premultiplied RGBA pixels.
fn sprite(px: &[u8], w: usize, h: usize) -> Sprite {
    // Premultiplied RGBA -> premultiplied BT.601 limited-range YUV (the offsets scale with alpha,
    // so `out = sprite + dst * (1 - alpha)` stays exact).
    let n = w * h;
    let (mut y, mut a) = (vec![0u8; n], vec![0u8; n]);
    let (mut u, mut v, mut a2) = (vec![0u8; n / 2], vec![0u8; n / 2], vec![0u8; n / 2]);
    let luma = |r: i32, g: i32, b: i32, al: i32| {
        (((66 * r + 129 * g + 25 * b + 128) >> 8) + (16 * al + 127) / 255).clamp(0, 255) as u8
    };
    for i in 0..n / 2 {
        let p0 = &px[i * 8..i * 8 + 4];
        let p1 = &px[i * 8 + 4..i * 8 + 8];
        let [r0, g0, b0, al0] = [p0[0], p0[1], p0[2], p0[3]].map(i32::from);
        let [r1, g1, b1, al1] = [p1[0], p1[1], p1[2], p1[3]].map(i32::from);
        y[2 * i] = luma(r0, g0, b0, al0);
        y[2 * i + 1] = luma(r1, g1, b1, al1);
        a[2 * i] = al0 as u8;
        a[2 * i + 1] = al1 as u8;
        let (r, g, b, al) = ((r0 + r1) / 2, (g0 + g1) / 2, (b0 + b1) / 2, (al0 + al1) / 2);
        u[i] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + (128 * al + 127) / 255).clamp(0, 255)
            as u8;
        v[i] =
            (((112 * r - 94 * g - 18 * b + 128) >> 8) + (128 * al + 127) / 255).clamp(0, 255) as u8;
        a2[i] = al as u8;
    }
    Sprite {
        w,
        h,
        rgba: px.to_vec(),
        y,
        a,
        u,
        v,
        a2,
        delay: Duration::ZERO,
    }
}

/// `dst = sprite + dst * (1 - alpha)` over the sprite's rectangle, in RGB24.
fn blend_rgb(rgb: &mut [u8], frame_w: usize, x0: usize, y0: usize, sp: &Sprite) {
    for row in 0..sp.h {
        let line = ((y0 + row) * frame_w + x0) * 3;
        let Some(dst) = rgb.get_mut(line..line + sp.w * 3) else {
            return;
        };
        let src = &sp.rgba[row * sp.w * 4..(row + 1) * sp.w * 4];
        for (d, s) in dst
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0)
        {
            let a = s[3] as u32;
            if a == 0 {
                continue;
            }
            for c in 0..3 {
                d[c] = (s[c] as u32 + (d[c] as u32 * (255 - a) + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// `dst = sprite + dst * (1 - alpha)` over the sprite's rectangle, in YUYV.
fn blend(yuyv: &mut [u8], frame_w: usize, x0: usize, y0: usize, sp: &Sprite) {
    let over = |src: u8, dst: u8, alpha: u8| -> u8 {
        (src as u32 + (dst as u32 * (255 - alpha as u32) + 127) / 255).min(255) as u8
    };
    for row in 0..sp.h {
        let line = (y0 + row) * frame_w * 2 + x0 * 2;
        let Some(dst) = yuyv.get_mut(line..line + sp.w * 2) else {
            return;
        };
        for (pair, d) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let i = row * sp.w + pair * 2;
            let j = row * (sp.w / 2) + pair;
            if sp.a2[j] == 0 && sp.a[i] == 0 && sp.a[i + 1] == 0 {
                continue; // fully transparent pair
            }
            d[0] = over(sp.y[i], d[0], sp.a[i]);
            d[1] = over(sp.u[j], d[1], sp.a2[j]);
            d[2] = over(sp.y[i + 1], d[2], sp.a[i + 1]);
            d[3] = over(sp.v[j], d[3], sp.a2[j]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey_frame(w: usize, h: usize) -> Vec<u8> {
        [128u8, 128, 128, 128].repeat(w * h / 2)
    }

    #[test]
    fn draws_only_when_enabled_and_inside_the_frame() {
        let (w, h) = (320, 180);
        let mut overlay = Overlay::new(Library::new(None));
        let mut frame = grey_frame(w, h);
        let off = OverlaySettings::default();
        overlay.draw(&mut frame, w as u32, h as u32, &off);
        assert_eq!(frame, grey_frame(w, h), "disabled: untouched");

        let on = OverlaySettings {
            enabled: true,
            x: 0.9, // too far right: clamped so the cat stays inside
            ..off
        };
        overlay.draw_ready(&mut frame, w as u32, h as u32, &on);
        assert_ne!(frame, grey_frame(w, h));
        // Top-left corner area is far from the cat: untouched.
        assert!(frame[..40].iter().all(|&b| b == 128));
        // The cat's white face shows up as bright luma somewhere in the bottom-right quarter.
        let bright = (h / 2..h).any(|row| {
            (w / 2..w)
                .step_by(2)
                .any(|x| frame[(row * w + x) * 2] > 200)
        });
        assert!(bright);
    }

    fn key(style: &str, h: usize) -> SpriteKey {
        SpriteKey {
            style: style.into(),
            h,
            max_w: 1000,
            modified: None,
        }
    }

    #[test]
    fn every_builtin_style_renders_and_waves() {
        let lib = Library::new(None);
        for style in lib.list().styles {
            let sprites = render(&lib, &key(&style.id, 100)).unwrap();
            assert_eq!(sprites.len(), WAVE_FRAMES, "{}", style.id);
            let (rest, mid) = (&sprites[0], &sprites[WAVE_FRAMES / 2]);
            assert_eq!((rest.w, rest.h), (92, 100));
            assert!(
                rest.a.iter().any(|&a| a > 0),
                "{} draws something",
                style.id
            );
            // Colours, not just alpha: an opaque style (the ukiyo-e print) has a fixed alpha.
            assert_ne!(rest.rgba, mid.rgba, "{}: the paw moves", style.id);
        }
    }

    #[test]
    fn user_images_render_with_their_proportions() {
        let dir = crate::persist::testutil::TempDir::new("overlay-nekos");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("wide.png"), crate::nekos::tests::png(40, 20)).unwrap();
        std::fs::write(dir.0.join("rig.svg"), crate::nekos::tests::RIGGED).unwrap();
        let lib = Library::new(Some(dir.0.clone()));

        let png = render(&lib, &key("wide.png", 50)).unwrap();
        assert_eq!(png.len(), 1, "a bitmap doesn't wave");
        assert_eq!((png[0].w, png[0].h), (100, 50));
        // Opaque blue: full alpha, blue premultiplied as is.
        assert!(png[0].a.iter().all(|&a| a == 255));
        assert!(
            png[0]
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[2] > 250 && p[0] < 5)
        );

        let svg = render(&lib, &key("rig.svg", 50)).unwrap();
        assert_eq!(svg.len(), WAVE_FRAMES, "an SVG with the paw rig waves");
        assert_eq!((svg[0].w, svg[0].h), (100, 50));
        assert_ne!(svg[0].a, svg[WAVE_FRAMES / 2].a);

        // Wider than the frame: the height shrinks to keep the proportions.
        let narrow = SpriteKey {
            max_w: 60,
            ..key("wide.png", 50)
        };
        let s = &render(&lib, &narrow).unwrap()[0];
        assert_eq!((s.w, s.h), (60, 30));

        std::fs::write(dir.0.join("dance.gif"), crate::nekos::tests::gif(20, 10)).unwrap();
        let gif = render(&lib, &key("dance.gif", 50)).unwrap();
        assert_eq!(gif.len(), 2, "one sprite per animation frame");
        assert_eq!((gif[0].w, gif[0].h), (100, 50));
        assert_eq!(
            gif.iter().map(|g| g.delay.as_millis()).collect::<Vec<_>>(),
            [50, 200]
        );
        assert_ne!(gif[0].rgba, gif[1].rgba);

        assert!(render(&lib, &key("missing.png", 50)).is_err());
    }

    #[test]
    fn animations_play_at_their_own_pace() {
        let dir = crate::persist::testutil::TempDir::new("overlay-gif");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("dance.gif"), crate::nekos::tests::gif(20, 10)).unwrap();
        let mut o = Overlay::new(Library::new(Some(dir.0.clone())));
        let (w, h) = (320, 180);
        let s = OverlaySettings {
            enabled: true,
            wave: true,
            style: "dance.gif".into(),
            ..OverlaySettings::default()
        };
        let mut frame = grey_frame(w, h);
        o.draw_ready(&mut frame, w as u32, h as u32, &s);
        let at = |o: &mut Overlay, ms: u64| {
            o.start = Instant::now() - Duration::from_millis(ms);
            let (sp, _, _) = o.place(w, h, &s).unwrap();
            sp.delay.as_millis()
        };
        // 50 ms red, then 200 ms green, in a 250 ms loop.
        assert_eq!(at(&mut o, 10), 50);
        assert_eq!(at(&mut o, 100), 200);
        assert_eq!(at(&mut o, 260), 50);
        assert_eq!(at(&mut o, 490), 200);
        // Not "waving": the first frame only.
        let still = OverlaySettings {
            wave: false,
            ..s.clone()
        };
        o.start = Instant::now() - Duration::from_millis(100);
        assert_eq!(o.place(w, h, &still).unwrap().0.delay.as_millis(), 50);
    }

    #[test]
    fn a_changed_user_image_is_rendered_again() {
        let dir = crate::persist::testutil::TempDir::new("overlay-edit");
        std::fs::create_dir_all(&dir.0).unwrap();
        let file = dir.0.join("cat.png");
        std::fs::write(&file, crate::nekos::tests::png(20, 20)).unwrap();
        let mut o = Overlay::new(Library::new(Some(dir.0.clone())));
        let (w, h) = (320, 180);
        let s = OverlaySettings {
            enabled: true,
            style: "cat.png".into(),
            ..OverlaySettings::default()
        };
        let mut frame = grey_frame(w, h);
        o.draw_ready(&mut frame, w as u32, h as u32, &s);
        let first = o.key.clone().unwrap();
        assert!(first.modified.is_some());
        // A different picture, with a later modification time.
        std::fs::write(&file, crate::nekos::tests::png(40, 20)).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(later)
            .unwrap();
        o.checked = None; // skip the RECHECK wait
        o.draw_ready(&mut frame, w as u32, h as u32, &s);
        let second = o.key.clone().unwrap();
        assert_eq!(second.modified, Some(later));
        assert_eq!(o.sprites[0].w, 2 * o.sprites[0].h, "the new, wider picture");
    }

    #[test]
    fn draws_into_an_rgb_background() {
        let (w, h) = (320, 180);
        let mut o = Overlay::new(Library::new(None));
        let s = OverlaySettings {
            enabled: true,
            wave: false,
            ..OverlaySettings::default()
        };
        let blank = vec![0u8; w * h * 3];
        let mut rgb = blank.clone();
        for _ in 0..400 {
            rgb.copy_from_slice(&blank);
            o.draw_rgb(&mut rgb, w as u32, h as u32, &s);
            if rgb != blank {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_ne!(rgb, blank, "the cat appears");
        assert!(
            rgb[..w * 3 * 20].iter().all(|&v| v == 0),
            "top rows untouched"
        );
        // The white face: some near-white pixel in the bottom-right quarter.
        let white = (h / 2..h)
            .any(|y| (w / 2..w).any(|x| rgb[(y * w + x) * 3..][..3].iter().all(|&c| c > 230)));
        assert!(white);
    }

    #[test]
    fn switching_style_rerenders() {
        let (w, h) = (320, 180);
        let mut o = Overlay::new(Library::new(None));
        let classic = OverlaySettings {
            enabled: true,
            wave: false,
            ..OverlaySettings::default()
        };
        let mut a = grey_frame(w, h);
        o.draw_ready(&mut a, w as u32, h as u32, &classic);
        let mut b = grey_frame(w, h);
        let kuro = OverlaySettings {
            style: "kuro".into(),
            ..classic
        };
        o.draw_ready(&mut b, w as u32, h as u32, &kuro);
        assert_ne!(a, b, "a black cat looks different from a white one");
    }
}
