// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// What every part of the page uses: the API, the settings and state, toasts, render().
// The page's scripts are ES modules; app.js, the entry point, imports them all. This one imports
// only i18n.js, so it has run before any other part, which may then use it as it loads.

import { lang, translatePage } from "./i18n.js";

export const $ = (id) => document.getElementById(id);

export const stored = (key, fallback) => { try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; } };
export const store = (key, value) => { try { localStorage.setItem(key, value); } catch {} };

translatePage();
export const num = (x, digits) => x.toLocaleString(lang, { minimumFractionDigits: digits, maximumFractionDigits: digits });

export const preview = $("preview");
export let config = null;
export let status = null;
export let dragging = false;       // don't overwrite a slider while the user moves it
// Imported bindings are read-only: other modules change these through their setters.
export const setConfig = (c) => { config = c; };
export const setStatus = (s) => { status = s; };
export const setDragging = (d) => { dragging = d; };

export async function api(method, path, body, headers) {
  const res = await fetch("/api" + path, { method, body, headers });
  const type = res.headers.get("content-type") || "";
  const data = type.includes("json") ? await res.json() : null;
  if (!res.ok) throw new Error((data && data.error) || `${res.status} ${res.statusText}`);
  return data;
}

let toastTimer;
export function toast(msg) {
  const t = $("toast");
  t.textContent = msg;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), 4000);
}

/// Counts the changes sent: a reading of the configuration started before one may be stale (see
/// app.js's refresh()).
export let changesSent = 0;

/// Whether changes are being prepared (a draft, on the server): then `config` is the draft, the
/// changes go to it, and the preview shows it, while the virtual camera keeps the live settings.
export let preparing = false;
export const setPreparing = (p) => { preparing = p; };
/// Where the settings shown are read and changed.
export const configPath = () => (preparing ? "/draft" : "/config");
/// For the background requests: the draft's background, while preparing.
export const draftQuery = (sep = "?") => (preparing ? `${sep}draft=true` : "");

/// Reads the settings shown: the draft's while there is one (another window may have applied or
/// started it), else the live ones.
export async function readConfig() {
  const draft = await api("GET", "/draft").catch(() => null);
  preparing = !!draft;
  return draft || api("GET", "/config");
}

/// Takes the settings a request answered with: the live ones, which aren't the ones shown while
/// preparing (then the draft is read again).
export async function adoptConfig(live) {
  config = preparing ? await readConfig() : live;
}

export async function patch(changes) {
  changesSent++;
  try {
    config = await api("PATCH", configPath(), JSON.stringify(changes), { "content-type": "application/json" });
  } catch (e) {
    toast(e.message);
    config = await readConfig().catch(() => config);
  }
  render();
}

export function setPressed(groupId, value) {
  for (const b of $(groupId).querySelectorAll("button")) {
    b.setAttribute("aria-pressed", String(b.dataset.value === value));
  }
}

/// Shows the settings (config) and the state (status): each part of the page draws itself, by
/// the function app.js gives (core.js imports none of the parts, which all import it).
let renderParts = () => {};
export const setRenderer = (fn) => { renderParts = fn; };
export function render() {
  if (config) renderParts();
}
