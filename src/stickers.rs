// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sticker images: the built-in ones (maneki-nekos, plants, desk objects, toys...), plus the
//! user's own images in
//! `<config dir>/stickers/`.
//!
//! An image is named by an id: the built-in names (`classic`, `kuro`...) or the file name of an
//! image in the folder (`my-cat.png`). User images can be SVG, PNG, JPEG, WebP or GIF; animated
//! GIF, WebP and PNG (APNG) play in a loop. The folder is read again each time images are listed,
//! so files can be added, replaced or removed while vcam runs.
//!
//! Images carry tags (the built-in cats start with [`DEFAULT_TAG`], the other built-in images
//! with their own), kept in the settings; a
//! random sticker is picked among the images with one of its tags.
//!
//! The paw beckons when the artwork is an SVG with the same "paw rig" as the built-in cats: a
//! group `<g id="paw" transform="rotate(0 X Y)">` holding the raised paw, rotated around (X, Y).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use resvg::usvg;
use serde::Serialize;
use utoipa::ToSchema;

use crate::persist::OwnerOnly;

/// A built-in image: original vector art in `web/nekos/` (the maneki-nekos) or `web/stickers/`.
struct Builtin {
    id: &'static str,
    /// Display name (English: the web UI translates it).
    name: &'static str,
    svg: &'static str,
    /// Its tags until they're changed in the settings.
    tags: &'static [&'static str],
}

const fn b(
    id: &'static str,
    name: &'static str,
    svg: &'static str,
    tags: &'static [&'static str],
) -> Builtin {
    Builtin {
        id,
        name,
        svg,
        tags,
    }
}

const CAT: &[&str] = &[DEFAULT_TAG];
const PLANT: &[&str] = &["plant"];
const DESK: &[&str] = &["desk"];
const RETRO: &[&str] = &["retro"];
const FUN: &[&str] = &["fun"];
const SEASONAL: &[&str] = &["seasonal"];

/// The built-in images, in their default order: the maneki-nekos (with the paw rig, so they
/// beckon), then the other objects.
const BUILTIN: [Builtin; 30] = [
    b(
        "classic",
        "Classic",
        include_str!("../web/nekos/classic.svg"),
        CAT,
    ),
    b("kuro", "Kuro", include_str!("../web/nekos/kuro.svg"), CAT),
    b("kin", "Kin", include_str!("../web/nekos/kin.svg"), CAT),
    b(
        "sakura",
        "Sakura",
        include_str!("../web/nekos/sakura.svg"),
        CAT,
    ),
    b(
        "chibi",
        "Chibi",
        include_str!("../web/nekos/chibi.svg"),
        CAT,
    ),
    b("neon", "Neon", include_str!("../web/nekos/neon.svg"), CAT),
    b(
        "pixel",
        "Pixel",
        include_str!("../web/nekos/pixel.svg"),
        CAT,
    ),
    b(
        "ukiyo",
        "Ukiyo-e",
        include_str!("../web/nekos/ukiyo.svg"),
        CAT,
    ),
    b(
        "cyber",
        "Cyber",
        include_str!("../web/nekos/cyber.svg"),
        CAT,
    ),
    b(
        "spooky",
        "Spooky",
        include_str!("../web/nekos/spooky.svg"),
        CAT,
    ),
    b(
        "watercolor",
        "Watercolor",
        include_str!("../web/nekos/watercolor.svg"),
        CAT,
    ),
    b(
        "steampunk",
        "Steampunk",
        include_str!("../web/nekos/steampunk.svg"),
        CAT,
    ),
    b(
        "monstera",
        "Monstera",
        include_str!("../web/stickers/monstera.svg"),
        PLANT,
    ),
    b(
        "cactus",
        "Cactus",
        include_str!("../web/stickers/cactus.svg"),
        PLANT,
    ),
    b(
        "bonsai",
        "Bonsai",
        include_str!("../web/stickers/bonsai.svg"),
        PLANT,
    ),
    b("mug", "Mug", include_str!("../web/stickers/mug.svg"), DESK),
    b(
        "books",
        "Books",
        include_str!("../web/stickers/books.svg"),
        DESK,
    ),
    b(
        "globe",
        "Globe",
        include_str!("../web/stickers/globe.svg"),
        DESK,
    ),
    b(
        "lava-lamp",
        "Lava lamp",
        include_str!("../web/stickers/lava-lamp.svg"),
        RETRO,
    ),
    b(
        "radio",
        "Radio",
        include_str!("../web/stickers/radio.svg"),
        RETRO,
    ),
    b(
        "rubber-duck",
        "Rubber duck",
        include_str!("../web/stickers/rubber-duck.svg"),
        FUN,
    ),
    b(
        "rocket",
        "Rocket",
        include_str!("../web/stickers/rocket.svg"),
        FUN,
    ),
    b(
        "robot",
        "Robot",
        include_str!("../web/stickers/robot.svg"),
        FUN,
    ),
    b(
        "christmas-tree",
        "Christmas tree",
        include_str!("../web/stickers/christmas-tree.svg"),
        SEASONAL,
    ),
    b(
        "snowman",
        "Snowman",
        include_str!("../web/stickers/snowman.svg"),
        SEASONAL,
    ),
    b(
        "jack-o-lantern",
        "Jack-o'-lantern",
        include_str!("../web/stickers/jack-o-lantern.svg"),
        SEASONAL,
    ),
    b(
        "easter-eggs",
        "Easter eggs",
        include_str!("../web/stickers/easter-eggs.svg"),
        SEASONAL,
    ),
    b(
        "heart-balloon",
        "Heart balloon",
        include_str!("../web/stickers/heart-balloon.svg"),
        SEASONAL,
    ),
    b(
        "sandcastle",
        "Sandcastle",
        include_str!("../web/stickers/sandcastle.svg"),
        SEASONAL,
    ),
    b(
        "fireworks",
        "Fireworks",
        include_str!("../web/stickers/fireworks.svg"),
        SEASONAL,
    ),
];

