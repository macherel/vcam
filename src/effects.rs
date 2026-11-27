// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Mask post-processing, background generation, and compositing straight into YUYV.

use std::path::Path;

use anyhow::{Context, Result};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

fn bilinear() -> ResizeOptions {
    ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear))
}

// ---------------------------------------------------------------------------------------------
// Mask
// ---------------------------------------------------------------------------------------------

/// Turns raw per-frame model output into a stable, full-resolution 8-bit alpha mask.
///
/// Pipeline: temporal EMA at model resolution -> bilinear upscale of the (soft) probabilities ->
/// smoothstep contrast curve at full resolution via a lookup table. Applying the curve *after*
/// upscaling keeps edges smooth instead of showing the model's pixel grid as stair steps.
pub struct MaskRefiner {
    /// Weight of the previous mask in the temporal blend (0 = no smoothing).
    smoothing: f32,
    ema: Vec<f32>,
    primed: bool,
    /// Probability (0..255) -> alpha (0..255): below 0.3 fully background, above 0.7 fully person.
    curve: [u8; 256],
    small: Image<'static>,
    full: Image<'static>,
    resizer: Resizer,
}

impl MaskRefiner {
    pub fn new(model_w: u32, model_h: u32, out_w: u32, out_h: u32, smoothing: f32) -> Self {
        let (lo, hi) = (0.3f32, 0.7f32);
        let curve = std::array::from_fn(|i| {
            let t = ((i as f32 / 255.0 - lo) / (hi - lo)).clamp(0.0, 1.0);
            (t * t * (3.0 - 2.0 * t) * 255.0 + 0.5) as u8
        });
        Self {
            smoothing: smoothing.clamp(0.0, 0.95),
            ema: vec![0.0; (model_w * model_h) as usize],
            primed: false,
            curve,
            small: Image::new(model_w, model_h, PixelType::U8),
            full: Image::new(out_w, out_h, PixelType::U8),
            resizer: Resizer::new(),
        }
    }

    /// Feeds a new raw mask and returns the refined mask at output resolution.
    pub fn update(&mut self, raw: &[f32]) -> Result<&[u8]> {
        let k = if self.primed { self.smoothing } else { 0.0 };
        self.primed = true;
        for ((e, &r), out) in self.ema.iter_mut().zip(raw).zip(self.small.buffer_mut()) {
            *e = *e * k + r * (1.0 - k);
            *out = (e.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        self.resizer
            .resize(&self.small, &mut self.full, &bilinear())?;
        for v in self.full.buffer_mut() {
            *v = self.curve[*v as usize];
        }
        Ok(self.full.buffer())
    }
}

// ---------------------------------------------------------------------------------------------
// Background
// ---------------------------------------------------------------------------------------------

pub enum Background {
    Blur(Blur),
    Image(Vec<u8>),
}

impl Background {
    /// Returns the RGB24 background for this frame (computed from `frame` for blur).
    pub fn render<'a>(&'a mut self, frame: &[u8], w: u32, h: u32) -> Result<&'a [u8]> {
        match self {
            Background::Blur(b) => b.render(frame, w, h),
            Background::Image(img) => Ok(img),
        }
    }
}

/// Cheap large-radius blur: downscale 4x, three box-blur passes (≈ Gaussian), upscale.
pub struct Blur {
    radius: usize,
    small: Image<'static>,
    tmp: Vec<u8>,
    full: Image<'static>,
    resizer: Resizer,
}

const BLUR_DOWNSCALE: u32 = 4;

impl Blur {
    pub fn new(w: u32, h: u32, radius: usize) -> Self {
        let (sw, sh) = ((w / BLUR_DOWNSCALE).max(1), (h / BLUR_DOWNSCALE).max(1));
        Self {
            radius: radius.max(1),
            small: Image::new(sw, sh, PixelType::U8x3),
            tmp: vec![0; (sw * sh * 3) as usize],
            full: Image::new(w, h, PixelType::U8x3),
            resizer: Resizer::new(),
        }
    }

    fn render(&mut self, frame: &[u8], w: u32, h: u32) -> Result<&[u8]> {
        let src = ImageRef::new(w, h, frame, PixelType::U8x3)?;
        let down = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Box));
        self.resizer.resize(&src, &mut self.small, &down)?;

        let (sw, sh) = (self.small.width() as usize, self.small.height() as usize);
        let buf = self.small.buffer_mut();
        for _ in 0..3 {
            box_blur_h(buf, &mut self.tmp, sw, sh, self.radius);
            box_blur_v(&self.tmp, buf, sw, sh, self.radius);
        }
        self.resizer
            .resize(&self.small, &mut self.full, &bilinear())?;
        Ok(self.full.buffer())
    }
}

/// Horizontal sliding-window box blur on RGB24 with clamped edges.
fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = &src[y * w * 3..(y + 1) * w * 3];
        let out = &mut dst[y * w * 3..(y + 1) * w * 3];
        let px = |x: isize| -> usize { x.clamp(0, w as isize - 1) as usize * 3 };
        let mut sum = [0u32; 3];
        for i in -(r as isize)..=(r as isize) {
            let p = px(i);
            for c in 0..3 {
                sum[c] += row[p + c] as u32;
            }
        }
        for x in 0..w {
            for c in 0..3 {
                out[x * 3 + c] = (sum[c] as f32 * norm + 0.5) as u8;
            }
            let (add, sub) = (px(x as isize + r as isize + 1), px(x as isize - r as isize));
            for c in 0..3 {
                sum[c] = sum[c] + row[add + c] as u32 - row[sub + c] as u32;
            }
        }
    }
}

