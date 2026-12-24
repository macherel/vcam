// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The stickers' boxes in the preview: move, resize, set up, remove.

import { tr } from "./i18n.js";
import { $, config, configPath, patch, preview, render } from "./core.js";
import { aspectOf, imageInfo, removeSticker, selectSticker, selectedSticker, stickerOf } from "./stickers.js";
import { configuring, openStickerConfig, showStickerAngle } from "./sticker-settings.js";

export let stickerDrag = null;         // {id, mode: "move" | "resize" | "turn", startX, startY, start: sticker}
let stickerSendTimer = null;

// --- the boxes in the preview: drag to move, drag the corner to resize -------------------------
/// The rectangle (in px, relative to the preview container) where the video image is shown.
function imageRect() {
  const box = preview.parentElement.getBoundingClientRect();
  const iw = preview.naturalWidth || (config ? config.output.width : 16);
  const ih = preview.naturalHeight || (config ? config.output.height : 9);
  const scale = Math.min(box.width / iw, box.height / ih);
  const w = iw * scale, h = ih * scale;
  return { left: (box.width - w) / 2, top: (box.height - h) / 2, width: w, height: h };
}

/// Same clamping as the server: the sticker stays fully inside the frame.
export function clampSticker(st) {
  const r = imageRect();
  const size = Math.min(1, Math.max(0.05, st.size));
  const wFrac = Math.min(1, (size * r.height * aspectOf(st)) / r.width);
  return {
    size,
    x: Math.min(Math.max(0, st.x), Math.max(0, 1 - wFrac)),
    y: Math.min(Math.max(0, st.y), Math.max(0, 1 - size)),
  };
}

export function placeStickerBoxes() {
  const holder = $("sticker-boxes");
  const sts = config.stickers;
  const shown = sts.enabled && config.features.stickers ? sts.items : [];
  const boxes = shown.map((st, i) => {
    let box = holder.querySelector(`[data-id="${st.id}"]`);
    if (!box) {
      box = document.createElement("div");
      box.className = "sticker-box";
      box.tabIndex = 0;
      box.dataset.id = st.id;
      const grip = document.createElement("div");
      grip.className = "grip";
      const turner = document.createElement("div");
      turner.className = "turner";
      turner.title = tr("Drag to tilt (Shift: by 15°)");
      const tools = document.createElement("div");
      tools.className = "box-tools";
      tools.innerHTML = `<button type="button" class="box-config" title="${tr("Set up this sticker")}">
        <svg width="14" height="14" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>
        </button><button type="button" class="box-remove" title="${tr("Remove this sticker")}">×</button>`;
      box.append(grip, turner, tools);
    }
    const art = imageInfo(st.image);
    const what = tr("Sticker {n}", { n: i + 1 }) +
      (art ? ` (${art.name}${st.random ? ", " + tr("random") : ""})` : "");
    box.setAttribute("aria-label", tr("{what}: drag to move, drag the corner to resize, drag the round handle to tilt, or use the arrow keys (Shift+arrows to resize), R to tilt (Shift+R the other way) and M to mirror; Enter sets it up, Delete removes it", { what }));
    box.querySelector(".box-config").setAttribute("aria-label", tr("Set up {what}", { what }));
    box.querySelector(".box-remove").setAttribute("aria-label", tr("Remove {what}", { what }));
    box.classList.toggle("selected", st.id === selectedSticker);
    box.style.setProperty("--sticker-img", art ? `url("${art.url}")` : "none");
    const r = imageRect();
    const c = clampSticker(st);
    const wFrac = Math.min(1, (c.size * r.height * aspectOf(st)) / r.width);
    box.style.left = `${r.left + c.x * r.width}px`;
    box.style.top = `${r.top + c.y * r.height}px`;
    box.style.width = `${wFrac * r.width}px`;
    box.style.height = `${c.size * r.height}px`;
    box.style.transform = st.angle ? `rotate(${st.angle}deg)` : "";
    box.classList.toggle("flipped", !!st.flip);
    return box;
  });
  // In the stickers' order, so later ones are on top, like in the video.
  boxes.forEach((b, i) => { if (holder.children[i] !== b) holder.insertBefore(b, holder.children[i] || null); });
  while (holder.children.length > boxes.length) holder.lastElementChild.remove();
}

/// Sends a sticker's position/size, at most ~8 times a second while dragging.
export function sendSticker(st, final) {
  const c = clampSticker(st);
  const changes = { stickers: { update: [{ id: st.id, x: +c.x.toFixed(4), y: +c.y.toFixed(4), size: +c.size.toFixed(4),
    angle: +(st.angle || 0).toFixed(1), flip: !!st.flip }] } };
  clearTimeout(stickerSendTimer);
  if (final) { patch(changes); return; }
  stickerSendTimer = setTimeout(() => {
    fetch("/api" + configPath(), { method: "PATCH", body: JSON.stringify(changes), headers: { "content-type": "application/json" } });
  }, 120);
}

