// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Preparing changes: while preparing, what is changed on the page goes to a draft, which the
// preview shows; the virtual camera keeps showing the live settings until the draft is applied.

import { tr } from "./i18n.js";
import { $, api, preparing, render, setConfig, setPreparing, toast } from "./core.js";

let busy = false;

/// Starts, applies or discards the draft; `after`: whether changes are then being prepared.
async function act(method, path, after, done) {
  if (busy) return;
  busy = true;
  try {
    setConfig(await api(method, path));
    setPreparing(after);
    if (done) toast(done);
  } catch (e) {
    toast(e.message);
  } finally {
    busy = false;
  }
  render();
}

$("draft-start").addEventListener("click", () => act("POST", "/draft", true));
$("draft-apply").addEventListener("click", () =>
  act("POST", "/draft/apply", false, tr("Changes applied: video apps see them now")));
$("draft-discard").addEventListener("click", () => act("DELETE", "/draft", false));

export function renderDraft() {
  $("draft-start").hidden = preparing;
  $("draft-bar").hidden = !preparing;
  $("preview-card").classList.toggle("preparing", preparing);
}
