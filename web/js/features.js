// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Feature flags, behind the Konami code.

import { tr } from "./i18n.js";
import { $, adoptConfig, api, config, patch, render, toast } from "./core.js";

/// Shows only what the switched-on features use.
export function renderFeatures() {
  const ft = config.features;
  $("blur-field").hidden = !ft.blur;
  $("bg-field").hidden = !ft.background_image;
  $("links-field").hidden = !ft.background_links;
  $("sticker-field").hidden = !ft.stickers;
  $("deco-field").hidden = !ft.face_decorations;
  $("effects-card").hidden = !ft.stickers && !ft.face_decorations;
  $("model-field").hidden = !ft.model_choice;
  $("title-bar").hidden = !ft.title_bar;
  $("status-card").hidden = !ft.status_panel;
  renderFlags();
}

// --- feature flags, behind the Konami code -----------------------------------------------------
const FLAGS = [
  ["blur", "Background blur", "The Blur mode."],
  ["background_image", "Background image", "The Image mode: an image, animation or video behind you."],
  ["background_links", "Backgrounds from a link", "Downloaded once or updated at regular intervals, and favorite links. Needs the background image."],
  ["stickers", "Stickers", "Images in the background: maneki-nekos, plants, objects and your own."],
  ["face_decorations", "Face decorations", "Sunglasses, hats, a beard… following each face."],
  ["face_debug", "Face decoration debug", "Shows what the face detector finds. Needs the face decorations."],
  ["model_choice", "Model choice", "Choosing between RVM and MediaPipe. Switched off, the model in use is kept."],
  ["title_bar", "Title bar", "The bar at the top of this page, with the API docs link."],
  ["status_panel", "Status", "The Status panel: frame rate, timings, devices and model in use."],
];
const FLAG_DEFAULTS = {
  blur: true, background_image: true, background_links: true, stickers: true,
  face_decorations: true, face_debug: false, model_choice: false, title_bar: false,
  status_panel: false,
};

function renderFlags() {
  const list = $("flags-list");
  if (!list.children.length) {
    for (const [key, name, about] of FLAGS) {
      const row = document.createElement("label");
      row.className = "flag";
      row.innerHTML = `<input type="checkbox"><span><span class="name"></span><span class="default"></span><small></small></span>`;
      row.querySelector("input").dataset.flag = key;
      row.querySelector(".name").textContent = tr(name);
      row.querySelector(".default").textContent = FLAG_DEFAULTS[key] ? tr("on by default") : tr("off by default");
      row.querySelector("small").textContent = tr(about);
      row.querySelector("input").addEventListener("change", (e) => patch({ features: { [key]: e.target.checked } }));
      list.append(row);
    }
  }
  for (const input of list.querySelectorAll("input")) {
    input.checked = config.features[input.dataset.flag];
    input.disabled = (input.dataset.flag === "background_links" && !config.features.background_image) ||
      (input.dataset.flag === "face_debug" && !config.features.face_decorations);
  }
  $("flags-reset").disabled = FLAGS.every(([k]) => config.features[k] === FLAG_DEFAULTS[k]);
}

$("flags-reset").addEventListener("click", async () => {
  try { await adoptConfig(await api("DELETE", "/features")); } catch (e) { toast(e.message); }
  render();
});
$("flags-close").addEventListener("click", () => $("flags").close());

const KONAMI = ["ArrowUp", "ArrowUp", "ArrowDown", "ArrowDown", "ArrowLeft", "ArrowRight", "ArrowLeft", "ArrowRight", "b", "a"];
let konami = 0;
// No right-click menu anywhere in the page.
document.addEventListener("contextmenu", (e) => e.preventDefault());

document.addEventListener("keydown", (e) => {
  // Not while typing a link or choosing in a list.
  if (e.target.matches("input[type=text], input:not([type]), textarea, select")) return;
  const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  konami = key === KONAMI[konami] ? konami + 1 : key === KONAMI[0] ? 1 : 0;
  if (konami === KONAMI.length) {
    konami = 0;
    if (config && !$("flags").open) {
      renderFlags();
      $("flags").showModal();
    }
  }
});
