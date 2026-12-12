// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Face decorations: sunglasses, cat ears, a hat... drawn on each face and following it.
//!
//! Each frame, [`crate::face`] finds the faces; each decoration is then drawn over the output,
//! on top of the person, scaled to the distance between the eyes and turned with the head's
//! tilt. The artwork is rendered once (on a background thread) into a chain of halving sizes, and
//! warped per frame from the nearest larger size: a fraction of a millisecond per face.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossbeam_channel::{Receiver, TryRecvError};
use ort::environment::Environment;
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::face::{Detection, Detector, Pose, Tracker};

/// A built-in decoration and where it goes on the face.
struct Builtin {
    id: &'static str,
    name: &'static str,
    svg: &'static str,
    /// Width of the artwork, in distances between the eyes.
    width: f32,
    /// The artwork's point that is put on the face, as fractions of its width and height.
    anchor: [f32; 2],
    /// Where that point goes, in distances between the eyes from `from`: along the eye line
    /// (right in the picture) and across it (down the face).
    at: [f32; 2],
    /// The point of the face `at` starts from.
    from: FacePoint,
    /// How it follows the head turning.
    wrap: Wrap,
}

/// How a decoration follows the head turning left or right.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wrap {
    /// Drawn unwrapped around the head, like a label peeled off a can: the artwork's width is
    /// the distance round it, `span` radians on either side of the anchor, on a head of
    /// `radius` eye distances when the head's is [`HEAD_RADIUS`]. So it can go round the sides
    /// of the head (a beard up to the ears, all round for a crown); the side turning away
    /// narrows and the other side widens.
    Around { span: f32, radius: f32, on: Ring },
    /// Kept flat, over the middle of the head rather than the front of the face: looks the same
    /// from every side (a pointed hat).
    OverHead,
    /// A pair of glasses: a rigid, gently curved frame on the bridge of the nose, and straight
    /// temples from its hinges back to the ears. See [`GLASSES_FRONT`].
    Glasses,
}

/// What an unwrapped decoration goes round.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ring {
    /// The face, at the decoration's anchor (the mouth, sticking out from the head).
    Face,
    /// The skull, round the middle of the head (worn on top of it).
    Skull,
}

/// Points of the face a decoration can be attached to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FacePoint {
    /// Between the eyes.
    Eyes,
    /// Between the nose tip and the mouth, this fraction of the way to the mouth. Follows the
    /// head tilting back or forward, which shortens the face in the picture.
    NoseToMouth(f32),
}

/// Unwrapped artwork going `degrees` round either side of the head, at `radius` eye distances.
const fn around(degrees: f32, radius: f32, on: Ring) -> Wrap {
    Wrap::Around {
        span: degrees * std::f32::consts::PI / 180.0,
        radius,
        on,
    }
}

/// The width of unwrapped artwork, in eye distances.
const fn unwrapped_width(wrap: Wrap) -> f32 {
    match wrap {
        Wrap::Around { span, radius, .. } => 2.0 * span * radius,
        Wrap::OverHead | Wrap::Glasses => 0.0,
    }
}

const CAT_EARS: Wrap = around(90.0, 1.4, Ring::Skull);
const CROWN: Wrap = around(180.0, 1.0, Ring::Skull);
/// Just past the ears.
/// Just past the ears.
/// The glasses' frame is curved round this radius (eye distances): flatter than the head, so
/// the lens turning toward the camera does not widen. The artwork's x is the distance round it,
/// then along the temples.
const GLASSES_FRONT: f32 = 2.5;
/// Where the hinges are, round the frame from the bridge (eye distances).
const GLASSES_HINGE: f32 = 1.0616;
/// How long the temples are drawn, from the hinge to the ear (eye distances); past it they hook
/// down behind the ear.
const GLASSES_TEMPLE: f32 = 1.0;
/// The glasses' artwork width (eye distances).
const GLASSES_WIDTH: f32 = 4.42;
/// Just past the ears.
const BEARD: Wrap = around(100.0, 1.25, Ring::Face);
/// Round the lower face, narrower than the head.
const MUSTACHE: Wrap = around(65.0, 0.85, Ring::Face);

/// In drawing order (several can be worn at once): headwear first, then the face.
const BUILTIN: [Builtin; 7] = [
    Builtin {
        id: "cat-ears",
        name: "Cat ears",
        svg: include_str!("../web/decorations/cat-ears.svg"),
        width: unwrapped_width(CAT_EARS),
        anchor: [0.5, 0.9],
        at: [0.0, -0.95],
        from: FacePoint::Eyes,
        wrap: CAT_EARS,
    },
    Builtin {
        id: "party-hat",
        name: "Party hat",
        svg: include_str!("../web/decorations/party-hat.svg"),
        width: 1.5,
        anchor: [0.5, 0.95],
        at: [0.25, -1.2],
        from: FacePoint::Eyes,
        wrap: Wrap::OverHead,
    },
    Builtin {
        id: "crown",
        name: "Crown",
        svg: include_str!("../web/decorations/crown.svg"),
        width: unwrapped_width(CROWN),
        anchor: [0.5, 110.0 / 118.0],
        at: [0.0, -1.1],
        from: FacePoint::Eyes,
        wrap: CROWN,
    },
    Builtin {
        id: "santa-hat",
        name: "Santa hat",
        svg: include_str!("../web/decorations/santa-hat.svg"),
        width: 3.0,
        anchor: [0.5, 0.93],
        at: [0.05, -0.8],
        from: FacePoint::Eyes,
        wrap: Wrap::OverHead,
    },
    Builtin {
        id: "sunglasses",
        name: "Sunglasses",
        svg: include_str!("../web/decorations/sunglasses.svg"),
        width: GLASSES_WIDTH,
        anchor: [0.5, 0.4],
        at: [0.0, 0.0],
        from: FacePoint::Eyes,
        wrap: Wrap::Glasses,
    },
    Builtin {
        id: "santa-beard",
        name: "Santa beard",
        svg: include_str!("../web/decorations/santa-beard.svg"),
        width: unwrapped_width(BEARD),
        anchor: [0.5, 0.3],
        at: [0.0, 0.0],
        from: FacePoint::NoseToMouth(1.0),
        wrap: BEARD,
    },
    Builtin {
        id: "mustache",
        name: "Mustache",
        svg: include_str!("../web/decorations/mustache.svg"),
        width: unwrapped_width(MUSTACHE),
        anchor: [0.5, 0.35],
        at: [0.0, 0.0],
        from: FacePoint::NoseToMouth(0.6),
        wrap: MUSTACHE,
    },
];

