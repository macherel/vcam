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

export async function patch(changes) {
  changesSent++;
  try {
    config = await api("PATCH", "/config", JSON.stringify(changes), { "content-type": "application/json" });
  } catch (e) {
    toast(e.message);
    config = await api("GET", "/config").catch(() => config);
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
