// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Face decorations.

import { tr, trn } from "./i18n.js";
import { $, api, config, num, patch, render, setPressed, status } from "./core.js";

// --- face decorations ------------------------------------------------------------------------
/// Every decoration (GET /api/decorations): the built-in ones, then the user's.
export let decorations = [];

/// The name shown for a decoration: the built-in ones are translated, the user's are their file
/// name.
export const decorationName = (d) => d.custom ? d.name : tr(d.name);

export async function loadDecorations() {
  try { decorations = await api("GET", "/decorations"); } catch { return; }
  const group = $("deco");
  group.replaceChildren(...decorations.map((d) => {
    const b = document.createElement("button");
    b.type = "button";
    b.dataset.value = d.id;
    b.title = decorationName(d);
    b.setAttribute("aria-label", decorationName(d));
    const img = document.createElement("img");
    img.src = d.url;
    img.alt = "";
    b.append(img);
    return b;
  }));
  render();
}

export function renderDecoration() {
  const d = config.decoration;
  setPressed("deco-on", d.enabled ? "on" : "off");
  // The choice stays visible while off, dimmed: it can be changed before switching them on.
  $("deco").classList.toggle("off", !d.enabled);
  for (const b of $("deco").querySelectorAll("button")) {
    b.setAttribute("aria-pressed", String(d.styles.includes(b.dataset.value)));
    // Switched off in the manager: not offered.
    b.hidden = d.disabled.includes(b.dataset.value);
  }
  const available = !status || status.face_detection;
  for (const b of $("deco-on").querySelectorAll("button")) {
    b.disabled = !available && b.dataset.value === "on";
  }
  for (const b of $("deco").querySelectorAll("button")) b.disabled = !available;
  // The debug is in effect only with its feature on.
  const debug = d.debug && config.features.face_debug;
  $("deco-debug-row").hidden = !config.features.face_debug;
  $("deco-debug").checked = debug;
  $("deco-debug").disabled = !available;
  $("deco-debug-hint").hidden = !debug;
  const n = status && status.faces;
  const worn = d.enabled && d.styles.some((s) => !d.disabled.includes(s));
  $("deco-hint").textContent = !available
    ? tr("Unavailable: face detection needs ONNX Runtime and models/blaze_face_short_range.onnx.")
    : !worn && !debug ? (d.enabled ? tr("On: pick the decorations to wear.") : "")
    : !status || !status.camera_active || n === null ? ""
    : n === 0 ? tr("No face found: face the camera, in good light.")
    : trn(n, "{n} face found · detection {ms} ms per frame", "{n} faces found · detection {ms} ms per frame",
      { ms: num(status.face_ms, 1) });
}

$("deco-debug").addEventListener("change", (e) => patch({ decoration: { debug: e.target.checked } }));
$("deco-on").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b && !b.disabled) patch({ decoration: { enabled: b.dataset.value === "on" } });
});
$("deco").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b || b.disabled) return;
  const v = b.dataset.value;
  // Each decoration toggles: several can be worn at once. Switched off, this only changes the
  // choice, shown when they're switched on.
  // Those switched off in the manager stay chosen (not drawn): back when switched on again.
  const styles = config.decoration.styles;
  const next = styles.includes(v) ? styles.filter((s) => s !== v) : [...styles, v];
  patch({ decoration: { styles: next } });
});
