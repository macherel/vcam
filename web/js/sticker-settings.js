// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// A sticker's settings (its gear in the preview).

import { tr, trn } from "./i18n.js";
import { $, config, dragging, patch, setDragging, setPressed } from "./core.js";
import { BUILTIN_DESCRIPTIONS, DEFAULT_TAG, activeTags, disabledImages, imageInfo, library, loadLibrary, menuImages, pickRandom, removeSticker, selectSticker, stickerOf, toggleStickerTag, updateStickers } from "./stickers.js";
import { clampSticker, placeStickerBoxes, sendSticker } from "./sticker-boxes.js";

// --- a sticker's settings (its gear in the preview) ---------------------------------------------
export const stickerDialog = $("sticker-config");
export let configuring = null;      // id of the sticker being set up
let renderedConfig = "";

export async function openStickerConfig(id) {
  if (!stickerOf(id)) return;
  // The tags chosen to narrow the images down stay for the same sticker.
  if (imageFilterFor !== id) { imageFilter.clear(); imageFilterFor = id; }
  configuring = id;
  selectSticker(id);
  renderedConfig = "";
  renderStickerConfig();
  if (!stickerDialog.open) stickerDialog.showModal();
  const sel = $("sticker-images").querySelector('[aria-selected="true"]');
  (sel || $("sticker-kind").querySelector('[aria-pressed="true"]'))?.focus();
  sel?.scrollIntoView({ block: "nearest" });
  await loadLibrary();  // reads the folder again, so new files show up
}

// "One image": the tags the images are narrowed down to (none: all of them).
const imageFilter = new Set();
let imageFilterFor = null;   // the sticker it was chosen for