pub const DEFAULT_IMAGE: &str = "classic";
/// The maneki-nekos' tag until their tags are changed, and the one a random sticker starts with.
pub const DEFAULT_TAG: &str = "maneki-neko";
/// Name of the user's folder inside the config directory.
pub const FOLDER: &str = "stickers";
/// Where the user's images were kept before stickers (when there was a single maneki-neko).
const LEGACY_FOLDER: &str = "nekos";
/// Largest number of tags on an image or a random sticker, and longest tag.
pub const MAX_TAGS: usize = 20;
pub const MAX_TAG_LEN: usize = 40;
/// User images larger than this are ignored (they're drawn at a few hundred pixels anyway).
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// Largest accepted width or height of a user bitmap.
const MAX_SIDE: u32 = 4096;
/// Limits for animations: frames, and their total decoded size (at their own size).
const MAX_FRAMES: usize = 300;
const MAX_ANIMATION_BYTES: usize = 256 * 1024 * 1024;
const EXTENSIONS: [&str; 6] = ["svg", "png", "jpg", "jpeg", "webp", "gif"];

fn builtin(id: &str) -> Option<&'static Builtin> {
    BUILTIN.iter().find(|b| b.id == id)
}

/// The SVG of a built-in image.
pub fn builtin_svg(id: &str) -> Option<&'static str> {
    builtin(id).map(|b| b.svg)
}

/// The shape of each built-in image (in [`BUILTIN`]'s order), read from its SVG once.
fn builtin_shapes() -> &'static [Shape] {
    static SHAPES: std::sync::OnceLock<Vec<Shape>> = std::sync::OnceLock::new();
    SHAPES.get_or_init(|| BUILTIN.iter().map(|b| svg_shape(b.svg, None)).collect())
}

/// The tags of image `id`: those set in `tags` (the settings' `stickers.tags`), else the default
/// ones (each built-in image's own, none for the user's).
pub fn tags_of(id: &str, tags: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    match tags.get(id) {
        Some(t) => t.clone(),
        None => {
            builtin(id).map_or_else(Vec::new, |b| b.tags.iter().map(|t| t.to_string()).collect())
        }
    }
}

/// A tag as stored: trimmed, lowercase, inner blanks collapsed to one space. `None` if empty or
/// too long.
pub fn normalize_tag(tag: &str) -> Option<String> {
    let t = tag
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (!t.is_empty() && t.chars().count() <= MAX_TAG_LEN).then_some(t)
}

/// Puts the images in the order chosen in the settings (`stickers.order`): those it names
/// first, in that order, then the others in their default order (new images are appended to
/// it, so they come last).
pub fn sort_by_order(images: &mut [StickerImage], order: &[String]) {
    let rank: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    images.sort_by_key(|i| rank.get(i.id.as_str()).copied().unwrap_or(usize::MAX));
}

