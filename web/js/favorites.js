// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Favorite links, in folders.

import { tr, trn } from "./i18n.js";
import { $, api, config, store, stored, toast } from "./core.js";
import { LINK_KINDS, every, isLink, useUrl } from "./background.js";

// --- favorite links -----------------------------------------------------------------------
let favorites = [];
/// A name for a link: its last meaningful path segment without placeholders (as vcam does).
function nameOf(url) {
  const rest = url.replace(/^[a-z]+:\/\//i, "").split(/[?#]/)[0].split(/[\/\\]/)
    .map((p) => { try { return decodeURIComponent(p); } catch { return p; } });
  const host = rest.shift();
  const seg = rest.filter((p) => !p.includes("{")).map((p) => p.replace(/\.[^.]*$/, ""))
    .filter((p) => (p.match(/\p{L}/gu) || []).length >= 3).pop();
  return seg || host;
}
export async function loadFavorites() {
  try { favorites = await api("GET", "/background/favorites"); } catch { favorites = []; }
  renderFavorites();
}
let favsKey = null;
/// An update interval, short: "10 min", "1 h", "1 d".
const shortEvery = (m) => m % 1440 === 0 ? tr("{n} d", { n: m / 1440 }) : m % 60 === 0 ? tr("{n} h", { n: m / 60 })
  : tr("{n} min", { n: m });

// Folded by default; how many show at once (the rest scroll) is set in Advanced. Both are
// remembered in this browser.
function setFavsOpen(open) {
  $("favs-toggle").setAttribute("aria-expanded", String(open));
  $("favs").hidden = !open;
  $("favs-rows-field").hidden = !open;
  $("favs-new-folder").hidden = !open;
}
$("favs-toggle").addEventListener("click", () => {
  const open = $("favs-toggle").getAttribute("aria-expanded") !== "true";
  store("vcam.fold.favorites", open ? "open" : "folded");
  setFavsOpen(open);
});
function setFavsRows(n) {
  n = Math.min(50, Math.max(1, Math.round(n) || 5));
  $("favs-rows").value = n;
  $("favs").style.setProperty("--fav-rows", n);
  return n;
}
$("favs-rows").addEventListener("change", (e) => store("vcam.favorites.rows", String(setFavsRows(+e.target.value))));

// The favorites are a tree: links and folders ({id, name, items}), shown as a flat list of rows
// (so each row has the same height), indented by depth. Open folders are remembered here.
const isFolder = (n) => Array.isArray(n.items);
let openFolders = new Set(); // read at startup, with the other view settings
const saveOpenFolders = () => store("vcam.favorites.open", JSON.stringify([...openFolders]));
function* favLinks(nodes) {
  for (const n of nodes) if (isFolder(n)) yield* favLinks(n.items); else yield n;
}
/// The node `id`, its parent's list and its index there.
function favFind(nodes, id) {
  for (let i = 0; i < nodes.length; i++) {
    if (nodes[i].id === id) return { node: nodes[i], list: nodes, index: i };
    if (isFolder(nodes[i])) { const f = favFind(nodes[i].items, id); if (f) return f; }
  }
  return null;
}
const favContains = (node, id) => isFolder(node) && node.items.some((n) => n.id === id || favContains(n, id));
const arrangement = (nodes) => nodes.map((n) => isFolder(n) ? { id: n.id, items: arrangement(n.items) } : { id: n.id });

/// Sends the new arrangement of `tree` (a changed copy of the favorites).
async function arrangeFavorites(tree) {
  try {
    favorites = await api("PUT", "/background/favorites/order", JSON.stringify(arrangement(tree)),
      { "content-type": "application/json" });
  } catch (e) {
    toast(e.message);
    await loadFavorites();
    return;
  }
  renderFavorites();
}
/// Moves `id` before or after `targetId`, or into the folder `targetId` (at the end).
function moveFavorite(id, targetId, where) {
  if (id === targetId) return;
  const tree = structuredClone(favorites);
  const from = favFind(tree, id);
  if (!from || favContains(from.node, targetId)) return; // not into itself
  from.list.splice(from.index, 1);
  if (targetId === null) {
    tree.push(from.node);
  } else {
    const to = favFind(tree, targetId);
    if (where === "into") {
      to.node.items.push(from.node);
      openFolders.add(to.node.id);
      saveOpenFolders();
    } else {
      to.list.splice(to.index + (where === "after" ? 1 : 0), 0, from.node);
    }
  }
  arrangeFavorites(tree);
}

async function favRequest(method, path, body) {
  try {
    favorites = await api(method, path, body && JSON.stringify(body), body && { "content-type": "application/json" });
    renderFavorites();
    return true;
  } catch (e) { toast(e.message); return false; }
}
$("favs-new-folder").addEventListener("click", async () => {
  const name = prompt(tr("Name of the new folder:"));
  if (name && name.trim()) await favRequest("POST", "/background/favorites/folders", { name });
});

function actionButton(text, label, onClick) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "fav-act";
  b.textContent = text;
  b.title = b.ariaLabel = label;
  b.addEventListener("click", (e) => { e.stopPropagation(); onClick(); });
  return b;
}

