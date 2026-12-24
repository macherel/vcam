// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The decoration manager (the gear beside "Face decoration"): switching decorations on or off,
// adding your own, where they go on the face, deleting them.

import { tr } from "./i18n.js";
import { $, adoptConfig, api, config, patch, status, toast } from "./core.js";
import { decorationName, decorations, loadDecorations } from "./decorations.js";

const manager = { dialog: $("deco-manager"), list: $("deco-manager-list") };

/// Where a user decoration can go, with the width it gets there until changed (in distances
/// between the eyes: keep in step with `Place::default_size` in src/decorations.rs).
const PLACES = [
  ["head", "On the head", 2.4],
  ["eyes", "Over the eyes", 2.6],
  ["nose", "Under the nose", 1.8],
  ["chin", "Round the chin", 3.0],
];
const defaultSize = (place) => PLACES.find((p) => p[0] === place)[2];
const placementOf = (id) => {
  const p = config.decoration.custom[id] || { place: "head", size: null, shift: 0 };
  return { ...p, size: p.size ?? defaultSize(p.place) };
};

// --- adding decorations: the file chooser and drops --------------------------------------------
$("deco-file").addEventListener("change", async (e) => {
  const files = [...e.target.files];
  e.target.value = "";
  await addFiles(files);
});

async function addFiles(files) {
  if (!files.length) return;
  if (!status?.decorations_folder) {
    toast(tr("Your own decorations need a settings folder (vcam was started without one)"));
    return;
  }
  const added = [];
  for (const file of files) {
    if (!/^image\/(svg\+xml|png|jpeg|webp|gif)$/.test(file.type) && !/\.(svg|png|jpe?g|webp|gif)$/i.test(file.name)) {
      toast(tr("Please choose SVG, PNG, JPEG, WebP or GIF images"));
      continue;
    }
    try {
      const d = await api("POST", `/decorations?name=${encodeURIComponent(file.name)}`, file,
        { "content-type": file.type || "application/octet-stream" });
      added.push(d.id);
      toast(tr("Added {name}", { name: d.name }));
    } catch (err) {
      toast(err.message);
    }
  }
  await loadDecorations();
  if (added.length) showAdded(added);
}

/// Scrolls to the decorations just added, makes them pulse, and puts the focus on the first one's
/// place, ready to choose it.
function showAdded(ids) {
  if (!manager.dialog.open) return;
  const tiles = [...manager.list.children].filter((li) => ids.includes(li.dataset.value));
  if (!tiles.length) return;
  for (const li of tiles) {
    li.classList.remove("flash");
    void li.offsetWidth;   // restart the animation
    li.classList.add("flash");
    li.addEventListener("animationend", () => li.classList.remove("flash"), { once: true });
  }
  tiles[0].scrollIntoView({ block: "nearest", behavior: "smooth" });
  tiles[0].querySelector(".deco-place")?.focus({ preventScroll: true });
}

const isFile = (e) => e.dataTransfer && Array.from(e.dataTransfer.types).includes("Files");
manager.list.addEventListener("dragover", (e) => {
  if (!isFile(e)) return;
  e.preventDefault();
  e.dataTransfer.dropEffect = "copy";
  manager.list.classList.add("dropping");
});
manager.list.addEventListener("dragleave", (e) => {
  if (!manager.list.contains(e.relatedTarget)) manager.list.classList.remove("dropping");
});
manager.list.addEventListener("drop", (e) => {
  if (!isFile(e)) return;
  e.preventDefault();
  manager.list.classList.remove("dropping");
  addFiles([...e.dataTransfer.files]);
});

// --- the manager -------------------------------------------------------------------------------
let rendered = "";

/// A labelled slider of a user decoration's placement.
function slider(role, label, min, max, step) {
  const row = document.createElement("label");
  row.className = "deco-slider";
  const name = document.createElement("span");
  name.textContent = label;
  const input = document.createElement("input");
  input.type = "range";
  Object.assign(input, { min, max, step });
  input.className = `deco-${role}`;
  input.dataset.role = role;
  row.append(name, input);
  return row;
}

export function renderDecorationManager() {
  if (!manager.dialog.open) return;
  const d = config.decoration;
  // Rebuilt when the decorations or which are on change; the placements are set in place, so a
  // slider being moved isn't replaced.
  const signature = JSON.stringify([decorations, d.disabled, d.styles]);
  if (signature !== rendered) {
    rendered = signature;
    const active = document.activeElement;
    const focused = active && manager.list.contains(active)
      ? [active.closest("li")?.dataset.value, active.dataset.role] : null;
    manager.list.replaceChildren(...decorations.map(tile));
    if (status?.decorations_folder) {
      const li = document.createElement("li");
      const add = document.createElement("button");
      add.type = "button";
      add.className = "image-add-tile";
      add.dataset.role = "add";
      add.title = tr("Add your own decorations (SVG, PNG, JPEG, WebP or GIF), or drop them here");
      const plus = document.createElement("span");
      plus.className = "plus";
      plus.textContent = "+";
      plus.setAttribute("aria-hidden", "true");
      add.append(plus, tr("Add decorations…"));
      li.append(add);
      manager.list.append(li);
    }
    if (focused) {
      const li = [...manager.list.children].find((l) => l.dataset.value === focused[0]);
      (li ? li.querySelector(`[data-role="${focused[1]}"]`) : manager.list.querySelector(".image-add-tile"))?.focus();
    }
  }
  for (const li of manager.list.querySelectorAll(".image-item.custom")) {
    const p = placementOf(li.dataset.value);
    const set = (sel, value) => {
      const el = li.querySelector(sel);
      if (el !== document.activeElement) el.value = value;
    };
    set(".deco-place", p.place);
    set(".deco-size", p.size);
    set(".deco-height", -p.shift);   // right: higher, while the shift goes down
  }
  const folder = $("deco-manager-folder");
  folder.hidden = !status?.decorations_folder;
  if (!folder.hidden) folder.textContent = tr("Your decorations are kept in {folder}: you can also copy files there.", { folder: status.decorations_folder });
  $("deco-manager-all").disabled = !d.disabled.length;
}

