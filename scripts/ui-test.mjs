// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Drives the vcam web UI in headless Chrome through the DevTools protocol (real mouse/keyboard
// input) and checks the results through the REST API.
// Needs Node.js 22+ (built-in WebSocket) and google-chrome. Start vcam first (e.g. with --dump and
// --config-dir in a temporary folder, so your saved settings are not changed), then:
//   node scripts/ui-test.mjs http://127.0.0.1:8137 /tmp/vcam-ui-shots
import { spawn } from "node:child_process";
import { writeFileSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [base, outDir] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (path, init) => (await fetch(base + path, init)).json();
let failures = 0;
const check = (ok, what) => { console.log(`${ok ? "PASS" : "FAIL"} ${what}`); if (!ok) failures++; };

const profile = mkdtempSync(join(tmpdir(), "vcam-ui-"));
const chrome = spawn("google-chrome", [
  "--headless=new", "--disable-gpu", "--no-first-run", `--user-data-dir=${profile}`,
  "--remote-debugging-port=9333", "--window-size=1400,1100", "about:blank",
], { stdio: "ignore" });

let ws, nextId = 1;
const pending = new Map();
const consoleErrors = [];
function send(method, params = {}) {
  const id = nextId++;
  ws.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
}
async function evaluate(expr) {
  const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.text + " " + JSON.stringify(r.exceptionDetails.exception?.description));
  return r.result.value;
}
const rect = (sel) => evaluate(`(() => { const r = document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect();
  return { x: r.x, y: r.y, w: r.width, h: r.height }; })()`);
async function mouse(type, x, y) {
  await send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1, pointerType: "mouse" });
}
async function click(sel) {
  // Real mouse clicks land at screen coordinates: bring the element into view first.
  await evaluate(`document.querySelector(${JSON.stringify(sel)}).scrollIntoView({ block: "center" })`);
  await sleep(50);
  const r = await rect(sel);
  await mouse("mousePressed", r.x + r.w / 2, r.y + r.h / 2);
  await mouse("mouseReleased", r.x + r.w / 2, r.y + r.h / 2);
}
async function drag(from, to, steps = 8) {
  await mouse("mousePressed", from.x, from.y);
  for (let i = 1; i <= steps; i++) {
    await mouse("mouseMoved", from.x + ((to.x - from.x) * i) / steps, from.y + ((to.y - from.y) * i) / steps);
    await sleep(30);
  }
  await mouse("mouseReleased", to.x, to.y);
}
async function key(k, code = k) {
  const keyCode = { ArrowRight: 39, ArrowLeft: 37, ArrowDown: 40, ArrowUp: 38, Enter: 13, Escape: 27, " ": 32 }[k] || 0;
  for (const type of ["rawKeyDown", "keyUp"]) {
    await send("Input.dispatchKeyEvent", { type, key: k, code, windowsVirtualKeyCode: keyCode });
  }
}
async function shot(name, sel, pad = 12) {
  const r = await rect(sel);
  const clip = { x: Math.max(0, r.x - pad), y: Math.max(0, r.y - pad), width: r.w + 2 * pad, height: r.h + 2 * pad, scale: 1 };
  const { data } = await send("Page.captureScreenshot", { format: "png", clip });
  writeFileSync(join(outDir, `${name}.png`), Buffer.from(data, "base64"));
}

