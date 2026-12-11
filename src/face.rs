// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Face detection with MediaPipe BlazeFace (short range), and tracking of the faces found.
//!
//! The model (`models/blaze_face_short_range.onnx`) takes a 128x128 RGB image in `-1..1` and
//! scores 896 fixed anchors. Each anchor that fires gives a face box and six keypoints: both eyes,
//! the nose tip, the mouth and both ear tragions. Overlapping detections are merged (weighted by
//! score, as MediaPipe does), then [`Tracker`] follows each face from frame to frame and smooths
//! its position with a One Euro filter, so decorations hold still when the face does but follow
//! it without lag when it moves.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::{TensorRef, ValueType};

/// Model input size (square).
const SIZE: usize = 128;
/// Detections under this score are dropped.
const MIN_SCORE: f32 = 0.5;
/// Detections overlapping more than this (intersection over union) are the same face.
const MERGE_IOU: f32 = 0.3;
/// The second pass looks at a square this many times the face's size, around it.
const REFINE_ZOOM: f32 = 2.2;
/// At most this many faces are tracked (the largest win).
pub const MAX_FACES: usize = 4;

/// A face found in one frame, in pixels of that frame.
#[derive(Clone, Copy, Debug)]
pub struct Detection {
    pub score: f32,
    /// Box center and size.
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
    /// The eye on the left of the picture (the person's right eye), and the other one.
    pub eye_left: [f32; 2],
    pub eye_right: [f32; 2],
    /// All six keypoints as the model gives them: the person's right eye, left eye, nose tip,
    /// mouth, right ear, left ear.
    pub points: [[f32; 2]; 6],
}

pub struct Detector {
    session: Session,
    /// Whether the model takes `[1, 3, H, W]` (else `[1, H, W, 3]`).
    nchw: bool,
    /// Anchor centers, normalized to the model input.
    anchors: Vec<[f32; 2]>,
    resizer: Resizer,
    input: Vec<f32>,
}