function tile(deco) {
  const d = config.decoration;
  const off = d.disabled.includes(deco.id);
  const name = decorationName(deco);
  const li = document.createElement("li");
  li.className = "image-item";
  li.classList.toggle("off", off);
  li.classList.toggle("custom", deco.custom);
  li.classList.toggle("shown", d.enabled && !off && d.styles.includes(deco.id));
  li.dataset.value = deco.id;
  const label = document.createElement("label");
  label.title = deco.custom ? tr("Your decoration {file}", { file: deco.id }) : name;
  const img = document.createElement("img");
  img.src = deco.url;
  img.alt = "";
  const caption = document.createElement("span");
  caption.className = "image-name";
  caption.textContent = name;
  const state = document.createElement("span");
  state.className = "image-state";
  const box = document.createElement("input");
  box.type = "checkbox";
  box.className = "image-on";
  box.dataset.role = "on";
  box.checked = !off;
  box.setAttribute("aria-label", tr("{name} switched on", { name }));
  state.append(box, off ? tr("Off") : tr("On"));
  label.append(img, caption, state);
  li.append(label);
  if (deco.custom) {
    const place = document.createElement("select");
    place.className = "deco-place";
    place.dataset.role = "place";
    place.setAttribute("aria-label", tr("Where {name} goes", { name }));
    for (const [value, text] of PLACES) place.append(new Option(tr(text), value));
    li.append(place,
      slider("size", tr("Size"), 0.3, 8, 0.1),
      slider("height", tr("Height"), -3, 3, 0.05));
    const del = document.createElement("button");
    del.type = "button";
    del.className = "image-del";
    del.dataset.role = "delete";
    del.textContent = "×";
    del.title = tr("Delete {name}", { name });
    del.setAttribute("aria-label", tr("Delete {name}", { name }));
    li.append(del);
  }
  return li;
}

function setOn(id, on) {
  const disabled = config.decoration.disabled.filter((x) => x !== id);
  if (!on) disabled.push(id);
  patch({ decoration: { disabled } });
}

/// Saves a user decoration's placement; the sliders save once moved (and while moving, a few
/// times a second).
let placing = null;
function place(id, change, now) {
  const p = { ...placementOf(id), ...change };
  if (change.place) p.size = defaultSize(change.place);   // a new place, its own size
  clearTimeout(placing);
  const save = () => patch({ decoration: { custom: { [id]: p } } });
  if (now) save(); else placing = setTimeout(save, 120);
}

async function remove(id) {
  const d = decorations.find((x) => x.id === id);
  if (!d || !d.custom || !confirm(tr("Delete \"{name}\"? The file {file} is removed from {folder}.",
    { name: d.name, file: id, folder: status.decorations_folder }))) return;
  try {
    await adoptConfig(await api("DELETE", `/decorations/${encodeURIComponent(id)}`));
    toast(tr("Deleted {name}", { name: d.name }));
  } catch (e) {
    toast(e.message);
  }
  await loadDecorations();
}

manager.list.addEventListener("change", (e) => {
  const li = e.target.closest(".image-item");
  if (!li) return;
  const id = li.dataset.value;
  const role = e.target.dataset.role;
  if (role === "on") setOn(id, e.target.checked);
  else if (role === "place") place(id, { place: e.target.value }, true);
  else if (role === "size" || role === "height") place(id, sliderChange(e.target), true);
});
manager.list.addEventListener("input", (e) => {
  const role = e.target.dataset.role;
  if (role !== "size" && role !== "height") return;
  place(e.target.closest(".image-item").dataset.value, sliderChange(e.target), false);
});
const sliderChange = (input) => input.dataset.role === "size"
  ? { size: Number(input.value) } : { shift: -Number(input.value) || 0 };
manager.list.addEventListener("click", (e) => {
  const li = e.target.closest(".image-item");
  if (e.target.closest(".image-del")) remove(li.dataset.value);
  else if (e.target.closest(".image-add-tile")) $("deco-file").click();
});
async function open() {
  if (!config) return;
  rendered = "";
  manager.dialog.showModal();
  renderDecorationManager();
  await loadDecorations();  // reads the folder again, so new files show up
}
$("deco-manage").addEventListener("click", open);
$("deco-manager-close").addEventListener("click", () => manager.dialog.close());
$("deco-manager-all").addEventListener("click", () => patch({ decoration: { disabled: [] } }));
manager.dialog.addEventListener("close", () => $("deco-manage").focus());
// A click on the backdrop closes it.
manager.dialog.addEventListener("click", (e) => { if (e.target === manager.dialog) manager.dialog.close(); });
