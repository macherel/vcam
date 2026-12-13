// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// What every part of the page uses: the API, the settings and state, toasts, render().
// The page's scripts are plain scripts sharing one global scope, loaded in order (see
// index.html): each one may use what the ones before it define, and anything from inside a
// function.

"use strict";
const $ = (id) => document.getElementById(id);

const stored = (key, fallback) => { try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; } };
const store = (key, value) => { try { localStorage.setItem(key, value); } catch {} };

// The language: the setting (remembered here too, so the page is translated right away), or the
// browser's. The fixed texts are translated once; changing the language reloads the page.
let languageSetting = "auto";
try { languageSetting = localStorage.getItem("vcam.language") || "auto"; } catch {}
lang = chooseLanguage(languageSetting);
translatePage();
const num = (x, digits) => x.toLocaleString(lang, { minimumFractionDigits: digits, maximumFractionDigits: digits });

const preview = $("preview");
let config = null;
let status = null;
let dragging = false;       // don't overwrite a slider while the user moves it
let bgVersion = 0;          // cache-buster for the background thumbnail

async function api(method, path, body, headers) {
  const res = await fetch("/api" + path, { method, body, headers });
  const type = res.headers.get("content-type") || "";
  const data = type.includes("json") ? await res.json() : null;
  if (!res.ok) throw new Error((data && data.error) || `${res.status} ${res.statusText}`);
  return data;
}

let toastTimer;
function toast(msg) {
  const t = $("toast");
  t.textContent = msg;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), 4000);
}

async function patch(changes) {
  try {
    config = await api("PATCH", "/config", JSON.stringify(changes), { "content-type": "application/json" });
  } catch (e) {
    toast(e.message);
    config = await api("GET", "/config").catch(() => config);
  }
  render();
}

function setPressed(groupId, value) {
  for (const b of $(groupId).querySelectorAll("button")) {
    b.setAttribute("aria-pressed", String(b.dataset.value === value));
  }
}

/// Shows the settings (config) and the state (status): each part of the page draws itself.
function render() {
  if (!config) return;
  followLanguage();
  renderFeatures();
  renderBackground();
  renderStickers();
  renderDecoration();
  renderLive();
  renderFavorites();
  updateHelpButtons();
}

async function refresh() {
  try {
    status = await api("GET", "/status");
    if (!dragging && !stickerDrag) config = await api("GET", "/config");
  } catch {
    status = null;
  }
  renderStatus();
  render();
  if (!devForm) renderDevices();
}
