// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Mask post-processing, background generation, and compositing straight into YUYV.

use anyhow::Result;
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
    /// Probability (0..255) -> alpha (0..255).
    curve: [u8; 256],
    small: Image<'static>,
    full: Image<'static>,
    resizer: Resizer,
}

impl MaskRefiner {
    /// `(lo, hi)`: input values below `lo` become 0, above `hi` become 1, smoothstep between.
    /// Use `(0.3, 0.7)` for probability maps; for real alpha mattes pass `None` to keep the
    /// matte as is.
    pub fn new(
        model_w: u32,
        model_h: u32,
        out_w: u32,
        out_h: u32,
        smoothing: f32,
        curve: Option<(f32, f32)>,
    ) -> Self {
        let curve = std::array::from_fn(|i| match curve {
            None => i as u8,
            Some((lo, hi)) => {
                let t = ((i as f32 / 255.0 - lo) / (hi - lo)).clamp(0.0, 1.0);
                (t * t * (3.0 - 2.0 * t) * 255.0 + 0.5) as u8
            }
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

    /// Changes the temporal smoothing (see [`MaskRefiner::new`]).
    pub fn set_smoothing(&mut self, smoothing: f32) {
        self.smoothing = smoothing.clamp(0.0, 0.95);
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

/// Background blur that keeps the person out of it (no halo).
///
/// A plain blur smears the person's colours into the background around them. Instead, each
/// background pixel is a *weighted* average where person pixels have weight 0 (normalized
/// convolution): blur `rgb * weight` and `weight`, then divide. Near the silhouette this fills in
/// with surrounding background colours, so when the soft mask edge blends person and background,
/// there is no dark/bright fringe. The person region is dilated a little for the weights, to
/// cover pixels the model misses at hair edges.
///
/// Everything runs at 1/4 resolution: three box-blur passes (≈ Gaussian), then a bilinear upscale.
pub struct Blur {
    radius: usize,
    small: Image<'static>,
    small_mask: Image<'static>,
    dilated: Vec<u8>,
    /// Premultiplied RGB + weight, 4 interleaved f32 channels.
    acc: Vec<f32>,
    tmp: Vec<f32>,
    out: Image<'static>,
    full: Image<'static>,
    resizer: Resizer,
}

const BLUR_DOWNSCALE: u32 = 4;
/// Dilation of the person region used for weights, in 1/4-resolution pixels.
const PERSON_DILATE: usize = 2;

impl Blur {
    /// Changes the blur strength (box radius in 1/4-resolution pixels).
    pub fn set_radius(&mut self, radius: usize) {
        self.radius = radius.max(1);
    }

    pub fn new(w: u32, h: u32, radius: usize) -> Self {
        let (sw, sh) = ((w / BLUR_DOWNSCALE).max(1), (h / BLUR_DOWNSCALE).max(1));
        let n = (sw * sh) as usize;
        Self {
            radius: radius.max(1),
            small: Image::new(sw, sh, PixelType::U8x3),
            small_mask: Image::new(sw, sh, PixelType::U8),
            dilated: vec![0; n],
            acc: vec![0.0; n * 4],
            tmp: vec![0.0; n * 4],
            out: Image::new(sw, sh, PixelType::U8x3),
            full: Image::new(w, h, PixelType::U8x3),
            resizer: Resizer::new(),
        }
    }

    /// Returns the blurred real background (RGB24, full resolution), with the person removed.
    pub fn render(&mut self, frame: &[u8], mask: &[u8], w: u32, h: u32) -> Result<&[u8]> {
        let down = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Box));
        let src = ImageRef::new(w, h, frame, PixelType::U8x3)?;
        self.resizer.resize(&src, &mut self.small, &down)?;
        let src_mask = ImageRef::new(w, h, mask, PixelType::U8)?;
        self.resizer
            .resize(&src_mask, &mut self.small_mask, &down)?;

        let (sw, sh) = (self.small.width() as usize, self.small.height() as usize);
        max_filter(
            self.small_mask.buffer(),
            &mut self.dilated,
            sw,
            sh,
            PERSON_DILATE,
        );

        // Weight: 1 for clear background, falling to 0 once a pixel is >= 25% person.
        for ((a, px), &m) in self
            .acc
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.small.buffer().as_chunks::<3>().0)
            .zip(&self.dilated)
        {
            let wgt = (1.0 - m as f32 * (1.0 / 64.0)).max(0.0);
            *a = [
                px[0] as f32 * wgt,
                px[1] as f32 * wgt,
                px[2] as f32 * wgt,
                wgt,
            ];
        }
        for _ in 0..3 {
            box_blur_h::<4>(&self.acc, &mut self.tmp, sw, sh, self.radius);
            box_blur_v::<4>(&self.tmp, &mut self.acc, sw, sh, self.radius);
        }
        // Normalize. Pixels with no background nearby are deep inside the person, where the
        // mask hides the background anyway, so the original pixel is a fine fallback.
        for ((o, a), px) in self
            .out
            .buffer_mut()
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(self.acc.as_chunks::<4>().0)
            .zip(self.small.buffer().as_chunks::<3>().0)
        {
            *o = if a[3] > 1e-3 {
                let inv = 1.0 / a[3];
                [a[0], a[1], a[2]].map(|c| (c * inv + 0.5).min(255.0) as u8)
            } else {
                *px
            };
        }
        self.resizer
            .resize(&self.out, &mut self.full, &bilinear())?;
        Ok(self.full.buffer())
    }
}

/// Separable max filter (grayscale dilation) with clamped edges.
fn max_filter(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let mut tmp = vec![0u8; src.len()];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        for x in 0..w {
            let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
            tmp[y * w + x] = row[a..=b].iter().copied().max().unwrap_or(0);
        }
    }
    for y in 0..h {
        let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
        for x in 0..w {
            dst[y * w + x] = (a..=b).map(|yy| tmp[yy * w + x]).max().unwrap_or(0);
        }
    }
}

/// Horizontal sliding-window box blur on `N` interleaved f32 channels, clamped edges.
fn box_blur_h<const N: usize>(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    let px = |x: isize| -> usize { x.clamp(0, w as isize - 1) as usize * N };
    for y in 0..h {
        let row = &src[y * w * N..(y + 1) * w * N];
        let out = &mut dst[y * w * N..(y + 1) * w * N];
        let mut sum = [0f32; N];
        for i in -(r as isize)..=(r as isize) {
            let p = px(i);
            for c in 0..N {
                sum[c] += row[p + c];
            }
        }
        for x in 0..w {
            for c in 0..N {
                out[x * N + c] = sum[c] * norm;
            }
            let (add, sub) = (px(x as isize + r as isize + 1), px(x as isize - r as isize));
            for c in 0..N {
                sum[c] += row[add + c] - row[sub + c];
            }
        }
    }
}

/// Vertical sliding-window box blur on `N` interleaved f32 channels, clamped edges; processes
/// whole rows so memory access stays sequential.
fn box_blur_v<const N: usize>(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    let stride = w * N;
    let row = |y: isize| -> usize { y.clamp(0, h as isize - 1) as usize * stride };
    let mut sum = vec![0f32; stride];
    for i in -(r as isize)..=(r as isize) {
        let o = row(i);
        for (s, &v) in sum.iter_mut().zip(&src[o..o + stride]) {
            *s += v;
        }
    }
    for y in 0..h {
        for (d, &s) in dst[y * stride..(y + 1) * stride].iter_mut().zip(&sum) {
            *d = s * norm;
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
            *s += a - b;
        }
    }
}

/// Loads an image and scales/crops it to exactly `w x h` ("cover" fit), as RGB24.
/// Scales and crops an image to exactly `w x h` ("cover" fit), as RGB24.
pub fn fit_background(img: &image::DynamicImage, w: u32, h: u32) -> Vec<u8> {
    let img = img.to_rgb8();
    let (iw, ih) = img.dimensions();
    let scale = (w as f32 / iw as f32).max(h as f32 / ih as f32);
    let (sw, sh) = (
        ((iw as f32 * scale).ceil() as u32).max(w),
        ((ih as f32 * scale).ceil() as u32).max(h),
    );
    let scaled = image::imageops::resize(&img, sw, sh, image::imageops::FilterType::Lanczos3);
    let cropped = image::imageops::crop_imm(&scaled, (sw - w) / 2, (sh - h) / 2, w, h).to_image();
    cropped.into_raw()
}

// ---------------------------------------------------------------------------------------------
// Compositing + colour conversion
// ---------------------------------------------------------------------------------------------

/// What to blend the camera frame over.
pub struct Layers<'a> {
    /// New RGB24 background, full resolution.
    pub bg: &'a [u8],
    /// Person alpha, 255 = person.
    pub mask: &'a [u8],
    /// Estimate of the *real* background behind the person (see [`Blur`]). Where the mask is
    /// partial, the camera pixel is a mix of person and real background; with this estimate the
    /// real background's share is swapped for the new background, keeping the sharp camera
    /// pixel without a fringe of the old background. `None`: plain alpha blending.
    pub real_bg: Option<&'a [u8]>,
}

