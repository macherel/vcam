// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The image library (the gear beside "Stickers"): adding, tags, on/off, order, deleting.

import { tr } from "./i18n.js";
import { $, adoptConfig, api, config, patch, render, toast } from "./core.js";
import { BUILTIN_DESCRIPTIONS, disabledImages, imageInfo, library, loadLibrary, setLibrary } from "./stickers.js";

// --- adding images: the file chooser and drops --------------------------------------------------
// Only in the image manager (the gear beside "Stickers"), not when adding a sticker.
function chooseFiles() {
  $("sticker-file").click();
}
$("sticker-file").addEventListener("change", async (e) => {
  const files = [...e.target.files];
  e.target.value = "";
  await addFiles(files);
});

/// Adds images to the library, then shows the new ones in the image manager.
async function addFiles(files) {
  if (!files.length) return;
  if (!library.folder) {
    toast(tr("Your own images need a settings folder (vcam was started without one)"));
    return;
  }
  const added = [];
  for (const file of files) {
    if (!/^image\/(svg\+xml|png|jpeg|webp|gif)$/.test(file.type) && !/\.(svg|png|jpe?g|webp|gif)$/i.test(file.name)) {
      toast(tr("Please choose SVG, PNG, JPEG, WebP or GIF images"));
      continue;
    }
    try {
      const n = await api("POST", `/stickers?name=${encodeURIComponent(file.name)}`, file,
        { "content-type": file.type || "application/octet-stream" });
      added.push(n.id);
      toast(tr("Added {name}", { name: n.name }));
    } catch (err) {
      toast(err.message);
    }
  }
  await loadLibrary();
  if (added.length) showAddedImages(added);
}

/// In the image manager: scrolls to the images just added, makes them pulse, and puts the focus in
/// the first one's tag field, ready to tag it.
function showAddedImages(ids) {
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
  tiles[0].querySelector(".tag-input")?.focus({ preventScroll: true });
}

