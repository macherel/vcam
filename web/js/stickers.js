// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Stickers: the image library's data, adding and removing stickers, the Stickers field.

import { tr } from "./i18n.js";
import { $, api, config, patch, render, setPressed, toast } from "./core.js";
import { configuring, openStickerConfig, renderStickerConfig, stickerDialog } from "./sticker-settings.js";
import { placeStickerBoxes, stickerDrag } from "./sticker-boxes.js";
import { renderImageManager } from "./image-library.js";

// --- stickers: images in the background, each dragged in the preview -------------------------
// The built-in images until /api/stickers answers: [id, name, description, tag, aspect]. They
// all move: the maneki-nekos beckon, the objects have their own animation.
const BUILTINS = [
  ["classic", "Classic", "white calico"], ["kuro", "Kuro", "black cat, gold lines"],
  ["kin", "Kin", "all gold"], ["sakura", "Sakura", "pink, cherry blossom"],
  ["chibi", "Chibi", "round, big eyes"], ["neon", "Neon", "glowing outlines"],
  ["pixel", "Pixel", "8-bit pixel art"], ["ukiyo", "Ukiyo-e", "vintage woodblock print"],
  ["cyber", "Cyber", "chrome cyborg, visor"], ["spooky", "Spooky", "stitched, striped, big eyes"],
  ["watercolor", "Watercolor", "soft paint washes"], ["steampunk", "Steampunk", "goggles, brass gears"],
].map(([id, name, desc]) => [id, name, desc, "maneki-neko", 230 / 250]).concat([
  ["monstera", "Monstera", "potted plant with split leaves", "plant", 220 / 250],
  ["cactus", "Cactus", "smiling cactus in flower", "plant", 180 / 250],
  ["bonsai", "Bonsai", "little tree in a tray", "plant", 250 / 220],
  ["mug", "Mug", "steaming coffee", "desk", 210 / 240],
  ["books", "Books", "a stack of books and an apple", "desk", 240 / 220],
  ["globe", "Globe", "desk globe on a brass stand", "desk", 200 / 250],
  ["lava-lamp", "Lava lamp", "purple, orange wax", "retro", 140 / 250],
  ["radio", "Radio", "retro transistor radio", "retro", 250 / 210],
  ["rubber-duck", "Rubber duck", "yellow bath duck", "fun", 248 / 222],
  ["rocket", "Rocket", "toy rocket taking off", "fun", 170 / 250],
  ["robot", "Robot", "tin toy robot", "fun", 228 / 250],
  ["christmas-tree", "Christmas tree", "baubles, star and a present", "seasonal", 210 / 250],
  ["snowman", "Snowman", "carrot nose and top hat", "seasonal", 210 / 250],
  ["jack-o-lantern", "Jack-o'-lantern", "carved, lit by a candle", "seasonal", 230 / 210],
  ["easter-eggs", "Easter eggs", "painted eggs in a basket", "seasonal", 240 / 220],
  ["heart-balloon", "Heart balloon", "red heart on a string", "seasonal", 218 / 250],
  ["sandcastle", "Sandcastle", "towers, a flag and a shell", "seasonal", 250 / 220],
  ["fireworks", "Fireworks", "bursts of colour", "seasonal", 230 / 230],
]);
export const BUILTIN_DESCRIPTIONS = Object.fromEntries(BUILTINS.map(([id, , desc]) => [id, desc]));
export const DEFAULT_TAG = "maneki-neko";
// Images from /api/stickers: the built-in ones, then the images in the user's folder.
export let library = {
  folder: null,
  images: BUILTINS.map(([id, name, , tag, aspect]) => ({
    id, name: tr(name), url: `/stickers/${id}.svg`, aspect, waves: true,
    animated: false, custom: false, tags: [tag],
  })),
  tags: [...new Set(BUILTINS.map((b) => b[3]))].sort(),
};
export const setLibrary = (l) => { library = l; };
export const imageInfo = (id) => library.images.find((n) => n.id === id);
export const stickerOf = (id) => config && config.stickers.items.find((s) => s.id === id);
export const aspectOf = (st) => imageInfo(st.image)?.aspect || 230 / 250;
export const disabledImages = () => (config && config.stickers.disabled) || [];
/// The tags of the images switched on: the ones a random sticker can pick among.
export const activeTags = () => {
  const off = disabledImages();
  return [...new Set(library.images.filter((i) => !off.includes(i.id)).flatMap((i) => i.tags))].sort();
};
export let selectedSticker = null;     // id of the sticker the options below the list apply to