/// Composites one channel of one pixel. `i` camera, `n` new background, `e` estimated real
/// background, `a` alpha (255 = person).
///
/// The camera sees `i = a*F + (1-a)*B` (person colour F, real background B). We want
/// `a*F + (1-a)*N = i + (1-a)*(N - B)`. B is only known approximately: right at the outer edge
/// (small alpha) the pixel is mostly background, so `i` itself is the best estimate; further in,
/// the background is hidden and the smooth estimate `e` is used: `B ~ i + a*(e - i)`.
#[inline(always)]
fn matte(i: u8, n: u8, e: u8, a: u8) -> i32 {
    let (i, n, e, a) = (i as i32, n as i32, e as i32, a as i32);
    let b = i + a * (e - i) / 255;
    (i + (255 - a) * (n - b) / 255).clamp(0, 255)
}

/// Plain alpha blend of one channel.
#[inline(always)]
fn blend(f: u8, b: u8, a: u8) -> i32 {
    let (f, b, a) = (f as u32, b as u32, a as u32);
    ((f * a + b * (255 - a) + 127) / 255) as i32
}

/// Blends `fg` over the background layers and writes packed YUYV (BT.601, limited range).
/// With `layers = None` the frame is converted unchanged. Width must be even.
pub fn composite_to_yuyv(fg: &[u8], layers: Option<&Layers<'_>>, out: &mut [u8]) {
    #[inline(always)]
    fn px(f: &[u8; 6], n: &[u8; 6], e: Option<&[u8; 6]>, a: u8, o: usize) -> [i32; 3] {
        match (a, e) {
            (255, _) => [f[o], f[o + 1], f[o + 2]].map(i32::from),
            (0, _) => [n[o], n[o + 1], n[o + 2]].map(i32::from),
            (_, Some(e)) => std::array::from_fn(|c| matte(f[o + c], n[o + c], e[o + c], a)),
            (_, None) => std::array::from_fn(|c| blend(f[o + c], n[o + c], a)),
        }
    }

    let pairs = fg.len() / 6;
    let out = &mut out[..pairs * 4];
    let fg6 = fg.as_chunks::<6>().0;
    let Some(l) = layers else {
        for (o, p) in out.as_chunks_mut::<4>().0.iter_mut().zip(fg6) {
            write_yuyv(
                o,
                [p[0], p[1], p[2]].map(i32::from),
                [p[3], p[4], p[5]].map(i32::from),
            );
        }
        return;
    };
    let bg6 = l.bg.as_chunks::<6>().0;
    let est6 = l.real_bg.map(|e| e.as_chunks::<6>().0);
    for (k, ((o, f), m)) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(fg6)
        .zip(l.mask.as_chunks::<2>().0)
        .enumerate()
    {
        let (n, e) = (&bg6[k], est6.map(|e| &e[k]));
        write_yuyv(o, px(f, n, e, m[0], 0), px(f, n, e, m[1], 3));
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
        let layers = Layers {
            bg: &bg,
            mask: &[255, 0],
            real_bg: None,
        };
        composite_to_yuyv(&fg, Some(&layers), &mut out);
        assert_eq!((out[0], out[2]), (235, 16));
    }

    #[test]
    fn blur_ignores_person_pixels() {
        // Left half background (grey 100), right half person (black). The blurred background
        // next to the person must stay grey instead of darkening (the halo).
        let (w, h) = (64u32, 16u32);
        let mut frame = vec![100u8; (w * h * 3) as usize];
        let mut mask = vec![0u8; (w * h) as usize];
        for y in 0..h as usize {
            for x in w as usize / 2..w as usize {
                frame[(y * w as usize + x) * 3..][..3].fill(0);
                mask[y * w as usize + x] = 255;
            }
        }
        let mut blur = Blur::new(w, h, 3);
        let bg = blur.render(&frame, &mask, w, h).unwrap();
        let y = h as usize / 2;
        for x in 0..w as usize / 2 {
            let v = bg[(y * w as usize + x) * 3];
            assert!((97..=103).contains(&v), "x={x}: {v}");
        }
    }

    #[test]
    fn matte_endpoints_and_background_swap() {
        // Transparent: new background. Opaque: camera pixel.
        assert_eq!(matte(90, 200, 30, 0), 200);
        assert_eq!(matte(90, 200, 30, 255), 90);
        // Partial over a background that matches the estimate: swapping in a brighter new
        // background brightens the pixel, and a darker one darkens it (no old-background fringe).
        let i = 100; // camera: half person, half real background ~ estimate 60
        assert!(matte(i, 255, 60, 128) > i as i32);
        assert!(matte(i, 0, 60, 128) < i as i32);
        // New background equal to the estimate: stays close to the camera pixel (the estimate
        // is trusted only partly at alpha 0.5, hence not exact).
        assert!((matte(i, 60, 60, 128) - i as i32).abs() <= 10);
    }

    #[test]
    fn box_blur_preserves_flat_image() {
        let (w, h) = (7, 5);
        let mut img = vec![100f32; w * h * 4];
        let mut tmp = vec![0f32; w * h * 4];
        box_blur_h::<4>(&img, &mut tmp, w, h, 2);
        box_blur_v::<4>(&tmp, &mut img, w, h, 2);
        assert!(img.iter().all(|&v| (v - 100.0).abs() < 1e-3));
    }
}