/// Normalized, sorted, without duplicates; an error if a tag is empty or too long, or there are
/// too many.
pub fn normalize_tags(tags: &[String]) -> Result<Vec<String>, String> {
    let mut out = tags
        .iter()
        .map(|t| {
            normalize_tag(t)
                .ok_or_else(|| format!("tags must be 1 to {MAX_TAG_LEN} characters long"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    out.sort();
    out.dedup();
    if out.len() > MAX_TAGS {
        return Err(format!("at most {MAX_TAGS} tags"));
    }
    Ok(out)
}

/// Moves the user's images from the folder used before stickers (`nekos`) to [`FOLDER`], once.
pub fn migrate_folder(config_dir: &Path) {
    let (old, new) = (config_dir.join(LEGACY_FOLDER), config_dir.join(FOLDER));
    if old.is_dir() && !new.exists() {
        match std::fs::rename(&old, &new) {
            Ok(()) => log::info!("moved {} to {}", old.display(), new.display()),
            Err(e) => log::warn!("could not move {} to {}: {e}", old.display(), new.display()),
        }
    }
}

/// An image that can be shown as a sticker.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct StickerImage {
    /// Value for a sticker's `image`: a built-in name, or the file name of a user image.
    #[schema(example = "classic")]
    pub id: String,
    /// Display name.
    pub name: String,
    /// Where the artwork is served (user images carry a version, so edits show up).
    #[schema(example = "/stickers/classic.svg")]
    pub url: String,
    /// Width / height of the artwork.
    pub aspect: f32,
    /// Whether it can move (`wave`): the built-in images, and SVGs with moving parts (see
    /// [`Rig`]).
    pub waves: bool,
    /// Whether it's an animation (GIF, WebP or PNG), which plays in a loop.
    pub animated: bool,
    /// Whether it comes from the user's folder.
    pub custom: bool,
    /// Its tags (see `stickers.tags` in the configuration).
    #[schema(example = json!(["maneki-neko"]))]
    pub tags: Vec<String>,
}

/// The available images and where users can add their own.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StickerLibrary {
    /// The folder read for user images (`<config dir>/stickers`), `null` if there is no config
    /// directory. It may not exist yet.
    pub folder: Option<String>,
    /// The built-in images first, then the user's by name.
    pub images: Vec<StickerImage>,
    /// Every tag in use, sorted.
    pub tags: Vec<String>,
}

/// Loaded artwork, ready to render.
pub enum Art {
    Svg {
        text: String,
        /// What moves, for an animated SVG (see [`Rig`]).
        rig: Option<Rig>,
    },
    /// Straight (not premultiplied) RGBA.
    Raster(image::RgbaImage),
    /// Frames (straight RGBA, all the same size) with how long each is shown.
    Animated(Vec<(image::RgbaImage, Duration)>),
}

/// What a listing shows about artwork.
struct Shape {
    aspect: f32,
    waves: bool,
    animated: bool,
}

/// How a maneki-neko's paw beckons: frames per cycle, cycle length, and how far it swings
/// (toward the face).
const PAW_FRAMES: usize = 20;
const PAW_SECONDS: f32 = 1.4;
const PAW_DEGREES: f32 = 16.0;
/// Limits for an SVG's animation: moving parts, frames, and cycle length.
const MAX_PARTS: usize = 64;
const MAX_RIG_FRAMES: usize = 32;
const RIG_SECONDS: std::ops::RangeInclusive<f32> = 0.2..=10.0;
const MAX_SPEED: u32 = 8;

/// The moving parts of an animated SVG, played in a loop.
///
/// A part is an element with a `data-anim` attribute, whose `transform` (or `opacity`, for
/// `fade`) attribute is rewritten in each frame:
///
/// - `rotate A1 A2 CX CY`: turned by A1 to A2 degrees (clockwise) around (CX, CY);
/// - `move X1 Y1 X2 Y2`: moved by (X1, Y1) to (X2, Y2);
/// - `scale S1 S2 CX CY`: scaled by S1 to S2 around (CX, CY);
/// - `fade O1 O2`: opacity from O1 to O2.
///
/// Each value goes smoothly from the first to the second and back once per cycle; `@P` delays a
/// part by P cycles (0 to 1), `xN` makes it go N times per cycle. `data-anim-seconds` on the
/// root element sets the cycle's length (default 1.4 s). The maneki-nekos' rig, a group
/// `<g id="paw" transform="rotate(0 X Y)">`, is also understood: the paw beckons.
pub struct Rig {
    parts: Vec<Part>,
    /// One cycle, and how many frames it's drawn in.
    pub seconds: f32,
    pub frames: usize,
}

struct Part {
    /// Byte range of the attribute (`transform="..."` or `opacity="..."`) to rewrite.
    range: std::ops::Range<usize>,
    motion: Motion,
    speed: u32,
    phase: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Rotate {
        from: f32,
        to: f32,
        cx: f32,
        cy: f32,
    },
    Move {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    Scale {
        from: f32,
        to: f32,
        cx: f32,
        cy: f32,
    },
    Fade {
        from: f32,
        to: f32,
    },
}

impl Part {
    /// The attribute at time `t` (0 to 1, the cycle's start to its end).
    fn attribute(&self, t: f32) -> String {
        // 0 at the start, 1 halfway, back to 0: smooth at both ends.
        let k = (1.0 - ((self.speed as f32 * t + self.phase) * std::f32::consts::TAU).cos()) / 2.0;
        let mix = |a: f32, b: f32| a + (b - a) * k;
        match self.motion {
            Motion::Rotate { from, to, cx, cy } => {
                format!("transform=\"rotate({:.3} {cx} {cy})\"", mix(from, to))
            }
            Motion::Move { x1, y1, x2, y2 } => {
                format!(
                    "transform=\"translate({:.3} {:.3})\"",
                    mix(x1, x2),
                    mix(y1, y2)
                )
            }
            Motion::Scale { from, to, cx, cy } => format!(
                "transform=\"translate({cx} {cy}) scale({:.4}) translate({} {})\"",
                mix(from, to),
                -cx,
                -cy
            ),
            Motion::Fade { from, to } => format!("opacity=\"{:.3}\"", mix(from, to)),
        }
    }
}

impl Rig {
    /// The SVG `text` (the one the rig was found in) as drawn in frame `i` of [`Rig::frames`].
    pub fn frame(&self, text: &str, i: usize) -> String {
        let t = i as f32 / self.frames as f32;
        let mut out = String::with_capacity(text.len() + 64 * self.parts.len());
        let mut at = 0;
        for p in &self.parts {
            out.push_str(&text[at..p.range.start]);
            out.push_str(&p.attribute(t));
            at = p.range.end;
        }
        out.push_str(&text[at..]);
        out
    }
}

/// Whether byte `pos` of `svg` is inside a comment.
fn in_comment(svg: &str, pos: usize) -> bool {
    let before = &svg[..pos];
    before
        .rfind("<!--")
        .is_some_and(|open| before.rfind("-->").is_none_or(|close| close < open))
}

/// The tag around byte `pos`: its start and end (the `>`).
fn tag_around(svg: &str, pos: usize) -> Option<(usize, usize)> {
    let start = svg[..pos].rfind('<')?;
    let end = pos + svg[pos..].find('>')?;
    Some((start, end))
}

/// The byte range of attribute `name="..."` in `svg[start..end]` (a tag), and its value.
fn attribute<'a>(
    svg: &'a str,
    start: usize,
    end: usize,
    name: &str,
) -> Option<(std::ops::Range<usize>, &'a str)> {
    let tag = &svg[start..end];
    let key = format!("{name}=\"");
    let at = tag.match_indices(&key).find_map(|(i, _)| {
        // A whole attribute name, not the end of a longer one (`data-anim-transform`).
        tag[..i].ends_with(|c: char| c.is_whitespace()).then_some(i)
    })?;
    let value_start = at + key.len();
    let value_len = tag[value_start..].find('"')?;
    Some((
        start + at..start + value_start + value_len + 1,
        &tag[value_start..value_start + value_len],
    ))
}

/// The numbers in `s`, split by blanks or commas.
fn numbers(s: &str) -> Option<Vec<f32>> {
    s.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<f32>().ok().filter(|v| v.is_finite()))
        .collect()
}

/// A `data-anim` value: the motion, speed and phase.
fn parse_motion(spec: &str) -> Option<(Motion, u32, f32)> {
    let mut words = spec.split_whitespace();
    let kind = words.next()?;
    let (mut nums, mut speed, mut phase) = (Vec::new(), 1, 0.0);
    for w in words {
        if let Some(p) = w.strip_prefix('@') {
            phase = p.parse::<f32>().ok().filter(|p| (0.0..=1.0).contains(p))?;
        } else if let Some(n) = w.strip_prefix('x') {
            speed = n
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=MAX_SPEED).contains(n))?;
        } else {
            nums.push(w.parse::<f32>().ok().filter(|v| v.is_finite())?);
        }
    }
    let motion = match (kind, &nums[..]) {
        ("rotate", &[from, to, cx, cy]) => Motion::Rotate { from, to, cx, cy },
        ("move", &[x1, y1, x2, y2]) => Motion::Move { x1, y1, x2, y2 },
        ("scale", &[from, to, cx, cy]) if from >= 0.0 && to >= 0.0 => {
            Motion::Scale { from, to, cx, cy }
        }
        ("fade", &[from, to]) if (0.0..=1.0).contains(&from) && (0.0..=1.0).contains(&to) => {
            Motion::Fade { from, to }
        }
        _ => return None,
    };
    Some((motion, speed, phase))
}

