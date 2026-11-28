// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The maneki-neko: an original SVG cat with a waving paw, placed in the scene behind the person.
//!
//! The SVG is rendered with resvg at the current size into a small cycle of frames (the paw at
//! different angles). Per output frame the current sprite is blended into the new background
//! (RGB, before the person is composited over it, so the person passes in front of the cat), or,
//! when there is no segmentation (passthrough), straight into the YUYV output (premultiplied YUV,
//! precomputed per sprite). Either costs a fraction of a millisecond.

use std::f32::consts::TAU;
use std::time::Instant;

use crossbeam_channel::{Receiver, TryRecvError};

use resvg::tiny_skia;
use resvg::usvg;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Look of the cat. All styles are original artwork in `web/nekos/`, drawn on the same 230 x 250
/// canvas with the same paw rig, and are also served to the web UI at `/nekos/<style>.svg`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum NekoStyle {
    /// White calico with a red collar and a gold koban.
    #[default]
    Classic,
    /// Black cat with gold linework (wards off bad luck).
    Kuro,
    /// All gold (wealth).
    Kin,
    /// Pastel pink with a cherry blossom.
    Sakura,
    /// Round kawaii cat with big sparkly eyes.
    Chibi,
    /// Glowing neon outlines.
    Neon,
}

impl NekoStyle {
    pub const ALL: [NekoStyle; 6] = [
        NekoStyle::Classic,
        NekoStyle::Kuro,
        NekoStyle::Kin,
        NekoStyle::Sakura,
        NekoStyle::Chibi,
        NekoStyle::Neon,
    ];

    pub fn name(self) -> &'static str {
        match self {
            NekoStyle::Classic => "classic",
            NekoStyle::Kuro => "kuro",
            NekoStyle::Kin => "kin",
            NekoStyle::Sakura => "sakura",
            NekoStyle::Chibi => "chibi",
            NekoStyle::Neon => "neon",
        }
    }

    pub fn svg(self) -> &'static str {
        match self {
            NekoStyle::Classic => include_str!("../web/nekos/classic.svg"),
            NekoStyle::Kuro => include_str!("../web/nekos/kuro.svg"),
            NekoStyle::Kin => include_str!("../web/nekos/kin.svg"),
            NekoStyle::Sakura => include_str!("../web/nekos/sakura.svg"),
            NekoStyle::Chibi => include_str!("../web/nekos/chibi.svg"),
            NekoStyle::Neon => include_str!("../web/nekos/neon.svg"),
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// Width / height of the artwork (every style's viewBox is 230 x 250).
pub const ASPECT: f32 = 230.0 / 250.0;
/// The raised paw's transform in the SVG, replaced to animate it.
const PAW_REST: &str = r#"id="paw" transform="rotate(0 70 168)""#;
/// Frames in one wave cycle, cycle length, and how far the paw swings (toward the face).
const WAVE_FRAMES: usize = 20;
const WAVE_SECONDS: f32 = 1.4;
const WAVE_DEGREES: f32 = 16.0;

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
    /// Whether the paw beckons.
    pub wave: bool,
    /// Which cat.
    #[serde(default)]
    pub style: NekoStyle,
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
            style: NekoStyle::Classic,
        }
    }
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
}

/// What a set of sprites is (or is being) rendered for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct SpriteKey {
    style: NekoStyle,
    w: usize,
    h: usize,
}

pub struct Overlay {
    /// The sprites being drawn, and what they were rendered for.
    sprites: Vec<Sprite>,
    key: Option<SpriteKey>,
    /// A render running on a background thread (at most one at a time).
    pending: Option<(SpriteKey, Receiver<Vec<Sprite>>)>,
    start: Instant,
}

impl Overlay {
    pub fn new() -> Self {
        Self {
            sprites: Vec::new(),
            key: None,
            pending: None,
            start: Instant::now(),
        }
    }