fn builtin(id: &str) -> Option<&'static Builtin> {
    BUILTIN.iter().find(|b| b.id == id)
}

/// The SVG of a built-in decoration.
pub fn builtin_svg(id: &str) -> Option<&'static str> {
    builtin(id).map(|b| b.svg)
}

/// Whether `id` names a decoration.
pub fn exists(id: &str) -> bool {
    builtin(id).is_some()
}

/// A decoration that can be chosen.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct DecorationInfo {
    /// What to put in `decoration.style`.
    #[schema(example = "sunglasses")]
    pub id: String,
    #[schema(example = "Sunglasses")]
    pub name: String,
    /// Its artwork (SVG).
    #[schema(example = "/decorations/sunglasses.svg")]
    pub url: String,
}

pub fn list() -> Vec<DecorationInfo> {
    BUILTIN
        .iter()
        .map(|b| DecorationInfo {
            id: b.id.into(),
            name: b.name.into(),
            url: format!("/decorations/{}.svg", b.id),
        })
        .collect()
}

/// Which decorations are drawn on the faces.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct DecorationSettings {
    /// The decorations worn, any number of them (see `GET /api/decorations`); none: off. They're
    /// drawn in the order of `GET /api/decorations`, headwear first.
    #[schema(example = json!(["crown", "sunglasses"]))]
    pub styles: Vec<String>,
    /// Debug: marks what the face detector finds on each face, in every frame (with or without a
    /// decoration): its box (white), the eyes (red: right eye, green: left eye), the nose tip
    /// (blue), the mouth (yellow) and the ears (magenta: right, cyan: left). Right and left are
    /// the person's: their right eye is on the left of the picture.
    #[serde(default)]
    pub debug: bool,
}

impl DecorationSettings {
    /// Whether faces need to be found: something is worn, or the debug markers are on.
    pub fn active(&self) -> bool {
        !self.styles.is_empty() || self.debug
    }
}

// ---------------------------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------------------------

/// Premultiplied RGBA artwork at one size.
struct Level {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

/// The artwork at halving sizes, largest first.
struct Sprites {
    levels: Vec<Level>,
}

/// Renders `style` for frames `frame_h` high: the largest size is about as wide as the frame is
/// high (a decoration on a face filling the frame), down to a few dozen pixels.
fn render(style: &str, frame_h: u32) -> Result<Sprites, String> {
    let b = builtin(style).ok_or_else(|| format!("no decoration {style:?}"))?;
    let tree = usvg::Tree::from_str(b.svg, &usvg::Options::default()).map_err(|e| e.to_string())?;
    let size = tree.size();
    let w = (frame_h as f32).clamp(64.0, 1600.0);
    let h = (w * size.height() / size.width()).max(1.0);
    let mut pixmap =
        tiny_skia::Pixmap::new(w as u32, h as u32).ok_or("decoration too small to draw")?;
    let scale = w / size.width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut levels = vec![Level {
        w: pixmap.width() as usize,
        h: pixmap.height() as usize,
        px: pixmap.take(),
    }];
    // Each next size: 2x2 pixel averages of the previous one.
    while let Some(l) = levels.last()
        && l.w >= 32
        && l.h >= 8
    {
        let (w, h) = (l.w / 2, l.h / 2);
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| {
                        l.px[((2 * y + dy) * l.w + 2 * x + dx) * 4 + c] as u32
                    };
                    px[(y * w + x) * 4 + c] =
                        ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
                }
            }
        }
        levels.push(Level { w, h, px });
    }
    Ok(Sprites { levels })
}

impl Level {
    /// Bilinear sample at `(x, y)` (pixel centers at .5), transparent outside.
    #[inline]
    fn sample(&self, x: f32, y: f32) -> [f32; 4] {
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as isize, y0 as isize);
        let texel = |x: isize, y: isize| -> [f32; 4] {
            if x < 0 || y < 0 || x >= self.w as isize || y >= self.h as isize {
                return [0.0; 4];
            }
            let i = (y as usize * self.w + x as usize) * 4;
            let p = &self.px[i..i + 4];
            [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32]
        };
        let (a, b, c, d) = (
            texel(x0, y0),
            texel(x0 + 1, y0),
            texel(x0, y0 + 1),
            texel(x0 + 1, y0 + 1),
        );
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * tx;
            let bottom = c[i] + (d[i] - c[i]) * tx;
            top + (bottom - top) * ty
        })
    }
}

/// Draws `b` on the face at `pose` into a YUYV frame of `w x h`.
/// How far the nose tip stands in front of the eyes, in eye distances: when the head turns, it
/// moves aside by this times the sine of the turn.
const NOSE_DEPTH: f32 = 0.8;