/// The moving parts of `svg`, if any (see [`Rig`]). Parts that can't be understood are skipped.
fn find_rig(svg: &str) -> Option<Rig> {
    let mut parts = Vec::new();
    for (pos, _) in svg.match_indices("data-anim=\"") {
        if parts.len() >= MAX_PARTS || in_comment(svg, pos) {
            continue;
        }
        let Some((start, end)) = tag_around(svg, pos) else {
            continue;
        };
        let Some((_, spec)) = attribute(svg, start, end, "data-anim") else {
            continue;
        };
        let Some((motion, speed, phase)) = parse_motion(spec) else {
            log::warn!("SVG sticker: ignoring data-anim=\"{spec}\" (not understood)");
            continue;
        };
        let target = if matches!(motion, Motion::Fade { .. }) {
            "opacity"
        } else {
            "transform"
        };
        match attribute(svg, start, end, target) {
            Some((range, _)) => parts.push(Part {
                range,
                motion,
                speed,
                phase,
            }),
            None => log::warn!("SVG sticker: data-anim=\"{spec}\" needs a {target} attribute"),
        }
    }
    // The maneki-nekos' paw.
    if let Some(paw) = svg
        .match_indices(r#"id="paw""#)
        .find_map(|(id, _)| paw_at(svg, id))
    {
        parts.push(paw);
    }
    if parts.is_empty() {
        return None;
    }
    parts.sort_by_key(|p| p.range.start);
    parts.dedup_by_key(|p| p.range.start);
    let seconds = svg
        .match_indices("data-anim-seconds=\"")
        .find(|(pos, _)| !in_comment(svg, *pos))
        .and_then(|(pos, _)| {
            let (start, end) = tag_around(svg, pos)?;
            let (_, v) = attribute(svg, start, end, "data-anim-seconds")?;
            v.trim().parse::<f32>().ok()
        })
        .filter(|s| RIG_SECONDS.contains(s))
        .unwrap_or(PAW_SECONDS);
    let frames = ((seconds / PAW_SECONDS * PAW_FRAMES as f32).round() as usize)
        .clamp(PAW_FRAMES, MAX_RIG_FRAMES);
    Some(Rig {
        parts,
        seconds,
        frames,
    })
}

/// The paw of `<... id="paw" ... transform="rotate(0 X Y)" ...>` at byte `id` (`id="paw"` may
/// also appear in comments).
fn paw_at(svg: &str, id: usize) -> Option<Part> {
    if in_comment(svg, id) {
        return None;
    }
    let (start, end) = tag_around(svg, id)?;
    if attribute(svg, start, end, "data-anim").is_some() {
        return None; // animated its own way
    }
    let (range, value) = attribute(svg, start, end, "transform")?;
    let args = value.trim().strip_prefix("rotate(")?.strip_suffix(')')?;
    let [angle, cx, cy] = numbers(args)?[..] else {
        return None;
    };
    (angle == 0.0).then_some(Part {
        range,
        motion: Motion::Rotate {
            from: 0.0,
            to: PAW_DEGREES,
            cx,
            cy,
        },
        speed: 1,
        phase: 0.0,
    })
}

/// The shape of SVG artwork: its aspect (1 if it can't be read) and whether it's animated (see
/// [`Rig`]).
fn svg_shape(svg: &str, dir: Option<&Path>) -> Shape {
    let size = usvg::Tree::from_str(svg, &svg_options(dir))
        .map(|t| t.size())
        .ok();
    Shape {
        aspect: size.map_or(1.0, |s| s.width() / s.height()),
        waves: find_rig(svg).is_some(),
        animated: false,
    }
}

fn svg_options(dir: Option<&Path>) -> usvg::Options<'static> {
    usvg::Options {
        // Lets a user SVG reference images next to it.
        resources_dir: dir.map(Path::to_path_buf),
        ..Default::default()
    }
}

/// The built-in images and the user's folder.
#[derive(Clone, Debug)]
pub struct Library {
    dir: Option<PathBuf>,
}

impl Library {
    /// `dir` is the user's folder (`<config dir>/nekos`), if any.
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// The file of a user image, if `id` is a valid image file name (the file may not exist).
    pub fn custom_path(&self, id: &str) -> Option<PathBuf> {
        let dir = self.dir.as_ref()?;
        is_image_file_name(id).then(|| dir.join(id))
    }

    /// Whether `id` names a built-in image or an existing user image.
    pub fn exists(&self, id: &str) -> bool {
        builtin_svg(id).is_some() || self.custom_path(id).is_some_and(|p| p.is_file())
    }

    /// When a user image was last changed (`None` for built-ins and missing files).
    pub fn modified(&self, id: &str) -> Option<SystemTime> {
        let p = self.custom_path(id)?;
        std::fs::metadata(p).and_then(|m| m.modified()).ok()
    }

    /// A random image with one of `wanted` tags, not `disabled`, preferably not one of `avoid`
    /// (the image shown and those of the other stickers), never `current`. `None` if there is
    /// none.
    pub fn random_image(
        &self,
        wanted: &[String],
        tags: &BTreeMap<String, Vec<String>>,
        disabled: &[String],
        current: &str,
        avoid: &[String],
    ) -> Option<String> {
        let ids: Vec<String> = self
            .list(tags)
            .images
            .into_iter()
            .filter(|i| {
                i.id != current
                    && !disabled.contains(&i.id)
                    && i.tags.iter().any(|t| wanted.contains(t))
            })
            .map(|i| i.id)
            .collect();
        let fresh: Vec<&String> = ids.iter().filter(|id| !avoid.contains(id)).collect();
        let pool: Vec<&String> = if fresh.is_empty() {
            ids.iter().collect()
        } else {
            fresh
        };
        if pool.is_empty() {
            return None;
        }
        // A fresh randomly-seeded hasher is random enough to pick an image.
        use std::hash::{BuildHasher, Hasher};
        let r = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        Some(pool[(r % pool.len() as u64) as usize].clone())
    }

    /// The first image (in listing order) that isn't `disabled`; the default one if they all
    /// are.
    pub fn first_enabled(&self, disabled: &[String], order: &[String]) -> String {
        let mut images = self.list(&BTreeMap::new()).images;
        sort_by_order(&mut images, order);
        images
            .into_iter()
            .map(|i| i.id)
            .find(|id| !disabled.contains(id))
            .unwrap_or_else(|| DEFAULT_IMAGE.into())
    }

    /// The built-in images first, then the user's by name, with their `tags` (the settings'
    /// `stickers.tags`). Unusable files are skipped (and logged). See [`sort_by_order`] for the
    /// order chosen in the settings.
    pub fn list(&self, tags: &BTreeMap<String, Vec<String>>) -> StickerLibrary {
        let mut images: Vec<StickerImage> = BUILTIN
            .iter()
            .zip(builtin_shapes())
            .map(|(b, shape)| StickerImage {
                id: b.id.into(),
                name: b.name.into(),
                url: format!("/stickers/{}.svg", b.id),
                aspect: shape.aspect,
                waves: shape.waves,
                animated: false,
                custom: false,
                tags: Vec::new(),
            })
            .collect();
        let mut custom = Vec::new();
        if let Some(dir) = &self.dir
            && let Ok(entries) = std::fs::read_dir(dir)
        {
            for entry in entries.flatten() {
                let Some(id) = entry.file_name().to_str().map(String::from) else {
                    continue;
                };
                if self.custom_path(&id).is_none() || !entry.path().is_file() {
                    continue;
                }
                // Only what's needed to list it: animations aren't decoded here.
                match self.probe(&id) {
                    Ok(shape) => custom.push(self.info(&id, &shape)),
                    Err(e) => log::warn!("sticker {}: {e}", entry.path().display()),
                }
            }
        }
        custom.sort_by_key(|n| n.name.to_lowercase());
        images.extend(custom);
        for i in &mut images {
            i.tags = tags_of(&i.id, tags);
        }
        let mut all: Vec<String> = images.iter().flat_map(|i| i.tags.clone()).collect();
        // Tags only set on random stickers' images that are gone still count as known.
        all.extend(tags.values().flatten().cloned());
        all.sort();
        all.dedup();
        StickerLibrary {
            folder: self.dir.as_ref().map(|d| d.display().to_string()),
            images,
            tags: all,
        }
    }

