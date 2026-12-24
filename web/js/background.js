// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The Background card: mode, blur, model; the image, by file, link or drop.

import { lang, tr } from "./i18n.js";
import { $, api, config, draftQuery, dragging, patch, render, setConfig, setDragging, setPressed, status, toast } from "./core.js";

/// The Background card: mode, blur, model, matte, the image.
export function renderBackground() {
  const ft = config.features;
  const modeOn = { blur: ft.blur, image: ft.background_image, passthrough: true };
  setPressed("mode", modeOn[config.mode] ? config.mode : "passthrough");
  const segAvailable = config.model !== null;
  for (const b of $("mode").querySelectorAll("button")) {
    b.hidden = !modeOn[b.dataset.value];
    b.disabled = (b.dataset.value !== "passthrough" && !segAvailable) ||
                 (b.dataset.value === "image" && !config.has_background_image);
    b.title = b.disabled && b.dataset.value === "image" ? tr("Upload a background image first") : "";
  }
  if (!dragging) {
    $("blur").value = config.blur_radius;
    $("smoothing").value = config.smoothing;
  }
  $("blur-value").textContent = $("blur").value;
  $("smoothing-value").textContent = Number($("smoothing").value).toFixed(2);
  $("blur").disabled = config.mode !== "blur";

  const available = status ? status.available_models : [];
  setPressed("model", config.model);
  for (const b of $("model").querySelectorAll("button")) {
    b.disabled = !available.includes(b.dataset.value);
    b.title = b.disabled ? tr("Not installed") : "";
  }
  $("model-state").textContent = status && status.loading_model ? tr("loading {model}…", { model: label(status.loading_model) }) : "";
  $("smoothing-field").hidden = config.model !== "mediapipe";
  $("matte-field").hidden = config.model !== "rvm";
  setPressed("matte", String(config.matte_resolution));
  // Same pixel count as a 16:9 frame of that many lines; more than the output adds nothing.
  const outPixels = config.output.width * config.output.height;
  for (const b of $("matte").querySelectorAll("button")) {
    const lines = Number(b.dataset.value);
    b.disabled = lines * lines * 16 / 9 > outPixels * 1.01 && lines !== config.matte_resolution;
    b.title = b.disabled ? tr("Higher than the output resolution") : "";
  }

  if (!uploading) {
    const kind = config.background_kind;
    $("drop-title").textContent = kind ? tr("Replace the background") : tr("Choose or drop a file");
    const lb = config.live_background;
    $("drop-hint").textContent = lb ? tr("Current: image from a link, updated {every}", { every: every(lb.refresh_minutes) }) : tr(({
      image: "Current: still image",
      animation: "Current: animation (plays in a loop)",
      video: "Current: video (plays in a loop)",
    })[kind] || (status && status.video_backgrounds === false
      ? "Image or animated GIF · fills the frame (videos need ffmpeg)"
      : "Image, animated GIF or video · fills the frame"));
  }
  $("thumb").hidden = !config.has_background_image;
  $("thumb-ph").hidden = config.has_background_image;
  $("remove-bg").hidden = !config.has_background_image;
  // A live background's thumbnail changes with each new image.
  const ls = status && status.live_background;
  const thumbKey = `${bgVersion}-${(ls && ls.slot) || ""}${draftQuery("-")}`;
  if (config.has_background_image && $("thumb").dataset.v !== thumbKey) {
    $("thumb").dataset.v = thumbKey;
    $("thumb").src = `/api/background?v=${thumbKey}-${Date.now()}${draftQuery("&")}`;
  }
}

export const every = (m) => m === 1 ? tr("every minute") : m === 60 ? tr("every hour") : m === 1440 ? tr("every day")
  : m % 60 === 0 ? tr("every {n} hours", { n: m / 60 }) : tr("every {n} min", { n: m });
let bgVersion = 0;          // cache-buster for the background thumbnail
let liveShown = null;   // the live link last put in the form, so typing in it isn't overwritten

/// The live link (in the form) and what it shows.
export function renderLive() {
  const lb = config.live_background;
  const key = lb ? `${lb.refresh_minutes} ${lb.url}` : null;
  if (key !== liveShown && document.activeElement !== $("bg-url")) {
    // The live link was stopped (e.g. a file was uploaded): clear it from the form.
    if (!lb && liveShown && liveShown.endsWith(" " + $("bg-url").value)) {
      $("bg-url").value = "";
      $("bg-refresh").value = "";
    }
    liveShown = key;
    if (lb) {
      $("bg-url").value = lb.url;
      const sel = $("bg-refresh");
      if (![...sel.options].some((o) => o.value === String(lb.refresh_minutes))) {
        sel.add(new Option(tr("Update {every}", { every: every(lb.refresh_minutes) }), String(lb.refresh_minutes)));
      }
      sel.value = String(lb.refresh_minutes);
    }
  }
  const ls = status && status.live_background;
  const el = $("live-state");
  el.hidden = !lb;
  if (!lb) return;
  const when = ls && ls.slot
    ? new Date(ls.slot * 1000).toLocaleString(lang, { weekday: "short", hour: "2-digit", minute: "2-digit" })
    : null;
  el.textContent = ls && ls.error ? tr("Last update failed: {error}", { error: ls.error })
    : when ? tr("Showing the image of {when}. Checks for a new one {every}.", { when, every: every(lb.refresh_minutes) })
    : tr("Downloading the newest image…");
  el.style.color = ls && ls.error ? "var(--danger)" : "";
}