/// How much deeper a head is, front to back, than wide.
const HEAD_DEPTH: f32 = 1.25;
/// A typical head's half width, in eye distances: what the radius of unwrapped artwork
/// ([`Wrap::Around`]) is relative to.
const HEAD_RADIUS: f32 = 1.25;
/// Below this (see [`round_head`]), the side of a wrapped decoration turning away fades out:
/// seen edge on, it would squeeze into a thin streak along the edge of the head.
const EDGE_ON: f32 = 0.6;

/// The head as the picture shows it, seen from above: an ellipse turned toward the right of the
/// picture by an angle of cosine `c` and sine `s`, `rx` frame pixels wide on either side and
/// `rz` deep, measured from a point at its front.
#[derive(Clone, Copy, Debug)]
struct Head {
    c: f32,
    s: f32,
    rx: f32,
    rz: f32,
}

impl Head {
    /// The head of `pose`, from its front at `front` (frame pixels): the turn from the nose tip
    /// moving aside from between the eyes, the size from the ears. A point of it at angle `a`
    /// shows at `rx c sin(a) + rz s (cos(a) - 1)` from the front, so the ears (±90°) at
    /// `±rx c - rz s`; the one turned toward the camera is the one to trust; facing it, both are.
    fn of(pose: &Pose, front: [f32; 2]) -> Head {
        let (cos, sin) = (pose.roll.cos(), pose.roll.sin());
        let along = |p: [f32; 2], from: [f32; 2]| (p[0] - from[0]) * cos + (p[1] - from[1]) * sin;
        let aside = along(pose.nose, [pose.x, pose.y]);
        let turn = (aside / (NOSE_DEPTH * pose.eye_dist))
            .clamp(-0.9, 0.9)
            .asin();
        let (c, s) = (turn.cos(), turn.sin());
        let width = |e: [f32; 2]| along(e, front).abs() / (c + HEAD_DEPTH * s.abs());
        let toward_left = (0.5 + turn * 2.0).clamp(0.0, 1.0);
        let rx = (width(pose.ears[0]) * toward_left + width(pose.ears[1]) * (1.0 - toward_left))
            .clamp(0.8 * pose.eye_dist, 2.0 * pose.eye_dist);
        Head {
            c,
            s,
            rx,
            rz: rx * HEAD_DEPTH,
        }
    }

    /// The same head, `scale` times as big, round the same middle.
    fn scaled(self, scale: f32) -> Head {
        Head {
            rx: self.rx * scale,
            rz: self.rz * scale,
            ..self
        }
    }
}

/// Where a point of `head` shows, `along` the eye line from its front: returns its angle round
/// the head from the front, and how squarely it faces the camera (1 facing, 0 seen edge on).
/// `None`: past the edge of the head. Facing the camera, the point at angle `a` shows at
/// `rx sin(a)`; turned, the side turning away shrinks, the other one grows.
fn round_head(along: f32, head: Head) -> Option<(f32, f32)> {
    let (a, b) = (head.rx * head.c, head.rz * head.s);
    // a sin(angle) + b cos(angle) - b = along
    let m = a.hypot(b);
    let v = (along + b) / m;
    (v.abs() <= 1.0).then(|| (v.asin() - b.atan2(a), (1.0 - v * v).sqrt()))
}

/// How a decoration is bent to follow the head turning: maps a point's distance along the eye
/// line from its anchor, in the picture, to the one in the artwork (both in frame pixels), with
/// an opacity.
#[derive(Clone, Debug)]
enum Bend {
    Flat,
    Round {
        head: Head,
        span: f32,
        half: f32,
    },
    /// Sampled from left to right across the artwork (see [`glasses`]).
    Glasses(Box<[Seen; GLASSES_SAMPLES]>),
}

impl Bend {
    fn map(&self, along: f32) -> Option<(f32, f32)> {
        match self {
            Bend::Flat => Some((along, 1.0)),
            &Bend::Round { head, span, half } => {
                let (angle, facing) = round_head(along, head)?;
                Some((angle / span * half, edge(along, head, facing)))
            }
            Bend::Glasses(seen) => {
                // The part nearest the camera, among those facing it, that shows there.
                let mut best: Option<(f32, f32, f32)> = None;
                for pair in seen.windows(2) {
                    let (p, q) = (pair[0], pair[1]);
                    let (lo, hi) = (p.along.min(q.along), p.along.max(q.along));
                    if along < lo || along > hi || hi - lo < 1e-6 {
                        continue;
                    }
                    let t = (along - p.along) / (q.along - p.along);
                    let mix = |a: f32, b: f32| a + (b - a) * t;
                    let (depth, facing) = (mix(p.depth, q.depth), mix(p.facing, q.facing));
                    if facing > 0.0 && best.is_none_or(|b| depth > b.1) {
                        best = Some((mix(p.u, q.u), depth, facing));
                    }
                }
                best.map(|(u, _, facing)| (u, (facing / EDGE_ON).min(1.0)))
            }
        }
    }

    /// How far from the anchor, along the eye line, the decoration can show.
    fn reach(&self, flat: f32) -> f32 {
        match self {
            Bend::Flat => flat,
            Bend::Round { head, .. } => head.rx + 2.0 * head.rz,
            Bend::Glasses(seen) => seen.iter().map(|p| p.along.abs()).fold(0.0, f32::max),
        }
    }
}

/// The opacity of a point of a decoration bent round `head`, `along` the eye line from its
/// front, facing the camera this squarely (see [`round_head`]): only the side turning away
/// squeezes into a streak; facing the camera, the edges stay.
/// A point of the glasses as seen: where it shows along the eye line from the bridge, how near
/// the camera it is, how squarely it faces it, all for the artwork's column `u` (frame pixels
/// from the bridge).
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    along: f32,
    depth: f32,
    facing: f32,
    u: f32,
}

const GLASSES_SAMPLES: usize = 97;