let favDrag = null; // the id being dragged
function favRow(n, depth, lb) {
  const li = document.createElement("li");
  li.style.setProperty("--depth", depth);
  li.dataset.id = n.id;
  li.setAttribute("role", "treeitem");
  li.setAttribute("aria-level", depth + 1);
  const folder = isFolder(n);
  // Drag handle: the row can only be dragged from it.
  const handle = document.createElement("span");
  handle.className = "fav-handle advanced";
  handle.textContent = "⋮⋮";
  handle.title = tr("Drag to move");
  handle.setAttribute("aria-hidden", "true");
  handle.addEventListener("pointerdown", () => { li.draggable = true; });
  const use = document.createElement("button");
  use.type = "button";
  use.className = "fav-use";
  const name = document.createElement("span");
  name.className = "fav-name";
  name.textContent = n.name;
  if (folder) {
    const open = openFolders.has(n.id);
    li.classList.add("fav-folder");
    li.setAttribute("aria-expanded", String(open));
    const chev = document.createElement("span");
    chev.className = "fav-chev";
    chev.innerHTML = `<svg width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M2 4l4 4 4-4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>`;
    const count = document.createElement("span");
    count.className = "fav-count";
    count.textContent = [...favLinks(n.items)].length;
    use.append(chev, name, count);
    use.title = open ? tr("Close the folder") : tr("Open the folder");
    use.addEventListener("click", () => {
      if (open) openFolders.delete(n.id); else openFolders.add(n.id);
      saveOpenFolders();
      focusAfterRender = n.id;
      favsKey = null;
      renderFavorites();
    });
  } else {
    li.classList.toggle("current", !!lb && lb.url === n.url && lb.refresh_minutes === n.refresh_minutes);
    // The link only shows on hover.
    use.title = n.refresh_minutes ? `${n.url}\n${tr("Updated {every}", { every: every(n.refresh_minutes) })}` : n.url;
    use.append(name);
    if (n.refresh_minutes) {
      const when = document.createElement("span");
      when.className = "fav-every";
      when.textContent = `🔄 ${shortEvery(n.refresh_minutes)}`;
      when.setAttribute("aria-label", tr("updated {every}", { every: every(n.refresh_minutes) }));
      use.append(when);
    }
    use.addEventListener("click", () => {
      $("bg-url").value = n.url;
      $("bg-refresh").value = n.refresh_minutes ? String(n.refresh_minutes) : "";
      useUrl(n.url, n.refresh_minutes);
    });
  }
  const rename = actionButton("✎", tr("Rename \"{name}\"", { name: n.name }), async () => {
    const name = prompt(folder ? tr("Name of the folder:") : tr("Name of this favorite:"), n.name);
    if (name && name.trim() && name !== n.name) await favRequest("PATCH", `/background/favorites/${n.id}`, { name });
  });
  const del = actionButton("×", folder ? tr("Delete the folder \"{name}\"", { name: n.name })
    : tr("Remove \"{name}\" from the favorites", { name: n.name }), async () => {
    const inside = folder ? [...favLinks(n.items)].length : 0;
    if (folder && (inside || n.items.length) &&
        !confirm(trn(inside, "Delete the folder \"{name}\" and the {n} favorite in it?",
          "Delete the folder \"{name}\" and the {n} favorites in it?", { name: n.name }))) return;
    await favRequest("DELETE", `/background/favorites/${n.id}`);
  });
  del.classList.add("fav-del");
  li.append(handle, use, rename, del);

  // Dragging: before or after a row, or into a folder (its middle).
  li.addEventListener("dragstart", (e) => {
    favDrag = n.id;
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("application/x-vcam-favorite", String(n.id));
    requestAnimationFrame(() => li.classList.add("dragging"));
  });
  li.addEventListener("dragend", () => {
    favDrag = null;
    li.draggable = false;
    li.classList.remove("dragging");
    clearDropMarks();
  });
  li.addEventListener("dragover", (e) => {
    if (favDrag === null || favDrag === n.id) return;
    const dragged = favFind(favorites, favDrag);
    if (dragged && favContains(dragged.node, n.id)) return; // into itself
    e.preventDefault();
    e.stopPropagation();
    e.dataTransfer.dropEffect = "move";
    const r = li.getBoundingClientRect();
    const y = (e.clientY - r.top) / r.height;
    const where = folder ? (y < .3 ? "before" : y > .7 ? "after" : "into") : (y < .5 ? "before" : "after");
    clearDropMarks();
    li.classList.add(`drop-${where}`);
    li.dataset.where = where;
  });
  li.addEventListener("dragleave", () => li.classList.remove("drop-before", "drop-after", "drop-into"));
  li.addEventListener("drop", (e) => {
    if (favDrag === null) return;
    e.preventDefault();
    e.stopPropagation();
    const id = favDrag, where = li.dataset.where;
    clearDropMarks();
    if (where) moveFavorite(id, n.id, where);
  });
  return li;
}
function clearDropMarks() {
  for (const el of $("favs").querySelectorAll(".drop-before, .drop-after, .drop-into")) {
    el.classList.remove("drop-before", "drop-after", "drop-into");
  }
}
// Below the last row: to the end of the top level.
$("favs").addEventListener("dragover", (e) => {
  if (favDrag === null) return;
  e.preventDefault();
  e.dataTransfer.dropEffect = "move";
  clearDropMarks();
});
$("favs").addEventListener("drop", (e) => {
  if (favDrag === null) return;
  e.preventDefault();
  moveFavorite(favDrag, null);
});