/// Vertical sliding-window box blur on RGB24 with clamped edges; processes all columns per row
/// so memory access stays sequential.
fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    let stride = w * 3;
    let row = |y: isize| -> usize { y.clamp(0, h as isize - 1) as usize * stride };
    let mut sum = vec![0u32; stride];
    for i in -(r as isize)..=(r as isize) {
        let o = row(i);
        for (s, &v) in sum.iter_mut().zip(&src[o..o + stride]) {
            *s += v as u32;
        }
    }
    for y in 0..h {
        for (d, &s) in dst[y * stride..(y + 1) * stride].iter_mut().zip(&sum) {
            *d = (s as f32 * norm + 0.5) as u8;
        }
        let (add, sub) = (
            row(y as isize + r as isize + 1),
            row(y as isize - r as isize),
        );
        for ((s, &a), &b) in sum
            .iter_mut()
            .zip(&src[add..add + stride])
            .zip(&src[sub..sub + stride])
        {
            *s = *s + a as u32 - b as u32;
        }
    }
}

/// Loads an image and scales/crops it to exactly `w x h` ("cover" fit), as RGB24.
pub fn load_background_image(path: &Path, w: u32, h: u32) -> Result<Vec<u8>> {
    let img = image::open(path)
        .with_context(|| format!("loading background image {}", path.display()))?
        .to_rgb8();
    let (iw, ih) = img.dimensions();
    let scale = (w as f32 / iw as f32).max(h as f32 / ih as f32);
    let (sw, sh) = (
        ((iw as f32 * scale).ceil() as u32).max(w),
        ((ih as f32 * scale).ceil() as u32).max(h),
    );
    let scaled = image::imageops::resize(&img, sw, sh, image::imageops::FilterType::Lanczos3);
    let cropped = image::imageops::crop_imm(&scaled, (sw - w) / 2, (sh - h) / 2, w, h).to_image();
    Ok(cropped.into_raw())
}

// ---------------------------------------------------------------------------------------------
// Compositing + colour conversion
// ---------------------------------------------------------------------------------------------

/// Blends `fg` over `bg` using `mask` (255 = fg) and writes packed YUYV (BT.601, limited range).
/// With `mask = None` the frame is converted unchanged. Width must be even.
pub fn composite_to_yuyv(fg: &[u8], bg: Option<(&[u8], &[u8])>, out: &mut [u8]) {
    #[inline(always)]
    fn blend(f: u8, b: u8, m: u8) -> i32 {
        let (f, b, m) = (f as u32, b as u32, m as u32);
        ((f * m + b * (255 - m) + 127) / 255) as i32
    }

    let pairs = fg.len() / 6;
    let out = &mut out[..pairs * 4];
    match bg {
        None => {
            for (o, p) in out
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(fg.as_chunks::<6>().0)
            {
                write_yuyv(
                    o,
                    [p[0], p[1], p[2]].map(i32::from),
                    [p[3], p[4], p[5]].map(i32::from),
                );
            }
        }
        Some((bg, mask)) => {
            for (((o, f), b), m) in out
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(fg.as_chunks::<6>().0)
                .zip(bg.as_chunks::<6>().0)
                .zip(mask.as_chunks::<2>().0)
            {
                let p0 = [
                    blend(f[0], b[0], m[0]),
                    blend(f[1], b[1], m[0]),
                    blend(f[2], b[2], m[0]),
                ];
                let p1 = [
                    blend(f[3], b[3], m[1]),
                    blend(f[4], b[4], m[1]),
                    blend(f[5], b[5], m[1]),
                ];
                write_yuyv(o, p0, p1);
            }
        }
    }
}

#[inline(always)]
fn write_yuyv(o: &mut [u8; 4], p0: [i32; 3], p1: [i32; 3]) {
    let y = |[r, g, b]: [i32; 3]| (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
    let (r, g, b) = (
        (p0[0] + p1[0]) >> 1,
        (p0[1] + p1[1]) >> 1,
        (p0[2] + p1[2]) >> 1,
    );
    o[0] = y(p0);
    o[1] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
    o[2] = y(p1);
    o[3] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_reference_colours() {
        let mut out = [0u8; 4];
        composite_to_yuyv(&[255, 255, 255, 255, 255, 255], None, &mut out);
        assert_eq!(out, [235, 128, 235, 128]);
        composite_to_yuyv(&[0, 0, 0, 0, 0, 0], None, &mut out);
        assert_eq!(out, [16, 128, 16, 128]);
    }

    #[test]
    fn mask_selects_fg_or_bg() {
        let fg = [255u8; 6];
        let bg = [0u8; 6];
        let mut out = [0u8; 4];
        composite_to_yuyv(&fg, Some((&bg, &[255, 0])), &mut out);
        assert_eq!((out[0], out[2]), (235, 16));
    }

    #[test]
    fn box_blur_preserves_flat_image() {
        let (w, h) = (7, 5);
        let mut img = vec![100u8; w * h * 3];
        let mut tmp = vec![0u8; w * h * 3];
        box_blur_h(&img, &mut tmp, w, h, 2);
        box_blur_v(&tmp, &mut img, w, h, 2);
        assert!(img.iter().all(|&v| v == 100));
    }
}