export function renderStickerConfig() {
  const st = stickerOf(configuring);
  if (!st) { stickerDialog.close(); return; }
  const sts = config.stickers;
  const art = imageInfo(st.image);
  const n = sts.items.indexOf(st) + 1;
  $("sticker-config-title").textContent = sts.items.length > 1 ? tr("Sticker {n}", { n }) : tr("Sticker");
  setPressed("sticker-kind", st.random ? "random" : "fixed");
  $("sticker-random").hidden = !st.random;
  $("sticker-fixed").hidden = st.random;
  const signature = JSON.stringify([st.image, st.random, st.tags, library, sts.disabled, [...imageFilter]]);
  if (signature !== renderedConfig) {
    renderedConfig = signature;
    const active = document.activeElement;
    const focused = active && stickerDialog.contains(active) ? active.dataset.value || active.dataset.tag : null;
    const focusedPool = active?.closest?.("#sticker-pool") ? active.dataset.id : null;
    const focusedFilter = active?.dataset?.filter ?? null;
    // Random: the tags to pick among.
    const tags = $("sticker-tags");
    const known = activeTags();
    tags.replaceChildren(...known.map((t) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "tag";
      b.dataset.tag = t;
      b.textContent = t;
      b.setAttribute("aria-pressed", String(st.tags.includes(t)));
      return b;
    }));
    if (!known.length) tags.textContent = tr("The images switched on have no tags: add some with the gear beside \"Stickers\".");
    const pool = library.images.filter((i) => !sts.disabled.includes(i.id) && i.tags.some((t) => st.tags.includes(t)));
    // Preview of the images it picks from; those just brought in by a tag pop in.
    const poolList = $("sticker-pool");
    const before = new Set([...poolList.children].map((li) => li.dataset.id));
    poolList.replaceChildren(...pool.map((img) => {
      const li = document.createElement("li");
      li.dataset.id = img.id;
      li.role = "option";
      li.setAttribute("aria-selected", String(img.id === st.image));
      li.tabIndex = -1;
      li.classList.toggle("current", img.id === st.image);
      li.classList.toggle("new", before.size > 0 && !before.has(img.id));
      li.title = `${img.name} · ${img.tags.join(", ")}` +
        (img.id === st.image ? " " + tr("(showing now)") : tr(": click to show it now"));
      const pic = document.createElement("img");
      pic.src = img.url;
      pic.alt = img.name;
      li.append(pic);
      return li;
    }));
    // One stop for Tab: the image showing now (else the first); the arrows go through the others.
    const stop = poolList.querySelector(".current") || poolList.firstElementChild;
    if (stop) stop.tabIndex = 0;
    $("sticker-random-hint").textContent = (st.tags.length
      ? trn(pool.length, "{n} image to pick from; another one each time the camera turns on.",
        "{n} images to pick from; another one each time the camera turns on.")
      : tr("Choose at least one tag.")) +
      (art ? " " + tr("Showing now: {name} (choose another above to show it now).", { name: art.name }) : "");
    // One image: the images to choose from, narrowed down by tags.
    const choices = menuImages(st.image);
    const filterTags = [...new Set(choices.flatMap((i) => i.tags))].sort();
    for (const t of [...imageFilter]) if (!filterTags.includes(t)) imageFilter.delete(t);
    const filterButton = (value, text, pressed, label) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "tag";
      b.dataset.filter = value;
      b.textContent = text;
      b.setAttribute("aria-pressed", String(pressed));
      if (label) b.setAttribute("aria-label", label);
      return b;
    };
    $("sticker-image-tags").replaceChildren(...(filterTags.length ? [
      filterButton("", tr("All"), !imageFilter.size, tr("All the images")),
      ...filterTags.map((t) => filterButton(t, t, imageFilter.has(t))),
    ] : []));
    const shownChoices = choices.filter((i) => !imageFilter.size || i.tags.some((t) => imageFilter.has(t)));
    const empty = $("sticker-images-empty");
    empty.hidden = shownChoices.length > 0;
    empty.textContent = tr("No image with these tags.");
    const list = $("sticker-images");
    list.replaceChildren(...shownChoices.map((img) => {
      const li = document.createElement("li");
      li.role = "option";
      li.tabIndex = 0;
      li.dataset.value = img.id;
      li.title = img.custom
        ? tr(img.animated ? "{name}: your animation ({file})" : "{name}: your image ({file})", { name: img.name, file: img.id })
        : `${img.name}: ${tr(BUILTIN_DESCRIPTIONS[img.id] || "")}`;
      if (img.tags.length) li.title += ` · ${img.tags.join(", ")}`;
      li.setAttribute("aria-selected", String(img.id === st.image));
      const pic = document.createElement("img");
      pic.src = img.url;
      pic.alt = "";
      const name = document.createElement("span");
      name.className = "image-name";
      name.textContent = img.name;
      li.append(pic, name);
      return li;
    }));
    if (focusedPool) {
      [...poolList.children].find((li) => li.dataset.id === focusedPool)?.focus();
    } else if (focusedFilter !== null) {
      [...$("sticker-image-tags").children].find((b) => b.dataset.filter === focusedFilter)?.focus();
    } else if (focused) {
      const el = [...stickerDialog.querySelectorAll("[data-value], [data-tag]")]
        .find((e) => (e.dataset.value || e.dataset.tag) === focused);
      el?.focus();
    }
  }
  $("sticker-wave").checked = st.wave;
  $("sticker-wave").disabled = !!art && !art.waves && !art.animated && !st.random;
  $("sticker-wave-label").textContent = art && art.animated ? tr("Play the animation") : tr("Beckoning paw");
  $("sticker-wave").parentElement.title = !art || art.waves ? ""
    : art.animated ? tr("Unticked: only the first frame is shown")
    : tr("Only the built-in cats and SVGs with a paw rig can beckon");
  if (!dragging) $("sticker-size").value = st.size;
  $("sticker-size-value").textContent = tr("{n}% of the height", { n: Math.round($("sticker-size").value * 100) });
  showStickerAngle(st);
  $("sticker-flip").checked = !!st.flip;
}

/// The tilt slider and its value (left alone while it's being dragged).
export function showStickerAngle(st) {
  const a = st.angle || 0;
  if (!dragging) $("sticker-angle").value = a;
  $("sticker-angle-value").textContent = tr("{n}°", { n: Math.round(a) });
  $("sticker-straighten").disabled = !a;
}

/// Makes the sticker show one chosen image, or random images among some tags.
function setStickerKind(random) {
  const st = stickerOf(configuring);
  if (!st || st.random === random) return;
  if (!random) { updateStickers({ [st.id]: { random: false } }); return; }
  const active = activeTags();
  const kept = st.tags.filter((t) => active.includes(t));
  const tags = kept.length ? kept : active.includes(DEFAULT_TAG) ? [DEFAULT_TAG] : active.slice(0, 1);
  const shown = imageInfo(st.image);
  const fits = shown && shown.tags.some((t) => tags.includes(t)) && !disabledImages().includes(st.image);
  const avoid = config.stickers.items.filter((s) => s.id !== st.id).map((s) => s.image);
  updateStickers({ [st.id]: { random: true, tags, ...(fits ? {} : { image: pickRandom(tags, "", avoid) }) } });
}