/// An angle in degrees brought back between -180 and 180.
export const normalAngle = (a) => {
  const n = ((a % 360) + 540) % 360 - 180;
  return n === -180 && a > 0 ? 180 : n;
};
/// The angle (degrees, clockwise from straight up) from the box's centre to the pointer.
function pointerAngle(box, e) {
  const r = box.getBoundingClientRect();   // turning keeps the centre where it is
  return Math.atan2(e.clientX - (r.left + r.width / 2), (r.top + r.height / 2) - e.clientY) * 180 / Math.PI;
}
/// Tilt while dragging the handle: by 15° with Shift, else held straight (0, 90, 180...) when
/// within 3° of it.
function snapAngle(a, shift) {
  if (shift) return normalAngle(Math.round(a / 15) * 15);
  const right = Math.round(a / 90) * 90;
  return normalAngle(Math.abs(a - right) <= 3 ? right : Math.round(a));
}

const boxSticker = (e) => {
  const box = e.target.closest(".sticker-box");
  return box ? stickerOf(Number(box.dataset.id)) : null;
};
$("sticker-boxes").addEventListener("pointerdown", (e) => {
  const st = boxSticker(e);
  if (!st || !config.stickers.enabled) return;
  if (e.target.closest(".box-tools")) { selectSticker(st.id); return; }  // a click, not a drag
  e.preventDefault();
  e.stopPropagation();
  const box = e.target.closest(".sticker-box");
  selectSticker(st.id);
  const mode = e.target.classList.contains("grip") ? "resize"
    : e.target.classList.contains("turner") ? "turn" : "move";
  stickerDrag = { id: st.id, mode, startX: e.clientX, startY: e.clientY, start: { ...st }, box,
    startAngle: mode === "turn" ? pointerAngle(box, e) : 0 };
  box.classList.add("active");
  box.setPointerCapture(e.pointerId);
  box.focus({ preventScroll: true });
});
$("sticker-boxes").addEventListener("pointermove", (e) => {
  if (!stickerDrag) return;
  const st = stickerOf(stickerDrag.id);
  if (!st) return;
  const r = imageRect();
  const dx = (e.clientX - stickerDrag.startX) / r.width;
  const dy = (e.clientY - stickerDrag.startY) / r.height;
  const s0 = stickerDrag.start;
  if (stickerDrag.mode === "turn") {
    st.angle = snapAngle((s0.angle || 0) + pointerAngle(stickerDrag.box, e) - stickerDrag.startAngle, e.shiftKey);
    placeStickerBoxes();
    if (st.id === configuring) showStickerAngle(st);
    sendSticker(st, false);
    return;
  }
  const moved = stickerDrag.mode === "move"
    ? { ...s0, x: s0.x + dx, y: s0.y + dy }
    : { ...s0, size: s0.size + Math.max(dy, (dx * r.width) / (r.height * aspectOf(s0))) };
  Object.assign(st, clampSticker(moved));
  placeStickerBoxes();
  if (st.id === configuring) {
    $("sticker-size").value = st.size;
    $("sticker-size-value").textContent = tr("{n}% of the height", { n: Math.round(st.size * 100) });
  }
  sendSticker(st, false);
});
function stickerDragEnd() {
  if (!stickerDrag) return;
  const { id, box } = stickerDrag;
  stickerDrag = null;
  box.classList.remove("active");
  const st = stickerOf(id);
  if (st) sendSticker(st, true);
}
$("sticker-boxes").addEventListener("pointerup", stickerDragEnd);
$("sticker-boxes").addEventListener("pointercancel", stickerDragEnd);
$("sticker-boxes").addEventListener("focusin", (e) => { const st = boxSticker(e); if (st) selectSticker(st.id); });
$("sticker-boxes").addEventListener("click", (e) => {
  const st = boxSticker(e);
  if (!st) return;
  if (e.target.closest(".box-config")) openStickerConfig(st.id);
  else if (e.target.closest(".box-remove")) removeSticker(st.id);
});
$("sticker-boxes").addEventListener("keydown", (e) => {
  if (e.target.closest(".box-tools")) return;   // the buttons handle their own keys
  const target = boxSticker(e);
  if (target && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); openStickerConfig(target.id); return; }
  if (target && (e.key === "Delete" || e.key === "Backspace")) { e.preventDefault(); removeSticker(target.id); return; }
  const key = e.key.toLowerCase();
  if (target && (key === "r" || key === "m") && !e.ctrlKey && !e.metaKey && !e.altKey) {
    e.preventDefault();
    if (key === "r") target.angle = normalAngle((target.angle || 0) + (e.shiftKey ? -5 : 5));
    else target.flip = !target.flip;
    render();
    sendSticker(target, true);
    return;
  }
  const step = 0.01;
  const d = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
  const st = boxSticker(e);
  if (!d || !st) return;
  e.preventDefault();
  const next = e.shiftKey ? { ...st, size: st.size - d[1] + d[0] } : { ...st, x: st.x + d[0], y: st.y + d[1] };
  Object.assign(st, clampSticker(next));
  render();
  sendSticker(st, true);
});
window.addEventListener("resize", () => config && placeStickerBoxes());
preview.addEventListener("load", () => config && !stickerDrag && placeStickerBoxes());
