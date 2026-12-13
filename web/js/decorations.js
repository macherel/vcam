// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Face decorations.

import { tr, trn } from "./i18n.js";
import { $, api, config, num, patch, render, status } from "./core.js";

// --- face decorations ------------------------------------------------------------------------
export async function loadDecorations() {
  let list;
  try { list = await api("GET", "/decorations"); } catch { return; }
  const group = $("deco");
  group.replaceChildren(group.querySelector('[data-value="off"]'));
  for (const d of list) {
    const b = document.createElement("button");
    b.type = "button";
    b.dataset.value = d.id;
    b.title = tr(d.name);
    b.setAttribute("aria-label", tr(d.name));
    const img = document.createElement("img");
    img.src = d.url;
    img.alt = "";
    b.append(img);
    group.append(b);
  }
  render();
}

export function renderDecoration() {
  const d = config.decoration;
  for (const b of $("deco").querySelectorAll("button")) {
    const on = b.dataset.value === "off" ? d.styles.length === 0 : d.styles.includes(b.dataset.value);
    b.setAttribute("aria-pressed", String(on));
  }
  const available = !status || status.face_detection;
  for (const b of $("deco").querySelectorAll("button")) {
    b.disabled = !available && b.dataset.value !== "off";
  }
  // The debug is in effect only with its feature on.
  const debug = d.debug && config.features.face_debug;
  $("deco-debug-row").hidden = !config.features.face_debug;
  $("deco-debug").checked = debug;
  $("deco-debug").disabled = !available;
  $("deco-debug-hint").hidden = !debug;
  const n = status && status.faces;
  $("deco-hint").textContent = !available
    ? tr("Unavailable: face detection needs ONNX Runtime and models/blaze_face_short_range.onnx.")
    : (!d.styles.length && !debug) || !status || !status.camera_active || n === null ? ""
    : n === 0 ? tr("No face found: face the camera, in good light.")
    : trn(n, "{n} face found · detection {ms} ms per frame", "{n} faces found · detection {ms} ms per frame",
      { ms: num(status.face_ms, 1) });
}

$("deco-debug").addEventListener("change", (e) => patch({ decoration: { debug: e.target.checked } }));
$("deco").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b || b.disabled) return;
  const v = b.dataset.value;
  // Each decoration toggles: several can be worn at once.
  const styles = config.decoration.styles;
  const next = v === "off" ? [] : styles.includes(v) ? styles.filter((s) => s !== v) : [...styles, v];
  patch({ decoration: { styles: next } });
});
