// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The Status card and the window title.

import { tr, trn } from "./i18n.js";
import { $, config, status } from "./core.js";
import { label } from "./background.js";

export function renderStatus() {
  const live = $("live");
  if (!status) {
    live.className = "pill down";
    $("live-text").textContent = tr("disconnected");
    document.title = tr("vcam (disconnected)");
    return;
  }
  // The frame rate in the window title, while the camera runs.
  document.title = status.camera_active ? `vcam · ${status.fps.toFixed(1)} fps` : "vcam";
  live.className = "pill live";
  $("live-text").textContent = `${status.fps.toFixed(1)} fps`;
  $("m-fps").textContent = status.fps.toFixed(1);
  $("m-comp").textContent = status.composite_ms.toFixed(1);
  $("m-seg").textContent = config && config.mode !== "passthrough" ? status.segmentation_ms.toFixed(1) : "–";
  const c = status.camera, o = status.output;
  $("s-camera").textContent = c.name ? `${c.name} (${c.device})` : c.device;
  const n = status.readers;
  $("s-use").textContent =
    n === null ? tr("always on (the virtual camera doesn't report its viewers)")
    : n > 0 ? trn(n, "on: {n} app using the virtual camera", "on: {n} apps using the virtual camera")
    : config && config.camera_idle_timeout === "never" ? tr("always on (set to never turn off)")
    : status.camera_active ? tr("on for this preview (no app is using the virtual camera)")
    : tr("off: no app is using the virtual camera");
  // Known once the camera has been on (it starts off when no app is using the virtual camera).
  $("s-format").textContent = !c.format ? "–" : `${c.format} ${c.width}×${c.height}` +
    (config && (config.camera.width !== c.width || config.camera.height !== c.height)
      ? " " + tr("(asked {size})", { size: `${config.camera.width}×${config.camera.height}` }) : "");
  $("s-output").textContent = `${o.device} ${o.width}×${o.height}`;
  $("out-hint").textContent = o.device === "dump"
    ? tr("Debug mode (--dump): frames go to a file, not to a virtual camera.")
    : tr("This is what video apps receive from the virtual camera ({device}). Drop an image or a video on it to use it as the background.", { device: o.device });
  $("s-model").textContent = status.model
    ? `${label(status.model.choice)} · ${status.model.input_width}×${status.model.input_height}`
    : tr("none (passthrough only)");
  const u = status.uptime_seconds;
  $("s-uptime").textContent = `${Math.floor(u / 3600)}h ${String(Math.floor(u / 60) % 60).padStart(2, "0")}m`;
  $("s-version").textContent = status.version;
  $("save-hint").textContent = status.settings_file
    ? tr("Changes are saved to {file} and restored at the next start.", { file: status.settings_file })
    : tr("Changes are not saved (vcam was started with --no-save).");
  $("error").hidden = !status.last_error;
  $("error").textContent = status.last_error || "";
}