$("sticker-kind").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b) setStickerKind(b.dataset.value === "random");
});
$("sticker-tags").addEventListener("click", (e) => {
  const t = e.target.closest(".tag");
  if (t) toggleStickerTag(configuring, t.dataset.tag);
});
// "One image": a tag shows only the images with it (several: with any of them); "All" shows all.
$("sticker-image-tags").addEventListener("click", (e) => {
  const b = e.target.closest("[data-filter]");
  if (!b) return;
  const t = b.dataset.filter;
  if (!t) imageFilter.clear();
  else if (imageFilter.has(t)) imageFilter.delete(t);
  else imageFilter.add(t);
  renderStickerConfig();
});
function chooseStickerImage(li) {
  if (!li) return;
  // Choosing an image also shows the stickers.
  patch({ stickers: { enabled: true, update: [{ id: configuring, image: li.dataset.value }] } });
}
/// A grid of images to choose from: click, or arrows then Enter or Space.
function imageGrid(list, choose) {
  list.addEventListener("click", (e) => { const o = e.target.closest('[role="option"]'); if (o) choose(o); });
  list.addEventListener("keydown", (e) => {
    const opts = [...list.querySelectorAll('[role="option"]')];
    const i = opts.indexOf(document.activeElement);
    if (i < 0) return;
    // Options per row: those on the first one's row.
    const cols = Math.max(1, opts.filter((o) => o.offsetTop === opts[0].offsetTop).length);
    const moves = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: cols, ArrowUp: -cols, Home: -opts.length, End: opts.length };
    if (e.key in moves) {
      e.preventDefault();
      opts[Math.min(opts.length - 1, Math.max(0, i + moves[e.key]))].focus();
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      choose(opts[i]);
    }
  });
}
imageGrid($("sticker-images"), chooseStickerImage);
// A random sticker: the image picked can be changed by hand (the next one is still picked at
// random when the camera turns off).
imageGrid($("sticker-pool"), (li) => {
  patch({ stickers: { enabled: true, update: [{ id: configuring, image: li.dataset.id }] } });
});
$("sticker-wave").addEventListener("change", (e) => updateStickers({ [configuring]: { wave: e.target.checked } }));
(() => {
  let timer;
  const el = $("sticker-size");
  el.addEventListener("input", () => {
    const st = stickerOf(configuring);
    if (!st) return;
    setDragging(true);
    Object.assign(st, clampSticker({ ...st, size: parseFloat(el.value) }));
    placeStickerBoxes();
    $("sticker-size-value").textContent = tr("{n}% of the height", { n: Math.round(el.value * 100) });
    clearTimeout(timer);
    timer = setTimeout(() => sendSticker(st, false), 60);
  });
  el.addEventListener("change", () => {
    setDragging(false);
    const st = stickerOf(configuring);
    if (st) sendSticker(st, true);
  });
})();
(() => {
  let timer;
  const el = $("sticker-angle");
  el.addEventListener("input", () => {
    const st = stickerOf(configuring);
    if (!st) return;
    setDragging(true);
    st.angle = parseFloat(el.value);
    placeStickerBoxes();
    showStickerAngle(st);
    clearTimeout(timer);
    timer = setTimeout(() => sendSticker(st, false), 60);
  });
  el.addEventListener("change", () => {
    setDragging(false);
    const st = stickerOf(configuring);
    if (st) sendSticker(st, true);
  });
})();
$("sticker-straighten").addEventListener("click", () => updateStickers({ [configuring]: { angle: 0 } }));
$("sticker-flip").addEventListener("change", (e) => updateStickers({ [configuring]: { flip: e.target.checked } }));
$("sticker-config-remove").addEventListener("click", () => removeSticker(configuring));
$("sticker-config-close").addEventListener("click", () => stickerDialog.close());
stickerDialog.addEventListener("click", (e) => { if (e.target === stickerDialog) stickerDialog.close(); });
stickerDialog.addEventListener("close", () => {
  // Back to the sticker's gear, if it's still there.
  const box = $("sticker-boxes").querySelector(`[data-id="${configuring}"] .box-config`);
  configuring = null;
  box?.focus({ preventScroll: true });
});