    /// Draws the cat into a YUYV frame of `w x h` (no-op when disabled).
    ///
    /// Sprites are rendered on a background thread when the style or size changes (Neon's glow
    /// takes a while); meanwhile the previous sprites keep being drawn, so the video never stalls.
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
        let sprite_w = (((sprite_h as f32 * ASPECT) as usize).max(2) & !1).min(w & !1);
        let wanted = SpriteKey {
            style: s.style,
            w: sprite_w,
            h: sprite_h,
        };
        self.update_sprites(wanted);
        if self.sprites.is_empty() {
            return None; // first render still running
        }
        let frame = if s.wave {
            let t = self.start.elapsed().as_secs_f32() / WAVE_SECONDS;
            ((t.fract() * WAVE_FRAMES as f32) as usize).min(WAVE_FRAMES - 1)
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

    /// Swaps in finished renders and starts a new one when the wanted sprites differ.
    fn update_sprites(&mut self, wanted: SpriteKey) {
        if let Some((key, rx)) = &self.pending {
            match rx.try_recv() {
                Ok(sprites) => {
                    self.sprites = sprites;
                    self.key = Some(*key);
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.pending = None,
            }
        }
        let in_progress = self.pending.as_ref().map(|(k, _)| *k);
        if self.key == Some(wanted) || in_progress.is_some() {
            // Up to date, or a render is running: when it finishes, the next call starts another
            // one if the wanted sprites changed meanwhile (e.g. during a resize drag).
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let spawned = std::thread::Builder::new()
            .name("overlay-render".into())
            .spawn(move || {
                let sprites = wave_trees(wanted.style)
                    .iter()
                    .map(|tree| rasterize(tree, wanted.w, wanted.h))
                    .collect();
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
            if self.pending.is_none() && self.key.is_some_and(|k| k.style == s.style) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.draw(yuyv, w, h, s);
    }
}

/// Parses a style's artwork once per wave frame, with the paw rotated for that frame.
fn wave_trees(style: NekoStyle) -> Vec<usvg::Tree> {
    let opts = usvg::Options::default();
    (0..WAVE_FRAMES)
        .map(|i| {
            // Smooth back-and-forth: 0 at rest, WAVE_DEGREES at the bottom of the beckon.
            let phase = i as f32 / WAVE_FRAMES as f32;
            let angle = WAVE_DEGREES * (1.0 - (phase * TAU).cos()) / 2.0;
            let svg = style.svg().replace(
                PAW_REST,
                &format!(r#"id="paw" transform="rotate({angle:.2} 70 168)""#),
            );
            usvg::Tree::from_str(&svg, &opts).expect("the built-in SVGs are valid")
        })
        .collect()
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
    // Premultiplied RGBA -> premultiplied BT.601 limited-range YUV (the offsets scale with alpha,
    // so `out = sprite + dst * (1 - alpha)` stays exact).
    let px = pixmap.data();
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
        let mut overlay = Overlay::new();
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

    #[test]
    fn every_style_parses_and_waves() {
        for style in NekoStyle::ALL {
            assert!(
                style.svg().contains(PAW_REST),
                "{style:?} lacks the paw rig"
            );
            let trees = wave_trees(style);
            let rest = rasterize(&trees[0], 92, 100);
            let mid = rasterize(&trees[WAVE_FRAMES / 2], 92, 100);
            assert!(rest.a.iter().any(|&a| a > 0), "{style:?} draws something");
            assert_ne!(rest.a, mid.a, "{style:?}: the paw moves");
            assert_eq!(NekoStyle::from_name(style.name()), Some(style));
        }
    }

    #[test]
    fn draws_into_an_rgb_background() {
        let (w, h) = (320, 180);
        let mut o = Overlay::new();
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
        let mut o = Overlay::new();
        let classic = OverlaySettings {
            enabled: true,
            wave: false,
            ..OverlaySettings::default()
        };
        let mut a = grey_frame(w, h);
        o.draw_ready(&mut a, w as u32, h as u32, &classic);
        let mut b = grey_frame(w, h);
        let kuro = OverlaySettings {
            style: NekoStyle::Kuro,
            ..classic
        };
        o.draw_ready(&mut b, w as u32, h as u32, &kuro);
        assert_ne!(a, b, "a black cat looks different from a white one");
    }
}