export const label = (m) => ({ rvm: "RVM", mediapipe: "MediaPipe" })[m] || m;

// --- controls ---------------------------------------------------------------------------
$("mode").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b && !b.disabled) patch({ mode: b.dataset.value });
});
$("model").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b && !b.disabled) patch({ model: b.dataset.value });
});
$("matte").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b && !b.disabled) patch({ matte_resolution: Number(b.dataset.value) });
});

function slider(id, key, parse) {
  let timer;
  const el = $(id);
  el.addEventListener("input", () => {
    setDragging(true);
    render();
    clearTimeout(timer);
    timer = setTimeout(() => patch({ [key]: parse(el.value) }), 120);
  });
  el.addEventListener("change", () => {
    clearTimeout(timer);
    setDragging(false);
    patch({ [key]: parse(el.value) });
  });
}
slider("blur", "blur_radius", (v) => parseInt(v, 10));
slider("smoothing", "smoothing", (v) => parseFloat(v));

let uploading = false;
/// Uploads a chosen or dropped file. Then, unless its link is known already (`locate: false`),
/// asks vcam where the file is (browsers don't tell) and puts its path in the link field, so it
/// can be kept with ☆.
async function upload(file, { locate = true } = {}) {
  if (!file || uploading) return;
  const isImage = /^image\/(jpeg|png|webp|gif)$/.test(file.type);
  const isVideo = file.type.startsWith("video/") || /\.(mp4|m4v|webm|mov|mkv|avi)$/i.test(file.name);
  if (!isImage && !isVideo) {
    toast(tr("Please choose an image (JPEG, PNG, WebP, GIF) or a video"));
    return;
  }
  if (isVideo && status && !status.video_backgrounds) {
    toast(tr("Video backgrounds need ffmpeg, which is not installed on this computer"));
    return;
  }
  if (file.size > 300 * 1024 * 1024) {
    toast(tr("That file is larger than 300 MB"));
    return;
  }
  const ok = await setBackground(isVideo ? tr("Uploading and checking the video…") : tr("Uploading…"),
    () => api("PUT", "/background" + draftQuery(), file, { "content-type": file.type || "application/octet-stream" }));
  if (ok && locate && config.features.background_image && config.features.background_links) {
    let path = "";
    try {
      path = (await api("GET", `/background/locate?name=${encodeURIComponent(file.name)}&size=${file.size}`)).path;
    } catch {} // not in the user's folders: no link to show
    showLink(path);
  }
}
/// Links vcam can read: web links, file:// links and paths of files on the computer running vcam.
export const isLink = (url) => /^(https?|file):\/\//i.test(url) || /^(~|\/|\\\\|[a-z]:[\\/])/i.test(url);
export const LINK_KINDS = "an http://, https:// or file:// link, or the full path of a file";

/// Downloads the background from a link (vcam fetches it: browsers can't read most sites' images,
/// nor local files). `minutes`: refresh interval, or nothing to download once.
export async function useUrl(url, minutes, { keep = false } = {}) {
  url = (url || "").trim();
  if (!url || uploading) return;
  if (!isLink(url)) {
    toast(tr("Please use {kinds}", { kinds: tr(LINK_KINDS) }));
    return;
  }
  const body = minutes ? { url, refresh_minutes: minutes } : { url };
  const ok = await setBackground(/^https?:/i.test(url) ? tr("Downloading…") : tr("Reading…"),
    () => api("PUT", "/background/url" + draftQuery(), JSON.stringify(body), { "content-type": "application/json" }));
  // A live link stays in the form (it's the current setting); a one-off one is done.
  if (ok && !minutes && !keep) $("bg-url").value = "";
  if (ok) { liveShown = null; $("bg-url").blur(); }
}
/// Runs a background change, shows progress, then switches to image mode. Returns whether it worked.
async function setBackground(progress, request) {
  uploading = true;
  $("drop-title").textContent = progress;
  $("url-go").disabled = true;
  try {
    setConfig(await request());
    bgVersion++;
    render();
    await patch({ mode: "image" });
    return true;
  } catch (e) {
    toast(e.message);
    return false;
  } finally {
    uploading = false;
    $("url-go").disabled = false;
    render();
  }
}
$("url-form").addEventListener("submit", (e) => { e.preventDefault(); useUrl($("bg-url").value, parseInt($("bg-refresh").value, 10)); });