/// Lets `el` take dropped image files.
function acceptDrops(el) {
  const isFile = (e) => e.dataTransfer && Array.from(e.dataTransfer.types).includes("Files");
  el.addEventListener("dragover", (e) => {
    if (!isFile(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
    el.classList.add("dropping");
  });
  el.addEventListener("dragleave", (e) => { if (!el.contains(e.relatedTarget)) el.classList.remove("dropping"); });
  el.addEventListener("drop", (e) => {
    if (!isFile(e)) return;
    e.preventDefault();
    el.classList.remove("dropping");
    addFiles([...e.dataTransfer.files]);
  });
}

// --- the image manager (gear button): tags, switched on or off, adding and deleting ------------
const manager = { dialog: $("image-manager"), list: $("image-manager-list") };
let renderedManager = "";

export function renderImageManager() {
  const sts = config.stickers;
  const disabled = sts.disabled || [];
  const on = library.images.filter((n) => !disabled.includes(n.id));
  const shown = sts.items.map((s) => s.image);
  const signature = JSON.stringify([library, disabled, shown]);
  if (signature === renderedManager) return;
  renderedManager = signature;
  const active = document.activeElement;
  const focused = active && manager.list.contains(active)
    ? [active.closest("li")?.dataset.value, active.dataset.role] : null;
  manager.list.replaceChildren(...library.images.map((n) => {
    const off = disabled.includes(n.id);
    const li = document.createElement("li");
    li.className = "image-item";
    li.classList.toggle("off", off);
    li.classList.toggle("shown", shown.includes(n.id));
    li.dataset.value = n.id;
    const label = document.createElement("label");
    label.title = n.custom ? tr(n.animated ? "Your animation {file}" : "Your image {file}", { file: n.id })
      : tr(BUILTIN_DESCRIPTIONS[n.id] || "");
    if (shown.includes(n.id)) label.title += " " + tr("(shown by a sticker)");
    const img = document.createElement("img");
    img.src = n.url;
    img.alt = "";
    const name = document.createElement("span");
    name.className = "image-name";
    name.textContent = n.name;
    const state = document.createElement("span");
    state.className = "image-state";
    const box = document.createElement("input");
    box.type = "checkbox";
    box.className = "image-on";
    box.dataset.role = "on";
    box.checked = !off;
    // At least one image stays on.
    box.disabled = !off && on.length <= 1;
    box.setAttribute("aria-label", tr("{name} switched on", { name: n.name }));
    state.append(box, off ? tr("Off") : tr("On"));
    label.append(img, name, state);
    const tags = document.createElement("div");
    tags.className = "tags";
    tags.setAttribute("role", "group");
    tags.setAttribute("aria-label", tr("Tags of {name}", { name: n.name }));
    for (const t of n.tags) {
      const chip = document.createElement("span");
      chip.className = "tag chip";
      chip.append(t);
      const x = document.createElement("button");
      x.type = "button";
      x.dataset.tag = t;
      x.dataset.role = `untag-${t}`;
      x.textContent = "×";
      x.title = tr("Remove the tag \"{tag}\"", { tag: t });
      x.setAttribute("aria-label", tr("Remove the tag {tag} from {name}", { tag: t, name: n.name }));
      chip.append(x);
      tags.append(chip);
    }
    const input = document.createElement("input");
    input.className = "tag-input";
    input.dataset.role = "tag-input";
    input.placeholder = tr("+ tag");
    input.setAttribute("aria-describedby", "tag-suggest-help");
    input.setAttribute("aria-label", tr("Add a tag to {name}", { name: n.name }));
    input.maxLength = 40;
    tags.append(input);
    const move = document.createElement("button");
    move.type = "button";
    move.className = "image-move";
    move.dataset.role = "move";
    move.textContent = "⋮⋮";
    move.title = tr("Drag to move it, or use the arrow keys");
    move.setAttribute("aria-label", tr("Move {name}: left and right arrows, Home or End", { name: n.name }));
    move.addEventListener("pointerdown", () => { li.draggable = true; });
    li.append(move, label, tags);
    if (n.custom) {
      const del = document.createElement("button");
      del.type = "button";
      del.className = "image-del";
      del.dataset.role = "delete";
      del.textContent = "×";
      del.title = tr("Delete {name}", { name: n.name });
      del.setAttribute("aria-label", tr("Delete {name}", { name: n.name }));
      li.append(del);
    }
    return li;
  }));
  if (library.folder) {
    const li = document.createElement("li");
    const add = document.createElement("button");
    add.type = "button";
    add.className = "image-add-tile";
    add.dataset.role = "add";
    add.title = tr("Add your own images (SVG, PNG, JPEG, WebP or GIF), or drop them here");
    const plus = document.createElement("span");
    plus.className = "plus";
    plus.textContent = "+";
    plus.setAttribute("aria-hidden", "true");
    add.append(plus, tr("Add images…"));
    li.append(add);
    manager.list.append(li);
  }
  // Keep the keyboard focus on the same control across rebuilds.
  if (focused) {
    const li = [...manager.list.children].find((l) => l.dataset.value === focused[0]);
    const el = li ? li.querySelector(`[data-role="${focused[1]}"]`) || li.querySelector(".tag-input")
      : manager.list.querySelector(".image-add-tile");
    el?.focus();
  }
  const folder = $("image-manager-folder");
  folder.hidden = !library.folder;
  if (library.folder) folder.textContent = tr("Your images are kept in {folder}: you can also copy files there.", { folder: library.folder });
  $("image-manager-all").disabled = !disabled.length;
}

/// Switches an image on or off. Stickers showing an image switched off keep it until another is
/// chosen (or picked at random).
function setImageOn(id, on) {
  const disabled = disabledImages().filter((x) => x !== id);
  if (!on) disabled.push(id);
  patch({ stickers: { disabled } });
}

function setImageTags(id, tags) {
  return patch({ stickers: { tags: { [id]: tags } } });
}

async function deleteImage(id) {
  const n = imageInfo(id);
  if (!n || !n.custom || !confirm(tr("Delete \"{name}\"? The file {file} is removed from {folder}.", { name: n.name, file: id, folder: library.folder }))) return;
  try {
    await adoptConfig(await api("DELETE", `/stickers/${encodeURIComponent(id)}`));
    toast(tr("Deleted {name}", { name: n.name }));
  } catch (e) {
    toast(e.message);
  }
  await loadLibrary();
}

async function openImageManager() {
  if (!config) return;
  renderedManager = "";
  renderImageManager();
  manager.dialog.showModal();
  await loadLibrary();  // reads the folder again, so new files show up
}
$("sticker-manage").addEventListener("click", openImageManager);
$("image-manager-close").addEventListener("click", () => manager.dialog.close());
$("image-manager-all").addEventListener("click", () => patch({ stickers: { disabled: [] } }));
manager.dialog.addEventListener("close", () => $("sticker-manage").focus());
// A click on the backdrop closes it.
manager.dialog.addEventListener("click", (e) => { if (e.target === manager.dialog) manager.dialog.close(); });
manager.list.addEventListener("change", (e) => {
  if (!e.target.matches(".image-on")) return;
  setImageOn(e.target.closest("li").dataset.value, e.target.checked);
});
manager.list.addEventListener("click", (e) => {
  const li = e.target.closest(".image-item");
  if (e.target.closest(".image-del")) { deleteImage(li.dataset.value); return; }
  const untag = e.target.closest(".tag.chip button");
  if (untag) {
    const n = imageInfo(li.dataset.value);
    setImageTags(n.id, n.tags.filter((t) => t !== untag.dataset.tag)).then(() => loadLibrary());
    return;
  }
  if (e.target.closest(".image-add-tile")) chooseFiles();
});
async function addImageTag(id, tag) {
  const n = imageInfo(id);
  if (!n || !tag || n.tags.includes(tag)) return;
  await setImageTags(n.id, [...n.tags, tag]);
  await loadLibrary();
}
function addTagFrom(input) {
  const tag = input.value.trim().replace(/\s+/g, " ").toLowerCase();
  input.value = "";
  return addImageTag(input.closest("li").dataset.value, tag);
}

/// Shows, under an image's tags, the existing tags it doesn't have yet that match what's typed
/// (those starting with it first).
function showTagSuggestions(input) {
  const li = input.closest(".image-item");
  const n = imageInfo(li.dataset.value);
  if (!n) return;
  let box = li.querySelector(".tag-suggestions");
  if (!box) {
    box = document.createElement("div");
    box.className = "tag-suggestions";
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", tr("Existing tags to add to {name}", { name: n.name }));
    li.querySelector(".tags").after(box);
  }
  const q = input.value.trim().replace(/\s+/g, " ").toLowerCase();
  const matches = library.tags
    .filter((t) => !n.tags.includes(t) && t.includes(q))
    .sort((a, b) => Number(b.startsWith(q)) - Number(a.startsWith(q)) || a.localeCompare(b))
    .slice(0, 8);
  box.replaceChildren(...matches.map((t) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "tag suggest";
    b.dataset.suggest = t;
    b.dataset.role = `suggest-${t}`;
    b.textContent = t;
    b.title = tr("Add the tag \"{tag}\"", { tag: t });
    return b;
  }));
  box.hidden = !matches.length;
}
const inTagEntry = (li, el) => !!el && li.contains(el) && !!el.closest(".tag-input, .tag-suggestions");

manager.list.addEventListener("focusin", (e) => { if (e.target.matches(".tag-input")) showTagSuggestions(e.target); });
manager.list.addEventListener("input", (e) => { if (e.target.matches(".tag-input")) showTagSuggestions(e.target); });
// Clicking a suggestion keeps the focus in the field.
manager.list.addEventListener("pointerdown", (e) => { if (e.target.closest(".tag.suggest")) e.preventDefault(); });
manager.list.addEventListener("click", (e) => {
  const sug = e.target.closest(".tag.suggest");
  if (!sug) return;
  const li = sug.closest(".image-item");
  li.querySelector(".tag-input").value = "";
  addImageTag(li.dataset.value, sug.dataset.suggest);
});
manager.list.addEventListener("keydown", (e) => {
  if (e.target.matches(".tag-input")) {
    if (e.key === "Enter" || e.key === ",") { e.preventDefault(); addTagFrom(e.target); }
    else if (e.key === "ArrowDown") {
      const first = e.target.closest("li").querySelector(".tag.suggest");
      if (first) { e.preventDefault(); first.focus(); }
    }
    else if (e.key === "Backspace" && !e.target.value) {
      // Backspace in an empty field takes off the last tag.
      const n = imageInfo(e.target.closest("li").dataset.value);
      if (n && n.tags.length) {
        e.preventDefault();
        setImageTags(n.id, n.tags.slice(0, -1)).then(() => loadLibrary());
      }
    }
    return;
  }
  if (e.target.matches(".tag.suggest")) {
    const all = [...e.target.parentElement.children];
    const i = all.indexOf(e.target);
    const input = e.target.closest("li").querySelector(".tag-input");
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      input.value = "";
      addImageTag(e.target.closest("li").dataset.value, e.target.dataset.suggest);
    } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      e.preventDefault();
      all[Math.min(all.length - 1, Math.max(0, i + (e.key === "ArrowRight" ? 1 : -1)))].focus();
    } else if (e.key === "ArrowUp" || e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();   // Escape: back to the field, the dialog stays open
      input.focus();
    }
    return;
  }
  const li = e.target.closest(".image-item");
  if (li && (e.key === "Delete" || e.key === "Backspace") && li.querySelector(".image-del")) {
    e.preventDefault();
    deleteImage(li.dataset.value);
  }
});
// Leaving the field (not for its suggestions): a tag typed is added, the suggestions go away.
manager.list.addEventListener("focusout", (e) => {
  const li = e.target.closest(".image-item");
  if (!li || !e.target.closest(".tag-input, .tag-suggestions") || inTagEntry(li, e.relatedTarget)) return;
  li.querySelector(".tag-suggestions")?.remove();
  const input = li.querySelector(".tag-input");
  if (input && input.value.trim()) addTagFrom(input);
});
// Reordering: drag a tile by its handle, or press the arrow keys on it (Alt+arrows anywhere in it).
let imageDrag = null;   // the id of the image being dragged
/// Moves an image to `index` in the list, and saves the new order.
async function moveImage(id, index) {
  const ids = library.images.map((n) => n.id);
  const from = ids.indexOf(id);
  index = Math.max(0, Math.min(ids.length - 1, index));
  if (from < 0 || from === index) return;
  ids.splice(index, 0, ...ids.splice(from, 1));
  // Shown at once; the server's list follows.
  setLibrary({ ...library, images: ids.map((x) => imageInfo(x)) });
  render();
  await patch({ stickers: { order: ids } });
  await loadLibrary();
}
function clearImageDropMarks() {
  for (const el of manager.list.querySelectorAll(".drop-before, .drop-after")) {
    el.classList.remove("drop-before", "drop-after");
    delete el.dataset.where;
  }
}
manager.list.addEventListener("pointerup", (e) => {
  const li = e.target.closest(".image-item");
  if (li && imageDrag === null) li.draggable = false;
});
manager.list.addEventListener("dragstart", (e) => {
  const li = e.target.closest?.(".image-item");
  if (!li || !li.draggable) return;
  imageDrag = li.dataset.value;
  e.dataTransfer.effectAllowed = "move";
  e.dataTransfer.setData("application/x-vcam-image", imageDrag);
  requestAnimationFrame(() => li.classList.add("dragging"));
});
manager.list.addEventListener("dragend", (e) => {
  const li = e.target.closest?.(".image-item");
  if (li) {
    li.draggable = false;
    li.classList.remove("dragging");
  }
  imageDrag = null;
  clearImageDropMarks();
});
/// The tile nearest to a point: in the row under it (or the nearest row), then the nearest one
/// in that row. So the gaps and the edges of a row count too, such as the start of the first row.
function nearestImageTile(x, y) {
  let best = null, score = Infinity;
  for (const li of manager.list.querySelectorAll(".image-item")) {
    const r = li.getBoundingClientRect();
    const dy = Math.max(0, r.top - y, y - r.bottom), dx = Math.max(0, r.left - x, x - r.right);
    const d = dy * 1e4 + dx;
    if (d < score) { score = d; best = li; }
  }
  return best;
}
// Over the whole window, so that dropping beside the list (left of its first column) works too.
manager.dialog.addEventListener("dragover", (e) => {
  if (imageDrag === null) return;
  e.preventDefault();
  e.dataTransfer.dropEffect = "move";
  const li = nearestImageTile(e.clientX, e.clientY);
  if (!li || li.dataset.value === imageDrag) { clearImageDropMarks(); return; }
  const r = li.getBoundingClientRect();
  const where = e.clientX - r.left < r.width / 2 ? "before" : "after";
  if (li.dataset.where === where) return;
  clearImageDropMarks();
  li.classList.add(`drop-${where}`);
  li.dataset.where = where;
});
manager.dialog.addEventListener("drop", (e) => {
  if (imageDrag === null) return;
  e.preventDefault();
  const target = manager.list.querySelector("[data-where]");
  const id = imageDrag, after = target?.dataset.where === "after";
  clearImageDropMarks();
  if (!target) return;
  const ids = library.images.map((n) => n.id);
  const from = ids.indexOf(id);
  let to = ids.indexOf(target.dataset.value) + (after ? 1 : 0);
  if (from < to) to--;   // the dragged tile leaves its place first
  moveImage(id, to);
});
manager.list.addEventListener("keydown", (e) => {
  const li = e.target.closest(".image-item");
  if (!li) return;
  const onHandle = e.target.matches(".image-move");
  const keys = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 };
  const i = library.images.findIndex((n) => n.id === li.dataset.value);
  let to = null;
  if (e.key in keys && (onHandle || (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")))) {
    to = i + keys[e.key];
  } else if (onHandle && e.key === "Home") {
    to = 0;
  } else if (onHandle && e.key === "End") {
    to = library.images.length - 1;
  }
  if (to === null) return;
  e.preventDefault();
  e.stopPropagation();
  if (!onHandle) li.querySelector(".image-move").focus();
  moveImage(li.dataset.value, to);
}, true);
acceptDrops(manager.list);