impl Detector {
    pub fn new(env: &Environment, model: &Path) -> Result<Self> {
        let session = Session::builder(env)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| anyhow!("{e}"))?
            // Tiny model: one thread is fastest, and leaves the others to segmentation.
            .with_intra_threads(1)
            .map_err(|e| anyhow!("{e}"))?
            .with_intra_op_spinning(false)
            .map_err(|e| anyhow!("{e}"))?
            .commit_from_file(model)
            .with_context(|| format!("loading face model {}", model.display()))?;
        let input = session
            .inputs()
            .first()
            .ok_or_else(|| anyhow!("face model has no input"))?;
        let ValueType::Tensor { shape, .. } = input.dtype() else {
            bail!("face model input is not a tensor");
        };
        let dims: Vec<i64> = shape.iter().copied().collect();
        let nchw = match dims[..] {
            [_, 3, 128, 128] => true,
            [_, 128, 128, 3] => false,
            _ => bail!("unexpected face model input shape {dims:?}, want 128x128 RGB"),
        };
        let anchors = anchors();
        log::info!("face model: {}", model.display());
        Ok(Self {
            session,
            nchw,
            anchors,
            resizer: Resizer::new(),
            input: vec![-1.0; SIZE * SIZE * 3],
        })
    }

    /// Finds the faces in an RGB24 frame of `w x h`, largest first (at most [`MAX_FACES`]).
    ///
    /// Two passes: the whole frame first, where a face can be only a dozen of the model's 128
    /// pixels wide (too few for precise eyes), then each face again on a square around it, where
    /// it fills about half the model's input: the keypoints get several times more precise.
    pub fn detect(&mut self, rgb: &[u8], w: u32, h: u32) -> Result<Vec<Detection>> {
        // The whole frame, letterboxed: a square around it, its border black.
        let side = w.max(h) as f32;
        let (rx, ry) = ((w as f32 - side) / 2.0, (h as f32 - side) / 2.0);
        let mut faces = self.detect_in(rgb, w, h, rx, ry, side)?;
        faces.sort_by(|a, b| (b.w * b.h).total_cmp(&(a.w * a.h)));
        faces.truncate(MAX_FACES);
        for face in &mut faces {
            let side = face.w.max(face.h) * REFINE_ZOOM;
            let (rx, ry) = (face.cx - side / 2.0, face.cy - side / 2.0);
            // The face found closest to the square's center (normally the only one).
            let closer = self
                .detect_in(rgb, w, h, rx, ry, side)?
                .into_iter()
                .filter(|d| iou(d, face) > MERGE_IOU)
                .min_by(|a, b| {
                    let dist = |d: &Detection| (d.cx - face.cx).powi(2) + (d.cy - face.cy).powi(2);
                    dist(a).total_cmp(&dist(b))
                });
            if let Some(better) = closer {
                *face = better;
            }
        }
        Ok(faces)
    }

    /// Runs the model on the square of `side` pixels at `(rx, ry)` in the frame (it may stick out
    /// of the frame: that part is black), and returns the faces found, in frame pixels.
    fn detect_in(
        &mut self,
        rgb: &[u8],
        w: u32,
        h: u32,
        rx: f32,
        ry: f32,
        side: f32,
    ) -> Result<Vec<Detection>> {
        let Some(Crop {
            x: ix0,
            y: iy0,
            w: iw,
            h: ih,
            dx: dx0,
            dy: dy0,
            dw,
            dh,
        }) = Crop::of(w, h, rx, ry, side)
        else {
            return Ok(Vec::new());
        };
        let src = ImageRef::new(w, h, rgb, PixelType::U8x3)?;
        let mut small = Image::new(dw as u32, dh as u32, PixelType::U8x3);
        self.resizer.resize(
            &src,
            &mut small,
            &ResizeOptions::new()
                .crop(ix0 as f64, iy0 as f64, iw as f64, ih as f64)
                .resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)),
        )?;
        self.input.fill(-1.0);
        let px = small.buffer().as_chunks::<3>().0;
        for y in 0..dh {
            for x in 0..dw {
                let (iy, ix) = (y + dy0, x + dx0);
                for (c, &channel) in px[y * dw + x].iter().enumerate() {
                    let v = channel as f32 * (2.0 / 255.0) - 1.0;
                    let at = if self.nchw {
                        (c * SIZE + iy) * SIZE + ix
                    } else {
                        (iy * SIZE + ix) * 3 + c
                    };
                    self.input[at] = v;
                }
            }
        }
        let shape = if self.nchw {
            [1usize, 3, SIZE, SIZE]
        } else {
            [1usize, SIZE, SIZE, 3]
        };
        let tensor = TensorRef::from_array_view((shape, &self.input[..]))?;
        let outputs = self.session.run(ort::inputs![tensor])?;
        // Two outputs: boxes+keypoints [1, 896, 16] and scores [1, 896, 1], told apart by size.
        let (mut boxes, mut scores) = (None, None);
        for i in 0..outputs.len() {
            let (_, data) = outputs[i].try_extract_tensor::<f32>()?;
            match data.len() / self.anchors.len() {
                16 => boxes = Some(data),
                1 => scores = Some(data),
                _ => {}
            }
        }
        let (Some(boxes), Some(scores)) = (boxes, scores) else {
            bail!("unexpected face model outputs");
        };
        // Model input pixels -> frame pixels (exactly as the crop was resized).
        let (sx, sy) = (iw as f32 / dw as f32, ih as f32 / dh as f32);
        let to_px = |x: f32, y: f32| {
            [
                ix0 as f32 + (x - dx0 as f32) * sx,
                iy0 as f32 + (y - dy0 as f32) * sy,
            ]
        };
        let mut found = Vec::new();
        for (i, a) in self.anchors.iter().enumerate() {
            let score = sigmoid(scores[i].clamp(-100.0, 100.0));
            if score < MIN_SCORE {
                continue;
            }
            let r = &boxes[i * 16..i * 16 + 16];
            let (ax, ay) = (a[0] * SIZE as f32, a[1] * SIZE as f32);
            let at = |k: usize| to_px(r[k] + ax, r[k + 1] + ay);
            let [cx, cy] = at(0);
            let (bw, bh) = (r[2] * sx, r[3] * sy);
            // Keypoints 0 and 1: the person's right eye (left in the picture), then the left one.
            let (e0, e1) = (at(4), at(6));
            let (eye_left, eye_right) = if e0[0] <= e1[0] { (e0, e1) } else { (e1, e0) };
            found.push(Detection {
                score,
                cx,
                cy,
                w: bw,
                h: bh,
                eye_left,
                eye_right,
                points: std::array::from_fn(|k| at(4 + 2 * k)),
            });
        }
        Ok(merge(found))
    }
}

/// What part of the frame goes where in the model's input, for a square of the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Crop {
    /// The part of the square inside the frame, in whole frame pixels (never outside it).
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// Where it lands in the model's input.
    dx: usize,
    dy: usize,
    dw: usize,
    dh: usize,
}

