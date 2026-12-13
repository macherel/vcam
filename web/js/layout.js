// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Folding cards, the Advanced switches and the help tooltips.

import { tr } from "./i18n.js";
import { $, config, store, stored } from "./core.js";
import { placeStickerBoxes } from "./sticker-boxes.js";
import { previewOn, previewTimer, schedulePreview, setPreviewFolded } from "./preview.js";

// --- folding cards, advanced settings, help ----------------------------------------------------

function setupFold(card, titleId, bodyId, key, openByDefault, onToggle) {
  const title = $(titleId);
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "fold";
  btn.setAttribute("aria-controls", bodyId);
  btn.innerHTML = `<svg width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M2 4l4 4 4-4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>`;
  btn.append(title.textContent);
  title.replaceChildren(btn);
  const apply = (open) => {
    btn.setAttribute("aria-expanded", String(open));
    $(bodyId).hidden = !open;
    $(card).classList.toggle("folded", !open);
    onToggle?.(open);
  };
  btn.addEventListener("click", () => {
    const open = btn.getAttribute("aria-expanded") !== "true";
    store(key, open ? "open" : "folded");
    apply(open);
  });
  apply(stored(key, openByDefault ? "open" : "folded") === "open");
}

setupFold("preview-card", "preview-title", "preview-body", "vcam.fold.preview", true, (open) => {
  setPreviewFolded(!open);
  if (open && previewOn) {
    $("preview-overlay").textContent = tr("Waiting for frames…");
    $("preview-overlay").hidden = false;
    schedulePreview(0);
  } else if (!open) {
    clearTimeout(previewTimer);
  }
  if (open && config) placeStickerBoxes();
});
setupFold("devices-card", "devices-title", "devices-body", "vcam.fold.devices", false);

// Each card has its own "Advanced" switch.
/// `was`: the key this switch's choice used to be kept under, if any.
function setupAdvanced(card, inputId, key, was) {
  const apply = (on) => {
    $(card).classList.toggle("show-advanced", on);
    $(inputId).checked = on;
    updateHelpButtons();
  };
  $(inputId).addEventListener("change", (e) => {
    store(key, e.target.checked ? "on" : "off");
    apply(e.target.checked);
  });
  return () => apply(stored(key, was ? stored(was, "off") : "off") === "on");
}

// Help texts are hidden; hovering (or focusing, or tapping) the "?" next to what they explain
// shows them in a tooltip. Read when shown, as some are filled in later.
const helpButtons = [];
const helpTip = document.createElement("div");
helpTip.className = "help-tip";
helpTip.id = "help-tip";
helpTip.setAttribute("role", "tooltip");
helpTip.hidden = true;
document.body.append(helpTip);
let helpShownBy = null;

function showHelp(btn, texts) {
  const shown = texts.filter((p) => !p.hidden && p.textContent.trim());
  if (!shown.length) return hideHelp();
  helpTip.replaceChildren(...shown.map((p) => {
    const q = document.createElement("p");
    q.innerHTML = p.innerHTML;
    return q;
  }));
  helpTip.hidden = false;
  helpShownBy = btn;
  btn.setAttribute("aria-expanded", "true");
  btn.setAttribute("aria-describedby", "help-tip");
  // Below the "?", or above it when there's no room; kept within the window.
  const b = btn.getBoundingClientRect(), t = helpTip.getBoundingClientRect();
  const left = Math.max(8, Math.min(b.left + b.width / 2 - t.width / 2, innerWidth - t.width - 8));
  const below = b.bottom + 6, above = b.top - 6 - t.height;
  helpTip.style.left = `${left}px`;
  helpTip.style.top = `${below + t.height <= innerHeight - 8 || above < 8 ? below : above}px`;
}
function hideHelp() {
  helpTip.hidden = true;
  if (helpShownBy) {
    helpShownBy.setAttribute("aria-expanded", "false");
    helpShownBy.removeAttribute("aria-describedby");
  }
  helpShownBy = null;
}
{
  const groups = new Map();
  for (const p of document.querySelectorAll(".help[data-help]")) {
    if (!groups.has(p.dataset.help)) groups.set(p.dataset.help, []);
    groups.get(p.dataset.help).push(p);
  }
  for (const [anchorId, texts] of groups) {
    const anchor = $(anchorId);
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "help-btn";
    btn.textContent = "?";
    btn.setAttribute("aria-expanded", "false");
    const what = anchor.textContent.trim().replace(/\s+/g, " ");
    btn.setAttribute("aria-label", tr("Help: {what}", { what }));
    btn.addEventListener("mouseenter", () => showHelp(btn, texts));
    btn.addEventListener("mouseleave", hideHelp);
    btn.addEventListener("focus", () => showHelp(btn, texts));
    btn.addEventListener("blur", hideHelp);
    btn.addEventListener("click", (e) => {
      e.preventDefault(); // inside a label: don't tick its checkbox
      // Touch screens have no hover: a tap shows it, another tap hides it.
      if (helpShownBy === btn && e.pointerType !== "mouse") hideHelp();
      else showHelp(btn, texts);
    });
    anchor.insertBefore(btn, anchor.querySelector(":scope > .value"));
    helpButtons.push([btn, texts]);
  }
  addEventListener("keydown", (e) => { if (e.key === "Escape") hideHelp(); });
  addEventListener("scroll", hideHelp, { passive: true, capture: true });
  addEventListener("resize", hideHelp);
}

/// A "?" shows only when something it explains can show.
export function updateHelpButtons() {
  const off = (p) => p.closest(".advanced") && !p.closest(".card")?.classList.contains("show-advanced");
  for (const [btn, texts] of helpButtons) {
    btn.hidden = texts.every((p) => p.closest("[hidden]") || off(p));
    if (btn.hidden && helpShownBy === btn) hideHelp();
  }
}
setupAdvanced("settings-card", "settings-advanced", "vcam.advanced")();
setupAdvanced("effects-card", "effects-advanced", "vcam.advanced.effects", "vcam.advanced")();
setupAdvanced("devices-card", "devices-advanced", "vcam.advanced.devices")();