export async function loadLibrary() {
  try { setLibrary(await api("GET", "/stickers")); } catch { return; }
  // The built-in images' names in the language of the page.
  for (const i of library.images) if (!i.custom) i.name = tr(i.name);
  const hint = $("sticker-folder-hint");
  hint.hidden = !library.folder;
  if (library.folder) {
    hint.textContent = tr("Add your own images with the gear beside \"Stickers\" (shown with \"Advanced\"), or put image files in {folder} (SVG, PNG, JPEG, WebP or GIF).", { folder: library.folder });
  }
  render();
}

/// Sends changes to some stickers: {id: {x, y, ...}}.
export function updateStickers(changes) {
  return patch({ stickers: { update: Object.entries(changes).map(([id, c]) => ({ id: Number(id), ...c })) } });
}

/// A random image with one of `tags`, switched on, not `current`, preferably not one the other
/// stickers show (same rule as the server's pick when the camera turns on). "" if there is none.
export function pickRandom(tags, current, avoid) {
  const off = disabledImages();
  const ok = library.images.filter((i) => i.id !== current && !off.includes(i.id) && i.tags.some((t) => tags.includes(t)));
  const fresh = ok.filter((i) => !avoid.includes(i.id));
  const pool = fresh.length ? fresh : ok;
  return pool.length ? pool[Math.floor(Math.random() * pool.length)].id : "";
}

/// Where a new sticker goes: a little further down-right than the last one.
function newStickerPlace() {
  const n = config.stickers.items.length;
  return { x: 0.05 + 0.06 * (n % 8), y: 0.08 + 0.06 * (n % 8), size: 0.3, wave: true };
}
const nextStickerId = () => Math.max(0, ...config.stickers.items.map((s) => s.id)) + 1;

async function addSticker(fields) {
  const id = nextStickerId();
  const st = { id, ...newStickerPlace(), image: "", random: false, tags: [], ...fields };
  selectedSticker = id;
  await patch({ stickers: { enabled: true, items: [...config.stickers.items, st] } });
}

/// Adds a sticker showing the first image switched on, and opens its settings to choose what it
/// shows.
async function addNewSticker() {
  const off = disabledImages();
  const first = library.images.find((i) => !off.includes(i.id));
  await addSticker({ image: first ? first.id : "" });
  openStickerConfig(selectedSticker);
}

export function removeSticker(id) {
  const items = config.stickers.items.filter((s) => s.id !== id);
  if (selectedSticker === id) selectedSticker = items.length ? items[items.length - 1].id : null;
  if (stickerDialog.open && configuring === id) stickerDialog.close();
  patch({ stickers: { items } });
}

/// Turns a tag of a random sticker on or off; picks a new image if the shown one no longer fits.
export function toggleStickerTag(id, tag) {
  const st = stickerOf(id);
  if (!st) return;
  const tags = st.tags.includes(tag) ? st.tags.filter((t) => t !== tag) : [...st.tags, tag];
  if (!tags.length) { toast(tr("A random sticker needs at least one tag")); return; }
  const shown = imageInfo(st.image);
  const fits = shown && shown.tags.some((t) => tags.includes(t)) && !disabledImages().includes(st.image);
  const change = { tags };
  if (!fits) {
    const avoid = config.stickers.items.filter((s) => s.id !== id).map((s) => s.image);
    change.image = pickRandom(tags, "", avoid);
  }
  updateStickers({ [id]: change });
}

// --- the Stickers field: on/off, adding --------------------------------------------------------
export function renderStickers() {
  const sts = config.stickers;
  setPressed("stickers-on", sts.enabled ? "on" : "off");
  if (!sts.items.some((s) => s.id === selectedSticker)) selectedSticker = null;
  if (!stickerDrag) placeStickerBoxes();
  if (stickerDialog.open) renderStickerConfig();
  if ($("image-manager").open) renderImageManager();
}

export function selectSticker(id) {
  if (selectedSticker === id) return;
  selectedSticker = id;
  placeStickerBoxes();
}

$("stickers-on").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b) patch({ stickers: { enabled: b.dataset.value === "on" } });
});
$("sticker-add").addEventListener("click", addNewSticker);

/// The images the menu offers: those switched on, and the one shown even if it's switched off.
export function menuImages(current) {
  const off = disabledImages();
  return library.images.filter((n) => !off.includes(n.id) || n.id === current);
}
