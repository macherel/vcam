// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The Devices card.

import { tr, trn } from "./i18n.js";
import { $, adoptConfig, api, config, render, status, toast } from "./core.js";

// --- devices --------------------------------------------------------------------------------
let devices = { cameras: [], outputs: [] };
export let devForm = null;          // pending, not yet applied device settings (null = in sync)
const OUTPUT_SIZES = [[640, 360], [854, 480], [960, 540], [1280, 720], [1600, 900], [1920, 1080]];
// Used only for cameras that don't list their frame rates.
const FPS_CHOICES = [10, 15, 20, 24, 25, 30, 60];
const sizeKey = (w, h) => `${w}x${h}`;
// vcam's preference order for format "auto" (see capture.rs).
const AUTO_ORDER = ["mjpeg", "yuyv", "nv12", "grey"];

/// What a camera offers in a format ("auto" resolves to the format vcam would pick):
/// { format, fourcc, sizes: [{width, height, max_fps, fps: [...]}] } (largest size first).
function cameraModes(cam, format) {
  const readable = cam ? cam.formats.filter((f) => f.input_format) : [];
  const effective = format === "auto"
    ? AUTO_ORDER.find((x) => readable.some((f) => f.input_format === x))
    : format;
  const sizes = new Map();
  for (const f of readable.filter((f) => f.input_format === effective)) {
    for (const sz of f.sizes) {
      const k = sizeKey(sz.width, sz.height);
      const prev = sizes.get(k);
      const fps = [...new Set([...(prev ? prev.fps : []), ...(sz.fps || [])])].sort((a, b) => b - a);
      sizes.set(k, { ...sz, fps, max_fps: Math.max(sz.max_fps || 0, prev ? prev.max_fps || 0 : 0) || null });
    }
  }
  const fourcc = readable.find((f) => f.input_format === effective)?.fourcc;
  return {
    format: effective,
    fourcc,
    sizes: [...sizes.values()].sort((a, b) => b.width * b.height - a.width * a.height),
  };
}

/// Frame rates offered for a size (highest first), or the generic list if the camera doesn't say.
function frameRates(modes, width, height) {
  const sz = modes.sizes.find((s) => s.width === width && s.height === height);
  return sz && sz.fps.length ? sz.fps : null;
}

function option(value, text, selected, disabled) {
  const o = document.createElement("option");
  o.value = value; o.textContent = text; o.selected = !!selected; o.disabled = !!disabled;
  return o;
}

function fill(select, options) {
  select.replaceChildren(...options);
}

function currentDevices() {
  return devForm || {
    camera: { ...config.camera },
    output: { ...config.output },
    camera_idle_timeout: config.camera_idle_timeout,
  };
}

const IDLE_CHOICES = [0, 1, 3, 5, 10, 30, 60, 300, 600, "never"];
const idleText = (s) => s === "never" ? tr("Never (keep it on)")
  : s === 0 ? tr("Right away")
  : s < 60 ? trn(s, "After {n} second", "After {n} seconds")
  : trn(+(s / 60).toFixed(1), "After {n} minute", "After {n} minutes");