/// The link of a dragged image: its web address, or for a file, its file:// link when the
/// browser tells it (Chromium doesn't for files from the file manager).
function linkOf(dt) {
  const uri = (dt.getData("text/uri-list") || "").split(/\r?\n/).find((l) => l && !l.startsWith("#"));
  const link = (uri || dt.getData("text/plain") || "").trim();
  return isLink(link) ? link : "";
}
/// Puts a dropped image's link in the link field, so it can be kept with ☆.
function showLink(link) {
  $("bg-url").value = link;
  $("bg-refresh").value = "";
}
/// A dropped image: its link goes in the link field. A file is uploaded (an image dragged from a
/// web page comes with its file too); a link alone is downloaded.
function dropped(dt) {
  const link = linkOf(dt);
  if (link) showLink(link);
  if (dt.files && dt.files.length) return upload(dt.files[0], { locate: !link });
  if (link) return useUrl(link, null, { keep: true });
  const text = (dt.getData("text/plain") || "").trim();
  if (text) toast(tr("Please drop an image, or {kinds}", { kinds: tr(LINK_KINDS) }));
}
// The link field takes dropped images and links too: it gets their link, to use or keep with ☆.
const urlField = $("bg-url");
const dragsSomething = (e) => e.dataTransfer &&
  Array.from(e.dataTransfer.types).some((t) => ["Files", "text/uri-list", "text/plain"].includes(t));
urlField.addEventListener("dragover", (e) => {
  if (!dragsSomething(e)) return;
  e.preventDefault();
  e.stopPropagation();
  e.dataTransfer.dropEffect = "copy";
  urlField.classList.add("over");
});
urlField.addEventListener("dragleave", () => urlField.classList.remove("over"));
urlField.addEventListener("drop", (e) => {
  e.preventDefault(); // replace the field's text instead of inserting at the caret
  e.stopPropagation();
  urlField.classList.remove("over");
  const link = linkOf(e.dataTransfer);
  if (link) {
    showLink(link);
    urlField.focus();
  } else if (e.dataTransfer.files && e.dataTransfer.files.length) {
    // The browser hides where the file is (until it's dropped a second time): ask vcam.
    const file = e.dataTransfer.files[0];
    api("GET", `/background/locate?name=${encodeURIComponent(file.name)}&size=${file.size}`)
      .then((r) => { showLink(r.path); urlField.focus(); })
      .catch(() => toast(tr("This file wasn't found in your folders: paste its path instead (e.g. ~/Pictures/beach.jpg)")));
  } else {
    toast(tr("Please drop an image, or {kinds}", { kinds: tr(LINK_KINDS) }));
  }
});
$("file").addEventListener("change", (e) => { upload(e.target.files[0]); e.target.value = ""; });
const drop = $("drop");
drop.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); $("file").click(); } });
drop.addEventListener("dragover", (e) => { e.preventDefault(); drop.classList.add("over"); });
drop.addEventListener("dragleave", () => drop.classList.remove("over"));
drop.addEventListener("drop", (e) => {
  e.preventDefault();
  drop.classList.remove("over");
  dropped(e.dataTransfer);
});
// The preview takes dropped files too. Counting enter/leave keeps the hint from flickering
// while the pointer crosses the cat box and the overlays.
const previewBox = document.querySelector(".preview");
let dragDepth = 0;
const hasFiles = (e) => e.dataTransfer &&
  Array.from(e.dataTransfer.types).some((t) => t === "Files" || t === "text/uri-list");
previewBox.addEventListener("dragenter", (e) => {
  if (!hasFiles(e)) return;
  e.preventDefault();
  dragDepth++;
  previewBox.classList.add("dropping");
});
previewBox.addEventListener("dragover", (e) => {
  if (!hasFiles(e)) return;
  e.preventDefault();
  e.dataTransfer.dropEffect = "copy";
});
previewBox.addEventListener("dragleave", () => {
  if (--dragDepth <= 0) { dragDepth = 0; previewBox.classList.remove("dropping"); }
});
previewBox.addEventListener("drop", (e) => {
  if (!hasFiles(e)) return;
  e.preventDefault();
  dragDepth = 0;
  previewBox.classList.remove("dropping");
  dropped(e.dataTransfer);
});
$("remove-bg").addEventListener("click", async () => {
  try {
    setConfig(await api("DELETE", "/background" + draftQuery()));
    render();
  } catch (e) { toast(e.message); }
});