try {
  // Connect to the page target.
  let target;
  for (let i = 0; i < 50 && !target; i++) {
    try { target = (await (await fetch("http://127.0.0.1:9333/json/list")).json()).find((t) => t.type === "page"); }
    catch { await sleep(100); }
  }
  ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener("open", r));
  ws.addEventListener("message", (m) => {
    const msg = JSON.parse(m.data);
    if (msg.id && pending.has(msg.id)) {
      const p = pending.get(msg.id); pending.delete(msg.id);
      msg.error ? p.reject(new Error(msg.error.message)) : p.resolve(msg.result);
    } else if (msg.method === "Runtime.exceptionThrown") {
      consoleErrors.push(msg.params.exceptionDetails.text);
    } else if (msg.method === "Runtime.consoleAPICalled" && msg.params.type === "error") {
      consoleErrors.push(msg.params.args.map((a) => a.value).join(" "));
    }
  });
  await send("Runtime.enable");
  await send("Page.enable");
  await send("Page.navigate", { url: base + "/" });
  await sleep(2500);

  // Start from a known state.
  await api("/api/config", { method: "PATCH", headers: { "content-type": "application/json" },
    body: JSON.stringify({ overlay: { enabled: true, style: "classic", x: 0.7, y: 0.6, size: 0.3 } }) });
  await sleep(1500);

  // 1. Closed picker beside the toggle.
  const row = await rect(".neko-row");
  const btn = await rect("#neko-picker-button");
  const seg = await rect("#neko");
  check(Math.abs((btn.y + btn.h / 2) - (seg.y + seg.h / 2)) < 6 && btn.x + btn.w < seg.x + 2, "picker sits before the On/Off toggle, vertically centred");
  check(await evaluate(`document.getElementById("neko-picker-list").hidden`), "list is closed initially");
  check((await evaluate(`document.getElementById("neko-picker-img").src`)).endsWith("/nekos/classic.svg"), "closed picker shows the selected cat");
  await shot("picker-closed", ".neko-row");

  // 2. Click opens it.
  await click("#neko-picker-button");
  await sleep(300);
  check(!(await evaluate(`document.getElementById("neko-picker-list").hidden`)), "click opens the list");
  check(await evaluate(`document.getElementById("neko-picker-button").getAttribute("aria-expanded")`) === "true", "aria-expanded=true when open");
  const nekoList = await api("/api/nekos");
  const shown = await evaluate(`[...document.querySelectorAll('#neko-picker-list [role=option]')].map((o) => o.dataset.value || o.dataset.action)`);
  check(JSON.stringify(shown) === JSON.stringify([...nekoList.styles.map((n) => n.id), ...(nekoList.folder ? ["add"] : [])]),
    `list shows every cat from /api/nekos, then "+" (${shown.length} entries)`);
  check(await evaluate(`document.querySelectorAll('#neko-picker-list .neko-del').length`) === nekoList.styles.filter((n) => n.custom).length,
    "only the user's own images have a delete button");
  const list = await rect("#neko-picker-list");
  const card = await rect("#settings-card");
  check(list.x >= card.x - 1 && list.x + list.w <= card.x + card.w + 1, "open list stays within the settings card");
  await shot("picker-open", "#neko-picker-list", 4);
  await shot("picker-open-context", "#settings-card", 0);

  // 3. Keyboard: ArrowRight -> kuro, Enter selects.
  await key("ArrowRight");
  await sleep(100);
  check(await evaluate(`document.querySelector('#neko-picker-list .focused').dataset.value`) === "kuro", "ArrowRight moves to the next cat");
  await key("Enter");
  await sleep(800);
  check((await api("/api/config")).overlay.style === "kuro", "Enter selects it (server has style=kuro)");
  check(await evaluate(`document.getElementById("neko-picker-list").hidden`), "list closes after choosing");
  check((await evaluate(`document.getElementById("neko-picker-img").src`)).endsWith("/nekos/kuro.svg"), "button now shows the black cat");

  // 4. Mouse: open and click Neon.
  await click("#neko-picker-button");
  await sleep(200);
  await click("#neko-opt-neon");
  await sleep(800);
  check((await api("/api/config")).overlay.style === "neon", "clicking a cat selects it (style=neon)");
  check(await evaluate(`document.getElementById("neko-picker-list").hidden`), "list closes after a click");

  // 5. Escape and outside click close without changing anything.
  await click("#neko-picker-button");
  await sleep(200);
  await key("ArrowDown");
  await key("Escape");
  await sleep(300);
  check(await evaluate(`document.getElementById("neko-picker-list").hidden`), "Escape closes the list");
  check((await api("/api/config")).overlay.style === "neon", "Escape doesn't change the style");
  await click("#neko-picker-button");
  await sleep(200);
  await mouse("mousePressed", 30, 30); await mouse("mouseReleased", 30, 30);
  await sleep(200);
  check(await evaluate(`document.getElementById("neko-picker-list").hidden`), "clicking elsewhere closes the list");

  // 6. Drag the cat in the preview, then resize it with the corner grip.
  const before = (await api("/api/config")).overlay;
  const box = await rect("#neko-box");
  await drag({ x: box.x + box.w / 2, y: box.y + box.h / 2 }, { x: box.x + box.w / 2 - 250, y: box.y + box.h / 2 - 120 });
  await sleep(800);
  const moved = (await api("/api/config")).overlay;
  check(moved.x < before.x - 0.1 && moved.y < before.y - 0.1, `dragging moves the cat (x ${before.x.toFixed(2)}→${moved.x.toFixed(2)}, y ${before.y.toFixed(2)}→${moved.y.toFixed(2)})`);
  const grip = await rect("#neko-grip");
  await drag({ x: grip.x + grip.w / 2, y: grip.y + grip.h / 2 }, { x: grip.x + 80, y: grip.y + 90 });
  await sleep(800);
  const resized = (await api("/api/config")).overlay;
  check(resized.size > moved.size + 0.05, `dragging the corner resizes it (size ${moved.size.toFixed(2)}→${resized.size.toFixed(2)})`);
  const box2 = await rect("#neko-box");
  await shot("preview-after-drag", ".preview", 0);
  check(Math.abs(box2.w / box2.h - 0.92) < 0.03, "drag box keeps the cat's proportions");

  // 7. Live preview switch: off stops preview requests (so the page doesn't keep the camera on),
  // the cat can still be placed, the choice survives a reload, on resumes the preview.
  await evaluate(`(() => { window.__previews = 0; const f = window.fetch;
    window.fetch = (u, ...a) => { if (String(u).includes("/api/preview")) window.__previews++; return f(u, ...a); }; })()`);
  await click("#preview-on");
  await sleep(300);
  await evaluate(`window.__previews = 0`);
  await sleep(2000);
  check(await evaluate(`window.__previews`) === 0, "preview off: no preview requests");
  check(!(await evaluate(`document.getElementById("preview").hasAttribute("src")`)), "preview off: no frame shown");
  check((await evaluate(`document.getElementById("preview-overlay").textContent`)).includes("Preview off"), "preview off: says so");
  const offBox = await rect("#neko-box");
  check(offBox.w > 10 && (await evaluate(`getComputedStyle(document.getElementById("neko-box")).backgroundImage`)).includes("/nekos/"), "preview off: the cat's box shows the cat");
  const beforeOff = (await api("/api/config")).overlay;
  await drag({ x: offBox.x + offBox.w / 2, y: offBox.y + offBox.h / 2 }, { x: offBox.x + offBox.w / 2 + 120, y: offBox.y + offBox.h / 2 + 40 });
  await sleep(800);
  check((await api("/api/config")).overlay.x > beforeOff.x + 0.05, "preview off: the cat can still be dragged");
  await shot("preview-off", "#preview-card", 0);
  await send("Page.reload");
  await sleep(2500);
  check(!(await evaluate(`document.getElementById("preview-on").checked`)), "preview off is remembered after a reload");
  await evaluate(`(() => { window.__previews = 0; const f = window.fetch;
    window.fetch = (u, ...a) => { if (String(u).includes("/api/preview")) window.__previews++; return f(u, ...a); }; })()`);
  await click("#preview-on");
  await sleep(1500);
  check(await evaluate(`window.__previews`) > 3, "preview on again: frames are requested");
  check(await evaluate(`document.getElementById("preview").hasAttribute("src")`), "preview on again: a frame is shown");

  // 8. Devices card: the frame rate menu follows what the camera offers. The card starts folded:
  // unfold it, or Apply can't be clicked.
  if (await evaluate(`document.getElementById("devices-card").classList.contains("folded")`)) {
    await click("#devices-title .fold");
    await sleep(200);
  }
  check(!(await evaluate(`document.getElementById("devices-body").hidden`)), "the Devices card unfolds");
  const setSelect = (id, value) => evaluate(`(() => { const el = document.getElementById(${JSON.stringify(id)});
    el.value = ${JSON.stringify(String(value))}; el.dispatchEvent(new Event("change", { bubbles: true })); })()`);
  const options = (id) => evaluate(`[...document.getElementById(${JSON.stringify(id)}).options].map((o) => o.value)`);
  const value = (id) => evaluate(`document.getElementById(${JSON.stringify(id)}).value`);
  const devices = await api("/api/devices");
  const camPath = (await api("/api/config")).camera.device;
  const cam = devices.cameras.find((c) => c.path === camPath);
  const offered = (fmt, w, h) => cam.formats.filter((f) => f.input_format === fmt)
    .flatMap((f) => f.sizes).filter((sz) => sz.width === w && sz.height === h).flatMap((sz) => sz.fps);
  check(cam.formats.every((f) => f.sizes.every((sz) => Array.isArray(sz.fps))), "/api/devices lists the frame rates of every size");
  const autoLabel = await evaluate(`document.querySelector('#cam-format option[value="auto"]').textContent`);
  check(/Auto \(\w+\)/.test(autoLabel), `"Auto" names the format it uses (${autoLabel})`);
  const mjpegRates = offered("mjpeg", 1280, 720).map(String);
  check(JSON.stringify(await options("cam-fps")) === JSON.stringify([...new Set(mjpegRates)]),
    `frame rate menu = the camera's rates for MJPEG 1280x720 (${await options("cam-fps")})`);
  if (cam.formats.some((f) => f.input_format === "yuyv")) {
    await setSelect("cam-format", "yuyv");
    await sleep(100);
    const yuyvRates = [...new Set(offered("yuyv", +((await value("cam-size")).split("x")[0]), +((await value("cam-size")).split("x")[1])).map(String))];
    check(JSON.stringify(await options("cam-fps")) === JSON.stringify(yuyvRates), `switching to YUYV lists YUYV's rates (${yuyvRates})`);
    check(yuyvRates.includes(await value("cam-fps")), `the frame rate moved to an offered one (${await value("cam-fps")} fps)`);
    const [sw, sh] = (await value("cam-size")).split("x").map(Number);
    const fps = Number(await value("cam-fps"));
    await click("#dev-apply");
    await sleep(2000);
    const st = await api("/api/status");
    check(st.camera.format === "YUYV" && st.camera.width === sw && st.camera.height === sh,
      `the camera delivers exactly the chosen mode (${st.camera.format} ${st.camera.width}x${st.camera.height} @ ${fps} fps)`);
    await setSelect("cam-format", "auto");
    await sleep(100);
    await setSelect("cam-size", "1280x720");
    await sleep(100);
    await click("#dev-apply");
    await sleep(2000);
    const st2 = await api("/api/status");
    check(st2.camera.width === 1280 && (await api("/api/config")).camera.format === "auto", "back to Auto 1280x720");
  }

  // 9. Devices card: when the camera turns off once no app uses it.
  check((await options("cam-idle")).includes("never"), "the camera-off menu offers Never");
  for (const [v, want] of [["never", "never"], ["10", 10], ["3", 3]]) {
    await setSelect("cam-idle", v);
    await sleep(100);
    check(!(await evaluate(`document.getElementById("dev-apply").disabled`)), `choosing ${v} enables Apply`);
    await click("#dev-apply");
    await sleep(1000);
    check((await api("/api/config")).camera_idle_timeout === want, `Apply saves camera_idle_timeout = ${v}`);
  }

  // 10. Dropping an image file on the preview makes it the background.
  {
    const img = join(profile, "drop-bg.png");
    // 2x2 opaque PNG.
    writeFileSync(img, Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEElEQVR4nGNQaDgARAwQCgAkDgWBfAdHdAAAAABJRU5ErkJggg==", "base64"));
    await api("/api/background", { method: "DELETE" });
    await evaluate(`document.querySelector(".preview").scrollIntoView({ block: "center" })`);
    await sleep(100);
    const r = await rect(".preview");
    const at = { x: r.x + r.w / 2, y: r.y + r.h / 2 };
    const data = { items: [], files: [img], dragOperationsMask: 1 };
    await send("Input.dispatchDragEvent", { type: "dragEnter", ...at, data });
    await send("Input.dispatchDragEvent", { type: "dragOver", ...at, data });
    await sleep(100);
    check(await evaluate(`getComputedStyle(document.querySelector(".preview .drop-target")).display === "grid"`),
      "dragging a file over the preview shows the drop hint");
    await send("Input.dispatchDragEvent", { type: "drop", ...at, data });
    await sleep(1500);
    const cfg = await api("/api/config");
    check(cfg.has_background_image && cfg.mode === "image", "dropping it on the preview sets the background (mode image)");
    check(!(await evaluate(`document.querySelector(".preview").classList.contains("dropping")`)), "the drop hint goes away");
  }

  check(consoleErrors.length === 0, `no JavaScript errors${consoleErrors.length ? ": " + consoleErrors.join("; ") : ""}`);
} catch (e) {
  console.log("FAIL exception:", e.message);
  failures++;
} finally {
  ws?.close();
  chrome.kill();
  console.log(failures ? `${failures} check(s) failed` : "all checks passed");
  process.exit(failures ? 1 : 0);
}