    fn shape(&self, art: &Art) -> Shape {
        let ratio = |img: &image::RgbaImage| img.width() as f32 / img.height() as f32;
        match art {
            Art::Svg { text, rig } => Shape {
                waves: rig.is_some(),
                ..svg_shape(text, self.dir())
            },
            Art::Raster(img) => Shape {
                aspect: ratio(img),
                waves: false,
                animated: false,
            },
            Art::Animated(frames) => Shape {
                aspect: ratio(&frames[0].0),
                waves: false,
                animated: true,
            },
        }
    }

    /// A user image's shape, without decoding all of an animation.
    fn probe(&self, id: &str) -> Result<Shape, String> {
        let (bytes, svg) = self.read_custom(id)?;
        if svg {
            return Ok(self.shape(&self.decode(bytes, true)?));
        }
        let (format, w, h) = raster_size(&bytes)?;
        let animated = animation_frames(&bytes, format)?.is_some_and(|f| f.take(2).count() > 1);
        Ok(Shape {
            aspect: w as f32 / h as f32,
            waves: false,
            animated,
        })
    }

    fn info(&self, id: &str, shape: &Shape) -> StickerImage {
        let Shape {
            aspect,
            waves,
            animated,
        } = *shape;
        let version = self
            .modified(id)
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis());
        let name = Path::new(id)
            .file_stem()
            .map_or(id.into(), |s| s.to_string_lossy().into_owned());
        StickerImage {
            id: id.into(),
            name,
            url: format!("/stickers/custom/{}?v={version}", url_escape(id)),
            aspect,
            waves,
            animated,
            custom: true,
            tags: Vec::new(),
        }
    }

    /// Loads (and validates) an image's artwork.
    pub fn load(&self, id: &str) -> Result<Art, String> {
        if let Some(svg) = builtin_svg(id) {
            return Ok(Art::Svg {
                text: svg.into(),
                rig: find_rig(svg),
            });
        }
        let (bytes, svg) = self.read_custom(id)?;
        self.decode(bytes, svg)
    }

    /// A user image's bytes, and whether it's an SVG.
    fn read_custom(&self, id: &str) -> Result<(Vec<u8>, bool), String> {
        let path = self
            .custom_path(id)
            .ok_or_else(|| format!("no sticker image named {id:?}"))?;
        let meta = std::fs::metadata(&path).map_err(|e| format!("can't read it: {e}"))?;
        if meta.len() > MAX_FILE_BYTES {
            return Err(format!(
                "too large ({} MB, at most {} MB)",
                meta.len() / 1_000_000,
                MAX_FILE_BYTES / 1_000_000
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("can't read it: {e}"))?;
        Ok((bytes, extension(id) == Some("svg")))
    }

    /// Decodes and validates artwork.
    fn decode(&self, bytes: Vec<u8>, svg: bool) -> Result<Art, String> {
        if svg {
            let text = String::from_utf8(bytes).map_err(|_| "not a UTF-8 SVG file".to_string())?;
            let tree = usvg::Tree::from_str(&text, &svg_options(self.dir()))
                .map_err(|e| format!("not a valid SVG: {e}"))?;
            if tree.size().width() <= 0.0 || tree.size().height() <= 0.0 {
                return Err("the SVG has no size".into());
            }
            let rig = find_rig(&text);
            return Ok(Art::Svg { text, rig });
        }
        let (format, _, _) = raster_size(&bytes)?;
        let bad = |e: image::ImageError| format!("not a supported image: {e}");
        if let Some(frames) = animation_frames(&bytes, format)? {
            let mut out = Vec::new();
            let mut total = 0;
            for frame in frames {
                let frame = frame.map_err(bad)?;
                let (num, den) = frame.delay().numer_denom_ms();
                // Like browsers: very short delays (0 or 10 ms) mean 100 ms.
                let ms = num.checked_div(den).unwrap_or(100);
                let delay = Duration::from_millis(if ms < 20 { 100 } else { ms as u64 });
                let img = frame.into_buffer();
                total += img.as_raw().len();
                if out.len() >= MAX_FRAMES || total > MAX_ANIMATION_BYTES {
                    return Err(format!(
                        "animation too long or too large (at most {MAX_FRAMES} frames, {} MB \
                         decoded)",
                        MAX_ANIMATION_BYTES / 1024 / 1024
                    ));
                }
                out.push((img, delay));
            }
            match out.len() {
                0 => return Err("the animation has no frames".into()),
                1 => return Ok(Art::Raster(out.pop().unwrap().0)),
                _ => return Ok(Art::Animated(out)),
            }
        }
        let img = image::load_from_memory_with_format(&bytes, format).map_err(bad)?;
        Ok(Art::Raster(img.to_rgba8()))
    }

    /// Adds an uploaded image to the folder (created if needed) under a free name based on
    /// `name`, after checking that it can be drawn. Returns the new image (without tags).
    pub fn add(&self, name: &str, bytes: Vec<u8>) -> Result<StickerImage, String> {
        let dir = self
            .dir
            .as_ref()
            .ok_or("there is no config directory to keep the image in")?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(format!(
                "too large (at most {} MB)",
                MAX_FILE_BYTES / 1_000_000
            ));
        }
        let svg = sniff_svg(&bytes);
        let ext = if svg {
            "svg"
        } else {
            match image::guess_format(&bytes) {
                Ok(image::ImageFormat::Png) => "png",
                Ok(image::ImageFormat::Jpeg) => "jpg",
                Ok(image::ImageFormat::WebP) => "webp",
                Ok(image::ImageFormat::Gif) => "gif",
                _ => return Err("not an SVG, PNG, JPEG, WebP or GIF image".into()),
            }
        };
        let art = self.decode(bytes.clone(), svg)?;
        let shape = self.shape(&art);
        // A clean file name: the uploaded name's stem, with the extension of the actual format.
        let stem: String = Path::new(name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
            .chars()
            .map(|c| {
                if c.is_control() || "/\\:*?\"<>|".contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let stem = stem
            .trim()
            .trim_start_matches('.')
            .chars()
            .take(100)
            .collect::<String>();
        let stem = if stem.is_empty() {
            "sticker".to_string()
        } else {
            stem
        };
        let same_ext = extension(name).is_some_and(|e| e == ext || (e == "jpeg" && ext == "jpg"));
        let ext = if same_ext {
            Path::new(name)
                .extension()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        } else {
            ext.to_string()
        };
        std::fs::DirBuilder::new()
            .recursive(true)
            .owner_only()
            .create(dir)
            .map_err(|e| format!("can't create {}: {e}", dir.display()))?;
        // Never overwrite: "cat.png", then "cat (2).png"...
        for n in 1..1000 {
            let id = if n == 1 {
                format!("{stem}.{ext}")
            } else {
                format!("{stem} ({n}).{ext}")
            };
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .owner_only()
                .open(dir.join(&id));
            match file {
                Ok(mut f) => {
                    use std::io::Write;
                    if let Err(e) = f.write_all(&bytes).and_then(|_| f.sync_all()) {
                        let _ = std::fs::remove_file(dir.join(&id));
                        return Err(format!("can't save it: {e}"));
                    }
                    return Ok(self.info(&id, &shape));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("can't save it: {e}")),
            }
        }
        Err("too many files with that name".into())
    }

    /// Deletes a user image. Built-in images can't be removed.
    pub fn remove(&self, id: &str) -> Result<(), RemoveError> {
        if builtin_svg(id).is_some() {
            return Err(RemoveError::BuiltIn);
        }
        let path = self.custom_path(id).ok_or(RemoveError::NotFound)?;
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(RemoveError::NotFound),
            Err(e) => Err(RemoveError::Io(e.to_string())),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum RemoveError {
    BuiltIn,
    NotFound,
    Io(String),
}

/// Whether the bytes look like an SVG document (XML text with an `<svg` element).
fn sniff_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    let t = text.trim_start_matches('\u{feff}').trim_start();
    t.starts_with('<') && text.contains("<svg")
}

/// A bitmap's format and size, checked against the limits.
fn raster_size(bytes: &[u8]) -> Result<(image::ImageFormat, u32, u32), String> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let format = reader
        .format()
        .ok_or("not a supported image (SVG, PNG, JPEG, WebP or GIF)")?;
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| format!("not a supported image: {e}"))?;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!(
            "{w}x{h} pixels: at most {MAX_SIDE}x{MAX_SIDE} are accepted"
        ));
    }
    Ok((format, w, h))
}