impl Crop {
    /// For the square of `side` pixels at `(rx, ry)` in a frame of `w x h` (it may stick out of
    /// the frame), `None` if it barely overlaps the frame.
    fn of(w: u32, h: u32, rx: f32, ry: f32, side: f32) -> Option<Self> {
        if !(side >= 1.0 && rx.is_finite() && ry.is_finite()) {
            return None;
        }
        // Whole pixels, so that rounding can never put the crop outside the frame.
        let span = |start: f32, len: u32| {
            let a = start.max(0.0).floor().min(len as f32) as u32;
            let b = (start + side).max(0.0).ceil().min(len as f32) as u32;
            (a, b.saturating_sub(a))
        };
        let ((x, cw), (y, ch)) = (span(rx, w), span(ry, h));
        let k = SIZE as f32 / side;
        let place = |a: f32| ((a * k).round().max(0.0) as usize).min(SIZE);
        let (dx, dy) = (place(x as f32 - rx), place(y as f32 - ry));
        let (dx1, dy1) = (place((x + cw) as f32 - rx), place((y + ch) as f32 - ry));
        if cw == 0 || ch == 0 || dx1 <= dx || dy1 <= dy {
            return None;
        }
        Some(Self {
            x,
            y,
            w: cw,
            h: ch,
            dx,
            dy,
            dw: dx1 - dx,
            dh: dy1 - dy,
        })
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// The anchor centers of the short-range model: a 16x16 grid with 2 anchors per cell (stride 8),
/// then an 8x8 grid with 6 per cell (stride 16).
fn anchors() -> Vec<[f32; 2]> {
    let mut a = Vec::with_capacity(896);
    for (grid, per_cell) in [(16, 2), (8, 6)] {
        for y in 0..grid {
            for x in 0..grid {
                for _ in 0..per_cell {
                    a.push([
                        (x as f32 + 0.5) / grid as f32,
                        (y as f32 + 0.5) / grid as f32,
                    ]);
                }
            }
        }
    }
    a
}

fn iou(a: &Detection, b: &Detection) -> f32 {
    let ix = ((a.cx + a.w / 2.0).min(b.cx + b.w / 2.0) - (a.cx - a.w / 2.0).max(b.cx - b.w / 2.0))
        .max(0.0);
    let iy = ((a.cy + a.h / 2.0).min(b.cy + b.h / 2.0) - (a.cy - a.h / 2.0).max(b.cy - b.h / 2.0))
        .max(0.0);
    let inter = ix * iy;
    inter / (a.w * a.h + b.w * b.h - inter).max(1e-6)
}

/// Merges overlapping detections into one per face: the score-weighted average of each cluster,
/// steadier than keeping only the best one ("weighted non-maximum suppression").
fn merge(mut found: Vec<Detection>) -> Vec<Detection> {
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut faces = Vec::new();
    while let Some(best) = found.first().copied() {
        let (cluster, rest): (Vec<_>, Vec<_>) =
            found.into_iter().partition(|d| iou(&best, d) > MERGE_IOU);
        found = rest;
        let total: f32 = cluster.iter().map(|d| d.score).sum();
        let avg = |f: &dyn Fn(&Detection) -> f32| {
            cluster.iter().map(|d| f(d) * d.score).sum::<f32>() / total
        };
        faces.push(Detection {
            score: best.score,
            cx: avg(&|d| d.cx),
            cy: avg(&|d| d.cy),
            w: avg(&|d| d.w),
            h: avg(&|d| d.h),
            eye_left: [avg(&|d| d.eye_left[0]), avg(&|d| d.eye_left[1])],
            eye_right: [avg(&|d| d.eye_right[0]), avg(&|d| d.eye_right[1])],
            points: std::array::from_fn(|k| [avg(&|d| d.points[k][0]), avg(&|d| d.points[k][1])]),
        });
    }
    faces
}

// ---------------------------------------------------------------------------------------------
// Tracking
// ---------------------------------------------------------------------------------------------

/// Where a face is, as decorations need it: the point between the eyes, the distance between the
/// eyes (the face's scale) and the head's tilt, all in pixels / radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    /// The face's scale: the distance between its eyes when it looks at the camera.
    pub eye_dist: f32,
    /// Clockwise tilt of the eye line, in radians (0 = level).
    pub roll: f32,
    /// The nose tip and the middle of the mouth. They move toward the eyes in the picture when
    /// the head tilts back or forward, which a fixed offset from the eyes can't follow.
    pub nose: [f32; 2],
    pub mouth: [f32; 2],
    /// The ears, at the left and the right of the picture (the person's right and left). The one
    /// turned away from the camera is a guess.
    pub ears: [[f32; 2]; 2],
    /// Opacity, 0..1: faces fade in when found and out when lost.
    pub alpha: f32,
}

/// Distance between the eyes of a face looking at the camera, as a fraction of its box's width.
const EYES_PER_BOX: f32 = 0.44;

impl Pose {
    /// Position, scale and tilt of a detection. The scale comes from the face's box, not from the
    /// eyes: the box keeps its size when the head turns (the distance between the eyes, as seen,
    /// shrinks) and is steadier from frame to frame.
    /// `[x, y, scale, roll, nose x, nose y, mouth x, mouth y, ear x, ear y, ear x, ear y]`.
    fn of(d: &Detection) -> [f32; 12] {
        let [lx, ly] = d.eye_left;
        let [rx, ry] = d.eye_right;
        let [[nx, ny], [mx, my], [ax, ay], [bx, by]] =
            [d.points[2], d.points[3], d.points[4], d.points[5]];
        [
            (lx + rx) / 2.0,
            (ly + ry) / 2.0,
            (d.w * EYES_PER_BOX).max(1.0),
            (ry - ly).atan2(rx - lx),
            nx,
            ny,
            mx,
            my,
            ax,
            ay,
            bx,
            by,
        ]
    }
}

/// A face lost for this long fades out over [`FADE`]; a new one fades in over [`FADE`].
const HOLD: f32 = 0.25;
const FADE: f32 = 0.2;

/// One Euro filter (Casiez et al. 2012): little smoothing when the value moves fast, much when
/// it barely moves, so jitter goes away without adding lag to real movement.
#[derive(Clone, Debug)]
struct OneEuro {
    min_cutoff: f32,
    beta: f32,
    value: f32,
    deriv: f32,
}

impl OneEuro {
    fn new(value: f32, min_cutoff: f32, beta: f32) -> Self {
        Self {
            min_cutoff,
            beta,
            value,
            deriv: 0.0,
        }
    }

