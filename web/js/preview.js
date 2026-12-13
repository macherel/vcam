// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The live preview.

import { tr } from "./i18n.js";
import { $, config, preview, status } from "./core.js";
import { placeStickerBoxes } from "./sticker-boxes.js";

// --- live preview: fetch the next frame as soon as the previous one is shown ----------------
// It can be turned off (remembered in this browser): then the page requests no frames, so it
// doesn't keep the camera on.
let previewUrl = null;
export let previewOn = true;
export let previewTimer = null;
try { previewOn = localStorage.getItem("vcam.preview") !== "off"; } catch {}

export function schedulePreview(ms) {
  clearTimeout(previewTimer);
  previewTimer = setTimeout(previewLoop, ms);
}

async function previewLoop() {
  if (!previewOn || previewFolded) return;
  if (document.hidden) { schedulePreview(500); return; }
  try {
    const res = await fetch(`/api/preview?t=${Date.now()}`, { cache: "no-store" });
    if (!res.ok) throw new Error(res.statusText);
    const url = URL.createObjectURL(await res.blob());
    if (!previewOn) { URL.revokeObjectURL(url); return; } // turned off meanwhile
    preview.src = url;
    await preview.decode().catch(() => {});
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    previewUrl = url;
    $("preview-overlay").hidden = true;
    schedulePreview(66); // ~15 fps is plenty for a preview
  } catch {
    if (!previewOn) return;
    $("preview-overlay").hidden = false;
    $("preview-overlay").textContent = status ? tr("Waiting for frames…") : tr("vcam is not reachable");
    schedulePreview(1000);
  }
}

export function setPreview(on) {
  previewOn = on;
  try { localStorage.setItem("vcam.preview", on ? "on" : "off"); } catch {}
  $("preview-on").checked = on;
  const box = preview.parentElement;
  box.classList.toggle("off", !on);
  if (on) {
    $("preview-overlay").textContent = tr("Waiting for frames…");
    $("preview-overlay").hidden = false;
    schedulePreview(0);
  } else {
    clearTimeout(previewTimer);
    preview.removeAttribute("src");
    if (previewUrl) { URL.revokeObjectURL(previewUrl); previewUrl = null; }
    $("preview-overlay").textContent = tr("Preview off: this page doesn't use the camera.");
    $("preview-overlay").hidden = false;
  }
  if (config) placeStickerBoxes();
}
$("preview-on").addEventListener("change", (e) => setPreview(e.target.checked));

// Remembered in this browser. A folded preview requests no frames (like "Live preview" off).
let previewFolded = false;
export const setPreviewFolded = (folded) => { previewFolded = folded; };