/// The frames of an animated GIF, WebP or PNG (APNG); `None` for other images. A GIF may
/// still have a single frame.
fn animation_frames(
    bytes: &[u8],
    format: image::ImageFormat,
) -> Result<Option<image::Frames<'_>>, String> {
    use image::AnimationDecoder;
    use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
    use std::io::Cursor;
    let bad = |e: image::ImageError| format!("not a supported image: {e}");
    Ok(match format {
        image::ImageFormat::Gif => Some(
            GifDecoder::new(Cursor::new(bytes))
                .map_err(bad)?
                .into_frames(),
        ),
        image::ImageFormat::WebP => {
            let d = WebPDecoder::new(Cursor::new(bytes)).map_err(bad)?;
            d.has_animation().then(|| d.into_frames())
        }
        image::ImageFormat::Png => {
            let d = PngDecoder::new(Cursor::new(bytes)).map_err(bad)?;
            if d.is_apng().map_err(bad)? {
                Some(d.apng().map_err(bad)?.into_frames())
            } else {
                None
            }
        }
        _ => None,
    })
}

/// Whether `id` can be the file name of a user image: a plain file name (no folder) with a
/// supported extension.
pub fn is_image_file_name(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && !id.starts_with('.')
        && !id.contains(['/', '\\', '\0'])
        && extension(id).is_some()
}

/// The lowercase extension of a supported image file name.
fn extension(name: &str) -> Option<&'static str> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    EXTENSIONS.into_iter().find(|e| *e == ext)
}

/// The content type of a user image file.
pub fn content_type(name: &str) -> &'static str {
    match extension(name) {
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "application/octet-stream",
    }
}

/// Percent-encodes a file name for a URL path segment.
fn url_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::persist::testutil::TempDir;

    pub(crate) const RIGGED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50" width="100" height="50">
  <rect width="60" height="50" fill="#0a0"/>
  <g id="paw" transform="rotate(0, 80 10)"><rect x="70" y="0" width="20" height="20" fill="#a00"/></g>