let focusAfterRender = null;
export function renderFavorites() {
  const ul = $("favs");
  const links = [...favLinks(favorites)].length;
  $("favs-box").hidden = !favorites.length;
  $("favs-title").textContent = tr("Favorites ({n})", { n: links });
  const lb = config && config.live_background;
  // Rebuilt only when something changed, so the polling doesn't steal focus or hover.
  const key = JSON.stringify([favorites, lb]);
  if (key === favsKey || favDrag !== null) return;
  favsKey = key;
  const rows = [];
  const add = (nodes, depth) => {
    for (const n of nodes) {
      rows.push(favRow(n, depth, lb));
      if (isFolder(n) && openFolders.has(n.id)) add(n.items, depth + 1);
    }
  };
  add(favorites, 0);
  ul.setAttribute("role", "tree");
  ul.replaceChildren(...rows);
  if (focusAfterRender !== null) {
    const row = ul.querySelector(`li[data-id="${focusAfterRender}"]`);
    row?.querySelector(document.activeElement?.classList.contains("fav-handle") ? ".fav-handle" : ".fav-use")?.focus();
    focusAfterRender = null;
  }
}
$("url-fav").addEventListener("click", async () => {
  const url = $("bg-url").value.trim();
  if (!isLink(url)) {
    toast(tr("Type or paste {kinds} first", { kinds: tr(LINK_KINDS) }));
    $("bg-url").focus();
    return;
  }
  const minutes = parseInt($("bg-refresh").value, 10) || null;
  const known = [...favLinks(favorites)].find((f) => f.url === url && f.refresh_minutes === minutes);
  const name = prompt(tr("Name of this favorite:"), known ? known.name : nameOf(url));
  if (name === null) return;
  if (await favRequest("POST", "/background/favorites", { name, url, refresh_minutes: minutes })) {
    toast(known ? tr("Favorite renamed") : tr("Added to the favorites"));
  }
});

setFavsOpen(stored("vcam.fold.favorites", "folded") === "open");
setFavsRows(+stored("vcam.favorites.rows", "5"));
try { openFolders = new Set(JSON.parse(stored("vcam.favorites.open", "[]"))); } catch {}
favsKey = null;
if (favorites.length) renderFavorites();