/// The glasses on `head` (turned by its `c`, `s`), from the bridge: the front curved round
/// [`GLASSES_FRONT`], the temples straight from its hinges to the ears, which are `head.rx` to
/// either side of the head's middle, `head.rz` behind its front. `half` is half the artwork's
/// width, in frame pixels.
fn glasses(pose: &Pose, head: Head, half: f32) -> [Seen; GLASSES_SAMPLES] {
    let e = pose.eye_dist;
    let (r, hinge, temple) = (GLASSES_FRONT * e, GLASSES_HINGE * e, GLASSES_TEMPLE * e);
    let (c, s) = (head.c, head.s);
    // Head coordinates (x to the right of the picture, z toward the camera when facing it) of
    // the frame round the bridge at `arc`, and its outward normal.
    let front = |arc: f32| {
        let a = arc / r;
        ([r * a.sin(), r * (a.cos() - 1.0)], [a.sin(), a.cos()])
    };
    std::array::from_fn(|i| {
        let u = half * (2.0 * i as f32 / (GLASSES_SAMPLES - 1) as f32 - 1.0);
        let ([x, z], [nx, nz]) = if u.abs() <= hinge {
            front(u)
        } else {
            let side = u.signum();
            let (at, _) = front(side * hinge);
            let ear = [side * head.rx, -head.rz];
            let (dx, dz) = (ear[0] - at[0], ear[1] - at[1]);
            let t = (u.abs() - hinge) / temple;
            let n = dx.hypot(dz).max(1e-6);
            // Outward: away from the head's middle.
            (
                [at[0] + dx * t, at[1] + dz * t],
                [-side * dz / n, side * dx / n],
            )
        };
        Seen {
            along: x * c + z * s,
            depth: z * c - x * s,
            facing: nz * c - nx * s,
            u,
        }
    })
}

fn edge(along: f32, head: Head, facing: f32) -> f32 {
    let away = if along * head.s > 0.0 {
        (head.s.abs() / 0.3).min(1.0)
    } else {
        0.0
    };
    1.0 - away * (1.0 - (facing / EDGE_ON).min(1.0))
}

/// How far in front of the eyes the bridge of the nose, where glasses rest, is: as a fraction of
/// how far the nose tip is ([`NOSE_DEPTH`]). It moves aside with the nose when the head turns.
const BRIDGE: f32 = 0.5;