</svg>"##;

    pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 255, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    /// A 2-frame animated GIF, `w x h`: red then green, 50 ms and 200 ms.
    pub(crate) fn gif(w: u16, h: u16) -> Vec<u8> {
        use image::codecs::gif::{GifEncoder, Repeat};
        use image::{Delay, Frame, Rgba, RgbaImage};
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            enc.set_repeat(Repeat::Infinite).unwrap();
            for (color, ms) in [([255, 0, 0, 255], 50), ([0, 255, 0, 255], 200)] {
                let img = RgbaImage::from_pixel(w.into(), h.into(), Rgba(color));
                enc.encode_frame(Frame::from_parts(
                    img,
                    0,
                    0,
                    Delay::from_numer_denom_ms(ms, 1),
                ))
                .unwrap();
            }
        }
        out
    }

    #[test]
    fn animated_gifs_keep_their_frames_and_timing() {
        let dir = TempDir::new("nekos-gif");
        std::fs::create_dir_all(&dir.0).unwrap();
        let lib = Library::new(Some(dir.0.clone()));
        let info = lib.add("dance.gif", gif(30, 10)).unwrap();
        assert!(info.animated && !info.waves);
        assert_eq!(info.aspect, 3.0);
        let listed = lib
            .list(&BTreeMap::new())
            .images
            .into_iter()
            .find(|s| s.id == "dance.gif")
            .unwrap();
        assert_eq!(listed, info);
        let Ok(Art::Animated(frames)) = lib.load("dance.gif") else {
            panic!("an animation");
        };
        let delays: Vec<u128> = frames.iter().map(|f| f.1.as_millis()).collect();
        assert_eq!(delays, [50, 200]);
        assert_eq!(frames[1].0.get_pixel(0, 0).0, [0, 255, 0, 255]);
        // A still PNG is not animated.
        assert!(!lib.add("still.png", png(4, 4)).unwrap().animated);
    }

    #[test]
    fn paw_rig_is_found_and_rotated() {
        let rig = find_rig(RIGGED).unwrap();
        assert_eq!((rig.frames, rig.seconds), (PAW_FRAMES, PAW_SECONDS));
        assert_eq!(
            rig.parts[0].motion,
            Motion::Rotate {
                from: 0.0,
                to: PAW_DEGREES,
                cx: 80.0,
                cy: 10.0
            }
        );
        assert!(
            rig.frame(RIGGED, 0)
                .contains(r#"<g id="paw" transform="rotate(0.000 80 10)">"#)
        );
        assert!(
            rig.frame(RIGGED, PAW_FRAMES / 2)
                .contains(r#"<g id="paw" transform="rotate(16.000 80 10)">"#)
        );
        for b in &BUILTIN {
            // Every built-in image moves: the cats' paw beckons, the objects have their own.
            let rig = find_rig(b.svg).unwrap_or_else(|| panic!("{} is animated", b.id));
            let paw = rig.parts.iter().any(|p| {
                p.motion
                    == Motion::Rotate {
                        from: 0.0,
                        to: PAW_DEGREES,
                        cx: 70.0,
                        cy: 168.0,
                    }
            });
            assert_eq!(paw, b.tags == CAT, "{}", b.id);
            // Every frame can be drawn.
            for i in [0, rig.frames / 3, rig.frames / 2] {
                let svg = rig.frame(b.svg, i);
                assert!(
                    usvg::Tree::from_str(&svg, &svg_options(None)).is_ok(),
                    "{}",
                    b.id
                );
            }
        }
        assert!(find_rig(r#"<svg><g id="paw"><rect/></g></svg>"#).is_none());
        assert!(find_rig(r#"<svg><g id="paw" transform="rotate(5 1 2)"/></svg>"#).is_none());
        assert!(
            find_rig(r#"<svg><!-- <g id="paw" transform="rotate(0 1 2)"/> --></svg>"#).is_none()
        );
    }

    #[test]
    fn animated_parts() {
        let svg = r#"<svg data-anim-seconds="2.24" width="10" height="10">
  <!-- data-anim="move 0 0 1 1" in a comment is ignored -->
  <g data-anim="rotate -5 5 3 4 @0.5" transform="rotate(0 3 4)"><rect/></g>
  <g data-anim="move 0 0 2 -4 x2" transform=""><rect/></g>
  <circle data-anim="fade 1 0.2" opacity="1" data-anim-transform="x"/>
  <g data-anim="scale 1 1.5 5 5" transform="translate(0 0)"/>
  <g data-anim="spin 1 2" transform=""/>
  <g data-anim="fade 1 0.5"/>
</svg>"#;
        let rig = find_rig(svg).unwrap();
        assert_eq!(
            rig.parts.len(),
            4,
            "the unknown motion and the missing opacity are skipped"
        );
        // 1.6 times as long as the paw's cycle: 1.6 times the frames.
        assert_eq!((rig.seconds, rig.frames), (2.24, 32));
        let start = rig.frame(svg, 0);
        assert!(
            start.contains(r#"transform="rotate(5.000 3 4)""#),
            "{start}"
        ); // half a cycle late
        assert!(start.contains(r#"transform="translate(0.000 0.000)""#));
        assert!(start.contains(r#"opacity="1.000" data-anim-transform="x""#));
        assert!(start.contains(r#"transform="translate(5 5) scale(1.0000) translate(-5 -5)""#));
        let quarter = rig.frame(svg, rig.frames / 4);
        // x2: halfway through its own cycle.
        assert!(
            quarter.contains(r#"transform="translate(2.000 -4.000)""#),
            "{quarter}"
        );
        let half = rig.frame(svg, rig.frames / 2);
        assert!(half.contains(r#"transform="rotate(-5.000 3 4)""#));
        assert!(half.contains(r#"opacity="0.200""#));
        assert!(half.contains(r#"scale(1.5000)"#));
        assert_eq!(rig.frame(svg, rig.frames), start, "a loop");
        // Out of range: the default cycle; nothing that moves: no rig.
        assert_eq!(
            find_rig(r#"<svg data-anim-seconds="99"><g data-anim="fade 0 1" opacity="0"/></svg>"#)
                .unwrap()
                .seconds,
            PAW_SECONDS
        );
        assert!(find_rig(r#"<svg><rect/></svg>"#).is_none());
        assert!(parse_motion("fade 0 2").is_none());
        assert!(parse_motion("rotate 0 1 2 3 x0").is_none());
        assert!(parse_motion("rotate 0 1 2 3 @2").is_none());
        assert!(parse_motion("move 0 0 1").is_none());
    }

    #[test]
    fn lists_builtins_and_valid_user_images() {
        let dir = TempDir::new("nekos");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("Rigged.svg"), RIGGED).unwrap();
        std::fs::write(
            dir.0.join("plain.svg"),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"/>"#,
        )
        .unwrap();
        std::fs::write(dir.0.join("blue cat.PNG"), png(40, 20)).unwrap();
        std::fs::write(dir.0.join("broken.png"), b"not a png").unwrap();
        std::fs::write(dir.0.join("notes.txt"), b"hello").unwrap();
        std::fs::write(dir.0.join(".hidden.png"), png(4, 4)).unwrap();
        let lib = Library::new(Some(dir.0.clone()));
        let list = lib.list(&BTreeMap::new());
        let ids: Vec<&str> = list.images.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "classic",
                "kuro",
                "kin",
                "sakura",
                "chibi",
                "neon",
                "pixel",
                "ukiyo",
                "cyber",
                "spooky",
                "watercolor",
                "steampunk",
                "monstera",
                "cactus",
                "bonsai",
                "mug",
                "books",
                "globe",
                "lava-lamp",
                "radio",
                "rubber-duck",
                "rocket",
                "robot",
                "christmas-tree",
                "snowman",
                "jack-o-lantern",
                "easter-eggs",
                "heart-balloon",
                "sandcastle",
                "fireworks",
                "blue cat.PNG",
                "plain.svg",
                "Rigged.svg"
            ]
        );
        let get = |id: &str| list.images.iter().find(|s| s.id == id).unwrap();
        assert!(get("Rigged.svg").waves && get("Rigged.svg").custom);
        assert_eq!(get("Rigged.svg").aspect, 2.0);
        assert!(!get("plain.svg").waves);
        assert_eq!(get("plain.svg").aspect, 0.5);
        assert_eq!(get("blue cat.PNG").aspect, 2.0);
        assert!(
            get("blue cat.PNG")
                .url
                .starts_with("/stickers/custom/blue%20cat.PNG?v=")
        );
        assert!(get("classic").waves && !get("classic").custom);
        assert!((get("classic").aspect - 230.0 / 250.0).abs() < 1e-6);
        assert!(get("radio").waves && !get("radio").custom);
        assert!((get("radio").aspect - 250.0 / 210.0).abs() < 1e-6);

        assert!(lib.exists("kuro") && lib.exists("plain.svg"));
        assert!(!lib.exists("missing.png") && !lib.exists("../settings.json"));
        assert!(lib.custom_path("../x.png").is_none());
        assert!(lib.custom_path("notes.txt").is_none());
        assert!(matches!(lib.load("blue cat.PNG"), Ok(Art::Raster(i)) if i.width() == 40));
        assert!(lib.load("broken.png").is_err());
        // Uploads: validated, renamed after their real format, never overwriting.
        let added = lib.add("../evil/blue cat.jpeg", png(10, 30)).unwrap();
        assert_eq!(added.id, "blue cat.png");
        assert!((added.aspect - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(
            lib.add("blue cat.png", png(2, 2)).unwrap().id,
            "blue cat (2).png"
        );
        assert_eq!(
            lib.add("", RIGGED.as_bytes().to_vec()).unwrap().id,
            "sticker.svg"
        );
        assert!(lib.add("x.png", b"garbage".to_vec()).is_err());
        assert!(lib.add("x.svg", b"<svg nope".to_vec()).is_err());
        assert!(!dir.0.join("x.png").exists() && !dir.0.join("x.svg").exists());
        assert_eq!(lib.remove("blue cat (2).png"), Ok(()));
        assert_eq!(lib.remove("blue cat (2).png"), Err(RemoveError::NotFound));
        assert_eq!(lib.remove("classic"), Err(RemoveError::BuiltIn));
        assert_eq!(lib.remove("../settings.json"), Err(RemoveError::NotFound));
        assert!(Library::new(None).add("a.png", png(2, 2)).is_err());

        // No folder: only the built-ins, with their default tags.
        let list = Library::new(None).list(&BTreeMap::new());
        assert_eq!(list.images.len(), BUILTIN.len());
        assert!(list.images[..12].iter().all(|i| i.tags == [DEFAULT_TAG]));
        assert_eq!(list.images[12].tags, ["plant"]);
        assert_eq!(
            list.tags,
            ["desk", "fun", DEFAULT_TAG, "plant", "retro", "seasonal"]
        );
        // Every built-in image's artwork can be drawn.
        for b in &BUILTIN {
            assert!(
                usvg::Tree::from_str(b.svg, &svg_options(None)).is_ok(),
                "{}",
                b.id
            );
        }
    }

    #[test]
    fn tags_and_random_images() {
        let dir = TempDir::new("stickers-tags");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("dog.png"), png(4, 4)).unwrap();
        std::fs::write(dir.0.join("hat.png"), png(4, 4)).unwrap();
        let lib = Library::new(Some(dir.0.clone()));
        let s = |v: &[&str]| v.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let mut tags = BTreeMap::new();
        tags.insert("dog.png".to_string(), s(&["animal"]));
        tags.insert("kuro".to_string(), s(&["animal", "black"]));
        assert_eq!(tags_of("dog.png", &tags), ["animal"]);
        assert_eq!(tags_of("hat.png", &tags), Vec::<String>::new());
        assert_eq!(tags_of("classic", &tags), [DEFAULT_TAG]);
        assert_eq!(tags_of("robot", &tags), ["fun"]);
        let list = lib.list(&tags);
        assert_eq!(
            list.tags,
            [
                "animal",
                "black",
                "desk",
                "fun",
                DEFAULT_TAG,
                "plant",
                "retro",
                "seasonal"
            ]
        );

        // Only images with one of the tags, never the current one.
        for _ in 0..20 {
            let r = lib
                .random_image(&s(&["animal"]), &tags, &[], "", &[])
                .unwrap();
            assert!(r == "dog.png" || r == "kuro", "{r}");
            assert_eq!(
                lib.random_image(&s(&["animal"]), &tags, &[], "kuro", &[]),
                Some("dog.png".into())
            );
            // Disabled images are left out.
            assert_eq!(
                lib.random_image(&s(&["animal"]), &tags, &s(&["dog.png"]), "", &[]),
                Some("kuro".into())
            );
            // Images other stickers show are avoided while there are others.
            assert_eq!(
                lib.random_image(&s(&["animal"]), &tags, &[], "", &s(&["kuro"])),
                Some("dog.png".into())
            );
            assert!(
                lib.random_image(&s(&["animal"]), &tags, &[], "", &s(&["kuro", "dog.png"]))
                    .is_some()
            );
            let r = lib
                .random_image(&s(&["black", DEFAULT_TAG]), &tags, &[], "", &[])
                .unwrap();
            assert!(builtin_svg(&r).is_some() && r != "dog.png");
        }
        assert_eq!(
            lib.random_image(&s(&["animal"]), &tags, &s(&["dog.png"]), "kuro", &[]),
            None
        );
        assert_eq!(lib.random_image(&s(&["nope"]), &tags, &[], "", &[]), None);

        assert_eq!(normalize_tag("  Big   Cats "), Some("big cats".into()));
        assert_eq!(normalize_tag("  "), None);
        assert_eq!(normalize_tags(&s(&["B", "a", "b "])).unwrap(), ["a", "b"]);
        assert!(normalize_tags(&s(&[""])).is_err());
        assert!(normalize_tags(&(0..30).map(|i| i.to_string()).collect::<Vec<_>>()).is_err());
    }

    #[test]
    fn the_old_folder_is_moved_once() {
        let dir = TempDir::new("stickers-migrate");
        std::fs::create_dir_all(dir.0.join("nekos")).unwrap();
        std::fs::write(dir.0.join("nekos/cat.png"), png(2, 2)).unwrap();
        migrate_folder(&dir.0);
        assert!(dir.0.join("stickers/cat.png").is_file() && !dir.0.join("nekos").exists());
        std::fs::create_dir_all(dir.0.join("nekos")).unwrap();
        migrate_folder(&dir.0); // already moved: left alone
        assert!(dir.0.join("nekos").is_dir());
    }
}