export function renderDevices() {
  if (!config) return;
  const d = currentDevices();
  const cams = devices.cameras;
  const cam = cams.find((c) => c.path === d.camera.device);

  // Camera list (virtual devices marked; vcam's own output can't be its input).
  const camOpts = cams.map((c) => option(c.path, `${c.path} — ${c.name}${c.loopback ? " " + tr("(virtual)") : ""}`,
    c.path === d.camera.device, c.path === d.output.device));
  if (!cam) camOpts.unshift(option(d.camera.device, `${d.camera.device} ${tr("(not found)")}`, true));
  fill($("cam-device"), camOpts);

  // Formats vcam can read on that camera ("Auto" shows the one it would pick).
  const fmts = cam ? cam.formats.filter((f) => f.input_format) : [];
  const auto = cameraModes(cam, "auto");
  const fmtOpts = [option("auto", auto.fourcc ? tr("Auto ({format})", { format: auto.fourcc }) : tr("Auto"), d.camera.format === "auto")];
  for (const f of fmts) {
    if (!fmtOpts.some((o) => o.value === f.input_format)) {
      fmtOpts.push(option(f.input_format, f.fourcc, d.camera.format === f.input_format));
    }
  }
  fill($("cam-format"), fmtOpts);

  // Sizes offered in that format, with the highest frame rate at each.
  const modes = cameraModes(cam, d.camera.format);
  const want = sizeKey(d.camera.width, d.camera.height);
  const sizeOpts = modes.sizes.map((sz) => option(sizeKey(sz.width, sz.height),
    `${sz.width}×${sz.height}${sz.max_fps ? " · " + tr("up to {n} fps", { n: Math.round(sz.max_fps) }) : ""}`,
    sizeKey(sz.width, sz.height) === want));
  if (!modes.sizes.some((sz) => sizeKey(sz.width, sz.height) === want)) {
    sizeOpts.unshift(option(want, `${d.camera.width}×${d.camera.height}${modes.sizes.length ? " " + tr("(not offered)") : ""}`, true));
  }
  fill($("cam-size"), sizeOpts);

  // Frame rates the camera offers at that size and format.
  const rates = frameRates(modes, d.camera.width, d.camera.height);
  const fpsList = rates || FPS_CHOICES.slice().reverse();
  const fpsOpts = fpsList.map((f) => option(f, `${f} fps`, f === d.camera.fps));
  if (!fpsList.includes(d.camera.fps)) {
    fpsOpts.unshift(option(d.camera.fps, `${d.camera.fps} fps ${tr("(not offered)")}`, true));
  }
  fill($("cam-fps"), fpsOpts);

  // Only known for the camera in use: another camera may or may not have the control.
  const sameCam = status && d.camera.device === status.camera.device;
  const supported = !sameCam || status.camera.framerate_control;
  $("cam-steady").checked = d.camera.steady_framerate;
  $("cam-steady").disabled = !supported;
  $("cam-steady-hint").textContent = supported
    ? tr("In the dark, the camera keeps its full frame rate (picture a bit darker) instead of slowing down to brighten it.")
    : tr("This camera doesn't offer this setting.");

  const outs = devices.outputs;
  const outOpts = outs.map((o) => option(o.path, `${o.path} — ${o.name}`, o.path === d.output.device));
  if (!outs.some((o) => o.path === d.output.device)) {
    outOpts.unshift(option(d.output.device, d.output.device, true));
  }
  fill($("out-device"), outOpts);

  const outWant = sizeKey(d.output.width, d.output.height);
  const outSizes = OUTPUT_SIZES.map(([w, h]) => option(sizeKey(w, h), `${w}×${h}`, sizeKey(w, h) === outWant));
  if (!OUTPUT_SIZES.some(([w, h]) => sizeKey(w, h) === outWant)) {
    outSizes.unshift(option(outWant, `${d.output.width}×${d.output.height}`, true));
  }
  fill($("out-size"), outSizes);

  const idle = d.camera_idle_timeout;
  const idleOpts = IDLE_CHOICES.map((t) => option(t, idleText(t), t === idle));
  if (!IDLE_CHOICES.includes(idle)) idleOpts.unshift(option(idle, idleText(idle), true));
  fill($("cam-idle"), idleOpts);

  $("dev-apply").disabled = !devForm;
  $("dev-reset").hidden = !devForm;
}

function onDeviceInput(e) {
  const d = currentDevices();
  const changed = e ? e.target.id : "";
  const [cw, ch] = $("cam-size").value.split("x").map(Number);
  const [ow, oh] = $("out-size").value.split("x").map(Number);
  const camera = {
    device: $("cam-device").value,
    format: $("cam-format").value,
    width: cw,
    height: ch,
    fps: Number($("cam-fps").value),
    steady_framerate: $("cam-steady").checked,
  };
  // Another camera: start from its best format.
  if (changed === "cam-device" && camera.device !== d.camera.device) camera.format = "auto";
  // Keep the choices consistent with what the camera offers.
  const modes = cameraModes(devices.cameras.find((c) => c.path === camera.device), camera.format);
  if (modes.sizes.length && !modes.sizes.some((s) => s.width === camera.width && s.height === camera.height)) {
    // The size isn't offered in this format/camera: take the largest one.
    camera.width = modes.sizes[0].width;
    camera.height = modes.sizes[0].height;
  }
  const rates = frameRates(modes, camera.width, camera.height);
  if (rates && !rates.includes(camera.fps)) camera.fps = rates[0]; // keep the rate if offered, else the highest
  devForm = {
    camera,
    output: { device: $("out-device").value, width: ow, height: oh },
    camera_idle_timeout: $("cam-idle").value === "never" ? "never" : Number($("cam-idle").value),
  };
  if (JSON.stringify(devForm) === JSON.stringify({
    camera: config.camera, output: config.output, camera_idle_timeout: config.camera_idle_timeout,
  })) devForm = null;
  renderDevices();
}
for (const id of ["cam-device", "cam-format", "cam-size", "cam-fps", "cam-steady", "cam-idle", "out-device", "out-size"]) {
  $(id).addEventListener("change", onDeviceInput);
}

export async function loadDevices() {
  try { devices = await api("GET", "/devices"); } catch (e) { toast(e.message); }
  renderDevices();
}
$("dev-refresh").addEventListener("click", loadDevices);
$("dev-reset").addEventListener("click", () => { devForm = null; renderDevices(); });
$("dev-apply").addEventListener("click", async () => {
  if (!devForm) return;
  const btn = $("dev-apply");
  btn.disabled = true;
  btn.textContent = tr("Applying…");
  try {
    await adoptConfig(await api("PATCH", "/config", JSON.stringify(devForm), { "content-type": "application/json" }));
    devForm = null;
    toast(tr("Devices updated"));
  } catch (e) {
    toast(e.message);
  } finally {
    btn.textContent = tr("Apply");
    render();
    renderDevices();
  }
});