fn draw_on_face(yuyv: &mut [u8], w: usize, h: usize, sprites: &Sprites, b: &Builtin, pose: &Pose) {
    let width = b.width * pose.eye_dist;
    if width < 2.0 || pose.alpha <= 0.0 {
        return;
    }
    // The smallest size still at least as wide as drawn (else the largest one).
    let level = sprites
        .levels
        .iter()
        .rev()
        .find(|l| l.w as f32 >= width)
        .unwrap_or(&sprites.levels[0]);
    let k = width / level.w as f32; // frame pixels per sprite pixel
    let (cos, sin) = (pose.roll.cos(), pose.roll.sin());
    // The face point in the frame, and the anchor in the sprite.
    let (ax, ay) = (b.at[0] * pose.eye_dist, b.at[1] * pose.eye_dist);
    let (mut ox, mut oy) = match b.from {
        FacePoint::Eyes => (pose.x, pose.y),
        FacePoint::NoseToMouth(t) => (
            pose.nose[0] + (pose.mouth[0] - pose.nose[0]) * t,
            pose.nose[1] + (pose.mouth[1] - pose.nose[1]) * t,
        ),
    };
    let half = width * 0.5;
    let eyes = [pose.x, pose.y];
    // Moves the anchor along the eye line.
    let mut shift = |by: f32| {
        ox += by * cos;
        oy += by * sin;
    };
    let bend = match b.wrap {
        Wrap::Around {
            span,
            radius,
            on: Ring::Face,
        } => Bend::Round {
            head: Head::of(pose, [ox, oy]).scaled(radius / HEAD_RADIUS),
            span,
            half,
        },
        Wrap::Around {
            span,
            radius,
            on: Ring::Skull,
        } => {
            // Round the middle of the head: its front is that much further back (or forward),
            // which shows when the head turns.
            let head = Head::of(pose, eyes);
            let ring = head.scaled(radius / HEAD_RADIUS);
            shift((ring.rz - head.rz) * head.s);
            Bend::Round {
                head: ring,
                span,
                half,
            }
        }
        Wrap::Glasses => {
            // On the bridge of the nose, which moves aside with it.
            let aside = (pose.nose[0] - pose.x) * cos + (pose.nose[1] - pose.y) * sin;
            shift(aside * BRIDGE);
            Bend::Glasses(Box::new(glasses(pose, Head::of(pose, [ox, oy]), half)))
        }
        Wrap::OverHead => {
            // Over the middle of the head, which is behind the face.
            let head = Head::of(pose, eyes);
            shift(-head.rz * head.s);
            Bend::Flat
        }
    };
    let (px, py) = (ox + ax * cos - ay * sin, oy + ax * sin + ay * cos);
    let (sx, sy) = (b.anchor[0] * level.w as f32, b.anchor[1] * level.h as f32);
    // From the artwork's column as seen in the frame to the one to sample, and its opacity.
    let column = |qx: f32| match bend.map((qx - sx) * k) {
        Some((u, alpha)) => (sx + u / k, alpha),
        None => (f32::MIN, 0.0),
    };
    // Frame -> sprite: q = anchor + R(-roll) (p - face point) / k.
    let to_sprite = |x: f32, y: f32| {
        let (dx, dy) = (x - px, y - py);
        (
            sx + (dx * cos + dy * sin) / k,
            sy + (-dx * sin + dy * cos) / k,
        )
    };
    // Sprite -> frame, for the bounding box of its corners.
    let to_frame = |x: f32, y: f32| {
        let (dx, dy) = ((x - sx) * k, (y - sy) * k);
        (px + dx * cos - dy * sin, py + dx * sin + dy * cos)
    };
    let reach = bend.reach(half) / k;
    let (left, right) = match bend {
        Bend::Flat => (0.0, level.w as f32),
        _ => (sx - reach, sx + reach),
    };
    let corners = [
        to_frame(left, 0.0),
        to_frame(right, 0.0),
        to_frame(left, level.h as f32),
        to_frame(right, level.h as f32),
    ];
    let min = |f: fn(&(f32, f32)) -> f32| corners.iter().map(f).fold(f32::MAX, f32::min);
    let max = |f: fn(&(f32, f32)) -> f32| corners.iter().map(f).fold(f32::MIN, f32::max);
    let x0 = (min(|c| c.0).floor().max(0.0) as usize) & !1;
    let x1 = (max(|c| c.0).ceil().max(0.0) as usize).min(w);
    let y0 = min(|c| c.1).floor().max(0.0) as usize;
    let y1 = (max(|c| c.1).ceil().max(0.0) as usize).min(h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let fade = pose.alpha.clamp(0.0, 1.0);
    // Stepping one pixel right in the frame moves this much in the sprite.
    let (step_x, step_y) = (cos / k, -sin / k);
    let over = |src: f32, dst: u8, a: f32| -> u8 {
        (src + dst as f32 * (1.0 - a / 255.0) + 0.5).clamp(0.0, 255.0) as u8
    };
    for y in y0..y1 {
        let (mut qx, mut qy) = to_sprite(x0 as f32 + 0.5, y as f32 + 0.5);
        let row = &mut yuyv[y * w * 2..(y + 1) * w * 2];
        for pair in (x0 / 2)..x1.div_ceil(2) {
            let (c0, a0) = column(qx);
            let (c1, a1) = column(qx + step_x);
            let p0 = level.sample(c0, qy).map(|v| v * fade * a0);
            let p1 = level.sample(c1, qy + step_y).map(|v| v * fade * a1);
            qx += 2.0 * step_x;
            qy += 2.0 * step_y;
            if p0[3] < 0.5 && p1[3] < 0.5 {
                continue;
            }
            // Premultiplied BT.601 limited range: the offsets scale with alpha.
            let luma = |p: [f32; 4]| {
                (66.0 * p[0] + 129.0 * p[1] + 25.0 * p[2]) / 256.0 + 16.0 * p[3] / 255.0
            };
            let avg: [f32; 4] = std::array::from_fn(|i| (p0[i] + p1[i]) / 2.0);
            let u =
                (-38.0 * avg[0] - 74.0 * avg[1] + 112.0 * avg[2]) / 256.0 + 128.0 * avg[3] / 255.0;
            let v =
                (112.0 * avg[0] - 94.0 * avg[1] - 18.0 * avg[2]) / 256.0 + 128.0 * avg[3] / 255.0;
            let d = &mut row[pair * 4..pair * 4 + 4];
            d[0] = over(luma(p0), d[0], p0[3]);
            d[1] = over(u, d[1], avg[3]);
            d[2] = over(luma(p1), d[2], p1[3]);
            d[3] = over(v, d[3], avg[3]);
        }
    }
}

/// Colours of the debug markers, in the order of [`Detection::points`].
pub const MARKER_COLORS: [[u8; 3]; 6] = [
    [255, 40, 40],  // right eye: red
    [40, 220, 40],  // left eye: green
    [60, 110, 255], // nose tip: blue
    [255, 230, 0],  // mouth: yellow
    [255, 0, 255],  // right ear: magenta
    [0, 230, 230],  // left ear: cyan
];

/// Sets the pixel at `(x, y)` of a YUYV frame to an opaque colour (its chroma is shared with the
/// other pixel of its pair).
fn put(yuyv: &mut [u8], w: usize, h: usize, x: i64, y: i64, [r, g, b]: [u8; 3]) {
    if x < 0 || y < 0 || x as usize >= w || y as usize >= h {
        return;
    }
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let at = (y as usize * w + x as usize) * 2;
    let pair = (y as usize * w + (x as usize & !1)) * 2;
    yuyv[at] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
    yuyv[pair + 1] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
    yuyv[pair + 3] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
}

/// Debug: the detection's box and keypoints, as found in this frame (not smoothed).
fn draw_markers(yuyv: &mut [u8], w: usize, h: usize, f: &Detection) {
    let white = [255, 255, 255];
    let (x0, y0) = ((f.cx - f.w / 2.0) as i64, (f.cy - f.h / 2.0) as i64);
    let (x1, y1) = ((f.cx + f.w / 2.0) as i64, (f.cy + f.h / 2.0) as i64);
    for t in 0..2 {
        for x in x0..=x1 {
            put(yuyv, w, h, x, y0 + t, white);
            put(yuyv, w, h, x, y1 - t, white);
        }
        for y in y0..=y1 {
            put(yuyv, w, h, x0 + t, y, white);
            put(yuyv, w, h, x1 - t, y, white);
        }
    }
    let r = ((f.w / 40.0) as i64).clamp(3, 8);
    for (p, c) in f.points.iter().zip(MARKER_COLORS) {
        let (px, py) = (p[0] as i64, p[1] as i64);
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r {
                    put(yuyv, w, h, px + dx, py + dy, c);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The decorator
// ---------------------------------------------------------------------------------------------

/// Finds the faces and draws the decoration on them.
pub struct Decorator {
    /// ONNX Runtime and the face model, if both are there.
    env: Option<Environment>,
    model: Option<PathBuf>,
    detector: Option<Detector>,
    /// The detector being loaded (on first use).
    loading: Option<Receiver<Result<Detector>>>,
    /// Set when the detector failed to load: it isn't tried again.
    failed: bool,
    /// Whether the last frame's detection failed (logged once until it works again).
    detect_failed: bool,
    tracker: Tracker,
    /// Rendered artwork per style, for the frame height in its key, and renders running.
    sprites: HashMap<String, (u32, Arc<Sprites>)>,
    pending: HashMap<String, (u32, Receiver<Option<Sprites>>)>,
    /// Faces found in the last frame, and how long finding them took.
    pub faces: usize,
    pub detect_time: Duration,
}

impl Decorator {
    pub fn new(env: Option<Environment>, model: Option<PathBuf>) -> Self {
        Self {
            env,
            model,
            detector: None,
            loading: None,
            failed: false,
            detect_failed: false,
            tracker: Tracker::default(),
            sprites: HashMap::new(),
            pending: HashMap::new(),
            faces: 0,
            detect_time: Duration::ZERO,
        }
    }

    /// Whether faces can be found (ONNX Runtime and the face model are there, and loading the
    /// model hasn't failed).
    pub fn available(&self) -> bool {
        self.env.is_some() && self.model.is_some() && !self.failed
    }

    /// Finds the faces in `rgb` (a camera frame of `w x h`) once, and draws every decoration worn
    /// on them into `yuyv`, the output made from that frame (and, with `debug`, what was
    /// detected). Until the model and the artwork are loaded (on background threads), frames go
    /// out undecorated.
    pub fn draw(&mut self, rgb: &[u8], w: u32, h: u32, yuyv: &mut [u8], s: &DecorationSettings) {
        for style in &s.styles {
            self.update_sprites(style, h);
        }
        let Some(detector) = self.detector() else {
            return;
        };
        let t = Instant::now();
        let faces = match detector.detect(rgb, w, h) {
            Ok(f) => f,
            Err(e) => {
                // Skip this frame only; say it once, not 30 times a second.
                if !self.detect_failed {
                    log::error!("face detection failed: {e:#}");
                    self.detect_failed = true;
                }
                self.faces = 0;
                return;
            }
        };
        self.detect_failed = false;
        self.detect_time = t.elapsed();
        self.faces = faces.len();
        let poses = self.tracker.update(&faces, h, Instant::now());
        // Headwear first, then the face: the built-in order, whatever the order chosen.
        for b in BUILTIN
            .iter()
            .filter(|b| s.styles.iter().any(|st| st == b.id))
        {
            let Some((sprite_h, sprites)) = self.sprites.get(b.id) else {
                continue; // still being rendered
            };
            if *sprite_h != h {
                continue;
            }
            for pose in &poses {
                draw_on_face(yuyv, w as usize, h as usize, sprites, b, pose);
            }
        }
        if s.debug {
            for f in &faces {
                draw_markers(yuyv, w as usize, h as usize, f);
            }
        }
    }

    /// Forgets the faces (the camera turned off: they'll be found again).
    pub fn reset(&mut self) {
        self.tracker.clear();
        self.faces = 0;
    }

    /// The detector, once loaded. Starts loading it on first use.
    fn detector(&mut self) -> Option<&mut Detector> {
        if self.detector.is_none() && !self.failed {
            match &self.loading {
                None => {
                    let (Some(env), Some(model)) = (self.env.clone(), self.model.clone()) else {
                        return None;
                    };
                    let (tx, rx) = crossbeam_channel::bounded(1);
                    std::thread::spawn(move || {
                        let _ = tx.send(Detector::new(&env, &model));
                    });
                    self.loading = Some(rx);
                }
                Some(rx) => match rx.try_recv() {
                    Ok(Ok(d)) => {
                        self.detector = Some(d);
                        self.loading = None;
                    }
                    Ok(Err(e)) => {
                        log::error!("face detection unavailable: {e:#}");
                        self.failed = true;
                        self.loading = None;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => {
                        self.failed = true;
                        self.loading = None;
                    }
                },
            }
        }
        self.detector.as_mut()
    }

    /// Swaps in a finished render of `style`, and starts one when it's missing or was made for
    /// another frame height.
    fn update_sprites(&mut self, style: &str, h: u32) {
        if let Some((pending_h, rx)) = self.pending.get(style) {
            match rx.try_recv() {
                Ok(Some(sp)) => {
                    let ready = (*pending_h, Arc::new(sp));
                    self.sprites.insert(style.to_string(), ready);
                    self.pending.remove(style);
                }
                Ok(None) | Err(TryRecvError::Disconnected) => {
                    self.pending.remove(style);
                    return; // can't be drawn (built-ins always can): retried next frame
                }
                Err(TryRecvError::Empty) => return,
            }
        }
        if self.sprites.get(style).is_some_and(|(sh, _)| *sh == h) || !exists(style) {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let id = style.to_string();
        std::thread::spawn(move || {
            let sprites = render(&id, h)
                .inspect_err(|e| log::warn!("decoration {id:?} can't be drawn: {e}"))
                .ok();
            let _ = tx.send(sprites);
        });
        self.pending.insert(style.to_string(), (h, rx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(w: usize, h: usize) -> Vec<u8> {
        [128u8, 128, 128, 128].repeat(w * h / 2)
    }

    #[test]
    fn every_builtin_renders() {
        for b in &BUILTIN {
            let s = render(b.id, 720).unwrap();
            assert_eq!(s.levels[0].w, 720, "{}", b.id);
            assert!(s.levels.len() >= 4);
            assert!(
                s.levels[0].px.chunks(4).any(|p| p[3] == 255),
                "{} draws",
                b.id
            );
            assert!(builtin_svg(b.id).is_some() && exists(b.id));
        }
        assert!(!exists("nope"));
        assert_eq!(list().len(), BUILTIN.len());
    }

    /// Bright pixels (luma) in a column range of a YUYV frame.
    fn touched(
        f: &[u8],
        w: usize,
        rows: std::ops::Range<usize>,
        cols: std::ops::Range<usize>,
    ) -> bool {
        rows.into_iter()
            .any(|y| cols.clone().any(|x| f[(y * w + x) * 2] != 128))
    }

    #[test]
    fn follows_the_face_position_size_and_tilt() {
        let (w, h) = (320, 180);
        let sprites = render("sunglasses", h as u32).unwrap();
        let b = builtin("sunglasses").unwrap();
        let pose = Pose {
            x: 100.0,
            y: 60.0,
            eye_dist: 30.0,
            roll: 0.0,
            nose: [100.0, 76.0],
            mouth: [100.0, 92.0],
            // A head 1.25 eye distances round.
            ears: [[62.5, 60.0], [137.5, 60.0]],
            alpha: 1.0,
        };
        let mut f = grey(w, h);
        draw_on_face(&mut f, w, h, &sprites, b, &pose);
        // 2.3 x 30 = 69 px wide, around x = 100: drawn there, nowhere else.
        assert!(touched(&f, w, 50..70, 70..130));
        assert!(!touched(&f, w, 0..h, 140..w));
        assert!(!touched(&f, w, 90..h, 0..w));
        // Dark lenses on the eyes.
        assert!(f[(62 * w + 86) * 2] < 60, "left lens");

        // Tilted by 90°: the glasses stand upright, so they reach far above and below the eyes.
        let mut t = grey(w, h);
        draw_on_face(
            &mut t,
            w,
            h,
            &sprites,
            b,
            &Pose {
                roll: std::f32::consts::FRAC_PI_2,
                // Down the face is now left in the picture.
                nose: [84.0, 60.0],
                mouth: [68.0, 60.0],
                ears: [[100.0, 22.5], [100.0, 97.5]],
                ..pose
            },
        );
        assert!(touched(&t, w, 28..35, 90..110) && touched(&t, w, 85..92, 90..110));
        assert!(!touched(&t, w, 0..h, 140..w));

        // Faded out: nothing.
        let mut n = grey(w, h);
        draw_on_face(&mut n, w, h, &sprites, b, &Pose { alpha: 0.0, ..pose });
        assert_eq!(n, grey(w, h));
    }

    #[test]
    fn the_mustache_follows_the_nose_and_mouth() {
        let (w, h) = (320, 180);
        let sprites = render("mustache", h as u32).unwrap();
        let b = builtin("mustache").unwrap();
        let level = Pose {
            x: 160.0,
            y: 60.0,
            eye_dist: 40.0,
            roll: 0.0,
            nose: [160.0, 84.0],
            mouth: [160.0, 108.0],
            ears: [[110.0, 70.0], [210.0, 70.0]],
            alpha: 1.0,
        };
        // Head tilted back: nose and mouth come up toward the eyes in the picture.
        let back = Pose {
            nose: [160.0, 66.0],
            mouth: [160.0, 80.0],
            ..level
        };
        // The topmost row drawn: just under the nose in both cases.
        let top = |p: &Pose| {
            let mut f = grey(w, h);
            draw_on_face(&mut f, w, h, &sprites, b, p);
            (0..h).find(|&y| touched(&f, w, y..y + 1, 0..w)).unwrap()
        };
        let (t_level, t_back) = (top(&level), top(&back));
        assert!((86..=96).contains(&t_level), "{t_level}");
        assert!((64..=76).contains(&t_back), "{t_back}");
    }

    #[test]
    fn points_round_a_turned_head() {
        let head = |turn: f32| Head {
            c: turn.cos(),
            s: turn.sin(),
            rx: 60.0,
            rz: 75.0,
        };
        // Facing the camera: a point at angle a shows at rx * sin(a).
        for a in [-1.2f32, -0.3, 0.0, 0.8] {
            let (angle, facing) = round_head(60.0 * a.sin(), head(0.0)).unwrap();
            assert!((angle - a).abs() < 1e-3 && (facing - a.cos()).abs() < 1e-3);
        }
        // Turned right by 0.5: the front of the face is at the anchor; the left ear shows at
        // -(rx cos + rz sin); the right side of the head narrows, its edge closer than rx.
        let turned = head(0.5);
        assert!(round_head(0.0, turned).unwrap().0.abs() < 1e-3);
        let ear = -(60.0 * 0.5f32.cos() + 75.0 * 0.5f32.sin());
        let (left, _) = round_head(ear, turned).unwrap();
        assert!((left + std::f32::consts::FRAC_PI_2).abs() < 0.01, "{left}");
        assert!(round_head(20.0, turned).is_some());
        assert_eq!(round_head(40.0, turned), None);
    }

    #[test]
    fn the_beard_wraps_around_a_turned_face() {
        let (w, h) = (320, 180);
        let sprites = render("santa-beard", h as u32).unwrap();
        let b = builtin("santa-beard").unwrap();
        let facing = Pose {
            x: 160.0,
            y: 50.0,
            eye_dist: 40.0,
            roll: 0.0,
            nose: [160.0, 70.0],
            mouth: [160.0, 90.0],
            ears: [[116.0, 62.0], [204.0, 62.0]],
            alpha: 1.0,
        };
        // Turned right: the nose tip, and the mouth, move right.
        let turned = Pose {
            nose: [176.0, 70.0],
            mouth: [168.0, 90.0],
            // The ear turned toward the camera, where a head of the same radius puts it.
            ears: [[108.0, 62.0], [196.0, 62.0]],
            ..facing
        };
        let extent = |p: &Pose| {
            let mut f = grey(w, h);
            draw_on_face(&mut f, w, h, &sprites, b, p);
            let cols: Vec<usize> = (0..w).filter(|&x| touched(&f, w, 0..h, x..x + 1)).collect();
            (
                p.mouth[0] - cols[0] as f32,
                *cols.last().unwrap() as f32 - p.mouth[0],
            )
        };
        let (fl, fr) = extent(&facing);
        assert!((fl - fr).abs() < 4.0, "symmetric: {fl} {fr}");
        let (tl, tr) = extent(&turned);
        assert!(tl > fl + 5.0 && tr < fr - 10.0, "{tl} {tr} vs {fl} {fr}");
        // Round toward the ear turned to the camera, 60 px from the mouth.
        assert!(tl > 50.0 && tl < 68.0, "{tl}");
    }

    #[test]
    fn glasses_and_mustache_turn_with_the_head_at_their_size() {
        let (w, h) = (320, 180);
        let facing = Pose {
            x: 160.0,
            y: 60.0,
            eye_dist: 40.0,
            roll: 0.0,
            nose: [160.0, 80.0],
            mouth: [160.0, 100.0],
            ears: [[112.0, 70.0], [208.0, 70.0]],
            alpha: 1.0,
        };
        // Turned right: the nose tip moves right, the left ear shows further away.
        let turned = Pose {
            nose: [176.0, 80.0],
            ears: [[94.0, 70.0], [190.0, 70.0]],
            ..facing
        };
        for id in ["sunglasses", "mustache"] {
            let sprites = render(id, h as u32).unwrap();
            let b = builtin(id).unwrap();
            let extent = |p: &Pose| {
                let mut f = grey(w, h);
                draw_on_face(&mut f, w, h, &sprites, b, p);
                let cols: Vec<usize> = (0..w).filter(|&x| touched(&f, w, 0..h, x..x + 1)).collect();
                let cx = match b.from {
                    // On the bridge of the nose.
                    FacePoint::Eyes => p.x + (p.nose[0] - p.x) * BRIDGE,
                    FacePoint::NoseToMouth(t) => p.nose[0] + (p.mouth[0] - p.nose[0]) * t,
                };
                (cx - cols[0] as f32, *cols.last().unwrap() as f32 - cx)
            };
            // Facing the camera: the glasses' temples go round to the ears, 48 px away; the
            // mustache is 1.5 eye distances wide.
            let (fl, fr) = extent(&facing);
            let drawn = if id == "sunglasses" { 96.0 } else { 60.0 };
            assert!(
                (fl + fr - drawn).abs() < drawn * 0.1,
                "{id}: {fl} + {fr} vs {drawn}"
            );
            let (tl, tr) = extent(&turned);
            // The side turning away narrows; the other one, seen squarely already, barely grows.
            assert!(
                tl > fl - 1.0 && tr < fr - 3.0,
                "{id}: {tl} {tr} vs {fl} {fr}"
            );
        }
    }

    #[test]
    fn faces_at_the_border_are_clipped() {
        let (w, h) = (320, 180);
        let sprites = render("crown", h as u32).unwrap();
        let b = builtin("crown").unwrap();
        for (x, y) in [(0.0, 0.0), (319.0, 179.0), (-200.0, 90.0), (160.0, 500.0)] {
            let mut f = grey(w, h);
            let pose = Pose {
                x,
                y,
                eye_dist: 80.0,
                roll: 0.7,
                nose: [x, y + 40.0],
                mouth: [x, y + 80.0],
                ears: [[0.0, 0.0]; 2],
                alpha: 1.0,
            };
            draw_on_face(&mut f, w, h, &sprites, b, &pose); // must not panic
        }
    }

    /// Draws every decoration on the faces of a photo, into `target/test-decoration-<id>.png`.
    /// `VCAM_TEST_FACE=photo.jpg cargo test --release decorations -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn decorate_a_photo() -> Result<()> {
        let src = std::env::var("VCAM_TEST_FACE").expect("set VCAM_TEST_FACE");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let img = image::open(&src)?.to_rgb8();
        let (w, h) = (img.width() & !1, img.height() & !1);
        let img = image::imageops::crop_imm(&img, 0, 0, w, h).to_image();
        let env = crate::segment::init_runtime(&root.join(crate::ONNXRUNTIME_LIB))?;
        let mut d = Decorator::new(Some(env), Some(root.join(crate::FACE_MODEL)));
        for b in &BUILTIN {
            let s = DecorationSettings {
                styles: vec![b.id.into()],
                debug: true,
            };
            let mut yuyv = vec![0u8; (w * h * 2) as usize];
            // Loading is asynchronous, and faces fade in: draw until settled.
            for _ in 0..200 {
                crate::effects::composite_to_yuyv(img.as_raw(), None, &mut yuyv);
                d.draw(img.as_raw(), w, h, &mut yuyv, &s);
                std::thread::sleep(Duration::from_millis(10));
            }
            println!("{}: {} faces, {:?}", b.id, d.faces, d.detect_time);
            let rgb: Vec<u8> = yuyv
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let (u, v) = (p[1] as f32 - 128.0, p[3] as f32 - 128.0);
                    [p[0], p[2]].into_iter().flat_map(move |y| {
                        let y = 1.164 * (y as f32 - 16.0);
                        [y + 1.596 * v, y - 0.392 * u - 0.813 * v, y + 2.017 * u]
                            .map(|c| c.clamp(0.0, 255.0) as u8)
                    })
                })
                .collect();
            image::RgbImage::from_raw(w, h, rgb)
                .unwrap()
                .save(root.join(format!("target/test-decoration-{}.png", b.id)))?;
        }
        Ok(())
    }
}