    fn alpha(cutoff: f32, dt: f32) -> f32 {
        let tau = 1.0 / (std::f32::consts::TAU * cutoff);
        1.0 / (1.0 + tau / dt)
    }

    fn update(&mut self, x: f32, dt: f32) -> f32 {
        let dt = dt.max(1e-3);
        let d = (x - self.value) / dt;
        self.deriv += Self::alpha(1.0, dt) * (d - self.deriv);
        let cutoff = self.min_cutoff + self.beta * self.deriv.abs();
        self.value += Self::alpha(cutoff, dt) * (x - self.value);
        self.value
    }
}

struct Track {
    /// As [`Pose::of`]; positions and distance as fractions of the frame height.
    filters: [OneEuro; 12],
    born: Instant,
    seen: Instant,
}

impl Track {
    fn pose(&self, h: f32, now: Instant) -> Pose {
        let age = now.duration_since(self.born).as_secs_f32();
        let lost = now.duration_since(self.seen).as_secs_f32();
        let alpha = (age / FADE).min(1.0) * (1.0 - (lost - HOLD) / FADE).clamp(0.0, 1.0);
        let [x, y, d, r, nx, ny, mx, my, ax, ay, bx, by] = self.filters.each_ref().map(|f| f.value);
        Pose {
            x: x * h,
            y: y * h,
            eye_dist: d * h,
            roll: r,
            nose: [nx * h, ny * h],
            mouth: [mx * h, my * h],
            ears: [[ax * h, ay * h], [bx * h, by * h]],
            alpha,
        }
    }
}

/// Follows faces from frame to frame.
#[derive(Default)]
pub struct Tracker {
    tracks: Vec<Track>,
    last: Option<Instant>,
}

impl Tracker {
    /// Feeds the faces found in a frame of height `h` (pixels), taken at `now`, and returns the
    /// smoothed pose of every face followed (including ones fading in or out: see
    /// [`Pose::alpha`]).
    pub fn update(&mut self, faces: &[Detection], h: u32, now: Instant) -> Vec<Pose> {
        let h = h as f32;
        let dt = self
            .last
            .map_or(1.0 / 30.0, |t| now.duration_since(t).as_secs_f32());
        self.last = Some(now);
        let mut free: Vec<bool> = vec![true; self.tracks.len()];
        for d in faces {
            let mut norm = Pose::of(d);
            for (i, v) in norm.iter_mut().enumerate() {
                if i != 3 {
                    *v /= h; // all but the angle
                }
            }
            // The nearest track that isn't taken yet, if it's close (within a face width).
            let nearest = self
                .tracks
                .iter()
                .enumerate()
                .filter(|(i, _)| free[*i])
                .map(|(i, t)| {
                    let (tx, ty) = (t.filters[0].value, t.filters[1].value);
                    (i, ((tx - norm[0]).powi(2) + (ty - norm[1]).powi(2)).sqrt())
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|(_, dist_to)| *dist_to < d.w / h);
            match nearest {
                Some((i, _)) => {
                    free[i] = false;
                    let t = &mut self.tracks[i];
                    // Unwrap the angle so a turn through ±180° doesn't spin the decoration.
                    let prev = t.filters[3].value;
                    let roll = prev
                        + (norm[3] - prev + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                        - std::f32::consts::PI;
                    let mut values = norm;
                    values[3] = roll;
                    for (f, v) in t.filters.iter_mut().zip(values) {
                        f.update(v, dt);
                    }
                    t.seen = now;
                }
                None if self.tracks.len() < MAX_FACES * 2 => {
                    self.tracks.push(Track {
                        // Positions: steady at rest, quick when moving. The tilt needs less
                        // help: the eye line is noisier than the position.
                        filters: std::array::from_fn(|i| match i {
                            2 => OneEuro::new(norm[i], 0.6, 3.0),
                            3 => OneEuro::new(norm[i], 0.8, 0.6),
                            _ => OneEuro::new(norm[i], 1.0, 6.0),
                        }),
                        born: now,
                        seen: now,
                    });
                    free.push(false);
                }
                None => {}
            }
        }
        self.tracks
            .retain(|t| now.duration_since(t.seen).as_secs_f32() < HOLD + FADE);
        self.tracks.iter().map(|t| t.pose(h, now)).collect()
    }

    /// Forgets every face (e.g. when the camera turns off).
    pub fn clear(&mut self) {
        self.tracks.clear();
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn det(x: f32, y: f32, d: f32, tilt: f32) -> Detection {
        let (c, s) = (tilt.cos() * d / 2.0, tilt.sin() * d / 2.0);
        Detection {
            score: 0.9,
            cx: x,
            cy: y + d * 0.4,
            w: d / EYES_PER_BOX,
            h: d / EYES_PER_BOX,
            eye_left: [x - c, y - s],
            eye_right: [x + c, y + s],
            points: [
                [x - c, y - s],
                [x + c, y + s],
                [x, y],
                [x, y],
                [x, y],
                [x, y],
            ],
        }
    }

    #[test]
    fn anchors_match_the_model() {
        let a = anchors();
        assert_eq!(a.len(), 896);
        assert_eq!(a[0], [1.0 / 32.0, 1.0 / 32.0]);
        assert_eq!(a[1], a[0]);
        assert_eq!(a[512], [1.0 / 16.0, 1.0 / 16.0]);
        assert_eq!(a[895], [15.0 / 16.0, 15.0 / 16.0]);
    }

    #[test]
    fn crops_stay_inside_the_frame() {
        let (w, h) = (1280, 720);
        // The whole frame, letterboxed.
        let c = Crop::of(w, h, 0.0, -280.0, 1280.0).unwrap();
        assert_eq!((c.x, c.y, c.w, c.h), (0, 0, 1280, 720));
        assert_eq!((c.dx, c.dy, c.dw, c.dh), (0, 28, 128, 72));
        // Squares around faces anywhere, sticking out on any side, at awkward fractions.
        for i in 0..2000 {
            let f = i as f32;
            let side = 30.0 + (f * 7.31) % 900.0;
            let (rx, ry) = ((f * 13.77) % 1500.0 - 300.0, (f * 5.913) % 1000.0 - 300.0);
            if let Some(c) = Crop::of(w, h, rx, ry, side) {
                assert!(c.x + c.w <= w && c.y + c.h <= h, "{rx} {ry} {side}: {c:?}");
                assert!(c.dx + c.dw <= SIZE && c.dy + c.dh <= SIZE, "{c:?}");
                assert!(c.w > 0 && c.h > 0 && c.dw > 0 && c.dh > 0);
            }
        }
        assert_eq!(Crop::of(w, h, 2000.0, 0.0, 100.0), None, "outside");
        assert_eq!(Crop::of(w, h, f32::NAN, 0.0, 100.0), None);
    }

    #[test]
    fn overlapping_detections_merge() {
        let a = det(100.0, 100.0, 40.0, 0.0);
        let b = Detection {
            score: 0.9,
            cx: a.cx + 4.0,
            ..a
        };
        let far = det(400.0, 100.0, 40.0, 0.0);
        let faces = merge(vec![a, b, far]);
        assert_eq!(faces.len(), 2);
        assert!((faces[0].cx - (a.cx + 2.0)).abs() < 0.01, "averaged");
    }

    #[test]
    fn tracks_follow_fade_and_drop_faces() {
        let mut t = Tracker::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let p = t.update(&[det(300.0, 200.0, 60.0, 0.3)], 720, at(0));
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].alpha, 0.0, "fades in");
        assert!((p[0].roll - 0.3).abs() < 1e-4);
        assert!((p[0].eye_dist - 60.0).abs() < 0.01);
        // A still face: the pose stays put and becomes opaque.
        let mut last = p[0];
        for i in 1..20 {
            last = t.update(&[det(300.0, 200.0, 60.0, 0.3)], 720, at(i * 33))[0];
        }
        assert_eq!(last.alpha, 1.0);
        assert!((last.x - 300.0).abs() < 0.01 && (last.y - 200.0).abs() < 0.01);
        // A fast move is followed within a few frames.
        let mut moved = last;
        for i in 20..26 {
            moved = t.update(&[det(400.0, 200.0, 60.0, 0.3)], 720, at(i * 33))[0];
        }
        assert!(moved.x > 390.0, "followed: {}", moved.x);
        // Lost: held, then faded out, then dropped.
        let held = t.update(&[], 720, at(26 * 33 + 100));
        assert_eq!(held[0].alpha, 1.0);
        let fading = t.update(&[], 720, at(26 * 33 + 350));
        assert!(fading[0].alpha < 1.0 && fading[0].alpha > 0.0);
        assert!(t.update(&[], 720, at(26 * 33 + 600)).is_empty());
    }

    /// Runs the detector on a photo. `VCAM_TEST_FACE=photo.jpg cargo test --release face -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn detect_on_a_photo() -> Result<()> {
        let src = std::env::var("VCAM_TEST_FACE").expect("set VCAM_TEST_FACE");
        let img = image::open(&src)?.to_rgb8();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let env = crate::segment::init_runtime(&root.join(crate::ONNXRUNTIME_LIB))?;
        let mut d = Detector::new(&env, &root.join(crate::FACE_MODEL))?;
        let faces = d.detect(img.as_raw(), img.width(), img.height())?;
        let t = Instant::now();
        for _ in 0..50 {
            d.detect(img.as_raw(), img.width(), img.height())?;
        }
        println!(
            "face detection: {:.2} ms/frame",
            t.elapsed().as_secs_f64() * 1000.0 / 50.0
        );
        let mut out = img.clone();
        for f in &faces {
            println!("{f:?} -> {:?}", Pose::of(f));
            let colors = [
                [255, 0, 0],
                [0, 255, 0],
                [0, 0, 255],
                [255, 255, 0],
                [255, 0, 255],
                [0, 255, 255],
            ];
            for (p, c) in f.points.iter().zip(colors) {
                for dy in -4..=4 {
                    for dx in -4..=4 {
                        let (x, y) = (p[0] as i32 + dx, p[1] as i32 + dy);
                        if x >= 0 && y >= 0 && (x as u32) < out.width() && (y as u32) < out.height()
                        {
                            out.put_pixel(x as u32, y as u32, image::Rgb(c));
                        }
                    }
                }
            }
            for t in 0..400 {
                let t = t as f32 / 400.0;
                for (x, y) in [
                    (f.cx - f.w / 2.0 + t * f.w, f.cy - f.h / 2.0),
                    (f.cx - f.w / 2.0 + t * f.w, f.cy + f.h / 2.0),
                    (f.cx - f.w / 2.0, f.cy - f.h / 2.0 + t * f.h),
                    (f.cx + f.w / 2.0, f.cy - f.h / 2.0 + t * f.h),
                ] {
                    if x >= 0.0 && y >= 0.0 && (x as u32) < out.width() && (y as u32) < out.height()
                    {
                        out.put_pixel(x as u32, y as u32, image::Rgb([255, 255, 255]));
                    }
                }
            }
        }
        out.save(root.join("target/test-face.png"))?;
        assert!(!faces.is_empty());
        Ok(())
    }
}
