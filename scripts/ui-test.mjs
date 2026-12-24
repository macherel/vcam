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

  // Start from a known state: one sticker, the classic cat.
  const stickers = async () => (await api("/api/config")).stickers;
  await api("/api/config", { method: "PATCH", headers: { "content-type": "application/json" },
    body: JSON.stringify({ stickers: { enabled: true, disabled: [], order: [],
      items: [{ id: 1, x: 0.7, y: 0.6, size: 0.3, wave: true, image: "classic" }] } }) });
  await send("Page.reload");
  await sleep(2500);
  const boxSel = '#sticker-boxes .sticker-box[data-id="1"]';
  const dialogOpen = () => evaluate(`document.getElementById("sticker-config").open`);
  const hover = async (sel) => { const r = await rect(sel); await mouse("mouseMoved", r.x + r.w / 2, r.y + r.h / 2); await sleep(150); };

  // 1. The sticker's box in the preview, with its gear and cross on hover.
  check(await evaluate(`document.querySelectorAll("#sticker-boxes .sticker-box").length`) === 1, "one sticker box in the preview");
  check(!(await dialogOpen()), "its settings are closed initially");
  await hover(boxSel);
  check(await evaluate(`getComputedStyle(document.querySelector('${boxSel} .box-tools')).display`) === "flex", "hovering shows its gear and ×");
  await shot("sticker-hover", ".preview", 0);

  // 2. The gear opens its settings, with every image to choose from.
  await click(boxSel + " .box-config");
  await sleep(600);
  check(await dialogOpen(), "the gear opens the sticker's settings");
  const lib = await api("/api/stickers");
  const shown = await evaluate(`[...document.querySelectorAll('#sticker-images [role=option]')].map((o) => o.dataset.value).filter(Boolean)`);
  check(JSON.stringify(shown) === JSON.stringify(lib.images.map((n) => n.id)),
    `the settings list every image from /api/stickers (${shown.length} entries)`);
  check(await evaluate(`document.activeElement.dataset.value`) === "classic", "the current image has the focus");
  await shot("sticker-settings", "#sticker-config", 0);

  // 3. Keyboard: ArrowRight -> kuro, Enter selects.
  await key("ArrowRight");
  await sleep(100);
  check(await evaluate(`document.activeElement.dataset.value`) === "kuro", "ArrowRight moves to the next image");
  await key("Enter");
  await sleep(800);
  check((await stickers()).items[0].image === "kuro", "Enter selects it (server has image=kuro)");
  check(await evaluate(`document.querySelector('#sticker-images [aria-selected=true]').dataset.value`) === "kuro", "the list shows it selected");

  // 4. Mouse: click Neon.
  await click('#sticker-images [data-value="neon"]');
  await sleep(800);
  check((await stickers()).items[0].image === "neon", "clicking an image selects it (image=neon)");

  // 5. Escape closes; the cross removes the sticker, "+ Image" adds one.
  await key("Escape");
  await sleep(300);
  check(!(await dialogOpen()), "Escape closes the settings");
  check((await stickers()).items[0].image === "neon", "closing doesn't change the image");
  await click("#sticker-add");
  await sleep(1000);
  check((await stickers()).items.length === 2 && await dialogOpen(), '"+" adds a sticker and opens its settings');
  await key("Escape");
  await sleep(300);
  await hover('#sticker-boxes .sticker-box[data-id="2"]');
  await click('#sticker-boxes .sticker-box[data-id="2"] .box-remove');
  await sleep(800);
  check((await stickers()).items.length === 1, "the × removes the sticker");

  // 6. Drag the sticker in the preview, then resize it with the corner grip.
  const before = (await stickers()).items[0];
  const box = await rect(boxSel);
  await drag({ x: box.x + box.w / 2, y: box.y + box.h / 2 }, { x: box.x + box.w / 2 - 250, y: box.y + box.h / 2 - 120 });
  await sleep(800);
  const moved = (await stickers()).items[0];
  check(moved.x < before.x - 0.1 && moved.y < before.y - 0.1, `dragging moves the sticker (x ${before.x.toFixed(2)}→${moved.x.toFixed(2)}, y ${before.y.toFixed(2)}→${moved.y.toFixed(2)})`);
  const grip = await rect(boxSel + " .grip");
  await drag({ x: grip.x + grip.w / 2, y: grip.y + grip.h / 2 }, { x: grip.x + 80, y: grip.y + 90 });
  await sleep(800);
  const resized = (await stickers()).items[0];
  check(resized.size > moved.size + 0.05, `dragging the corner resizes it (size ${moved.size.toFixed(2)}→${resized.size.toFixed(2)})`);
  const box2 = await rect(boxSel);
  await shot("preview-after-drag", ".preview", 0);
  check(Math.abs(box2.w / box2.h - 0.92) < 0.03, "drag box keeps the cat's proportions");

  // 6b. Tilt it with the round handle (from the top to the right: a quarter turn), then with R,
  // and mirror it with M; the box turns with it.
  const turner = await rect(boxSel + " .turner");
  const centre = { x: box2.x + box2.w / 2, y: box2.y + box2.h / 2 };
  await drag({ x: turner.x + turner.w / 2, y: turner.y + turner.h / 2 }, { x: centre.x + 120, y: centre.y + 1 });
  await sleep(800);
  const turned = (await stickers()).items[0];
  check(turned.angle === 90, `dragging the round handle tilts the sticker, held straight near 90° (angle ${turned.angle})`);
  check(Math.abs(turned.x - resized.x) < 1e-3 && Math.abs(turned.size - resized.size) < 1e-3, "tilting doesn't move or resize it");
  check((await evaluate(`document.querySelector('${boxSel}').style.transform`)) === "rotate(90deg)", "the box turns with it");
  await key("r", "KeyR");
  await sleep(500);
  check((await stickers()).items[0].angle === 95, "R tilts it 5° more");
  await key("m", "KeyM");
  await sleep(500);
  check((await stickers()).items[0].flip === true, "M mirrors it");
  check(await evaluate(`document.querySelector('${boxSel}').classList.contains("flipped")`), "the box knows it's mirrored");
  await shot("preview-tilted", ".preview", 0);
  await api("/api/config", { method: "PATCH", headers: { "content-type": "application/json" },
    body: JSON.stringify({ stickers: { update: [{ id: 1, angle: 0, flip: false }] } }) });
  await send("Page.reload");
  await sleep(2500);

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
  const offBox = await rect(boxSel);
  check(offBox.w > 10 && (await evaluate(`getComputedStyle(document.querySelector('${boxSel}'), "::before").backgroundImage`)).includes("/stickers/"), "preview off: the sticker's box shows its image");
  const beforeOff = (await stickers()).items[0];
  await drag({ x: offBox.x + offBox.w / 2, y: offBox.y + offBox.h / 2 }, { x: offBox.x + offBox.w / 2 + 120, y: offBox.y + offBox.h / 2 + 40 });
  await sleep(800);
  check((await stickers()).items[0].x > beforeOff.x + 0.05, "preview off: the sticker can still be dragged");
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

  // 11. Preparing changes: the page changes the draft, the virtual camera keeps the live settings.
  {
    const draftOf = async () => (await fetch(base + "/api/draft")).status === 200 ? api("/api/draft") : null;
    await api("/api/background", { method: "DELETE" });
    await click("#mode button[data-value='blur']");
    await sleep(500);
    check(await evaluate(`document.getElementById("draft-bar").hidden`), "not preparing: no draft bar");
    await click("#draft-start");
    await sleep(500);
    check(!(await evaluate(`document.getElementById("draft-bar").hidden`)) && (await draftOf()) !== null,
      "Prepare starts a draft and shows its bar");
    check(await evaluate(`document.getElementById("draft-start").hidden`), "Prepare hides while preparing");
    await click("#mode button[data-value='passthrough']");
    await sleep(500);
    check((await draftOf())?.mode === "passthrough" && (await api("/api/config")).mode === "blur",
      "a change while preparing goes to the draft only");
    check(await evaluate(`document.querySelector("#mode button[data-value='passthrough']").getAttribute("aria-pressed") === "true"`),
      "the page shows the draft");
    await sleep(1500); // a refresh of the page must keep showing the draft
    check(await evaluate(`document.querySelector("#mode button[data-value='passthrough']").getAttribute("aria-pressed") === "true"`),
      "the page keeps showing the draft after refreshing");
    await shot("preparing", "#preview-card");
    await click("#draft-discard");
    await sleep(500);
    check((await draftOf()) === null && (await api("/api/config")).mode === "blur", "Discard throws the draft away");
    check(await evaluate(`document.getElementById("draft-bar").hidden && document.querySelector("#mode button[data-value='blur']").getAttribute("aria-pressed") === "true"`),
      "after Discard the page shows the live settings");

    await click("#draft-start");
    await sleep(500);
    await click("#mode button[data-value='passthrough']");
    await sleep(500);
    // A background dropped while preparing is the draft's.
    const img = join(profile, "drop-bg.png");
    await evaluate(`document.querySelector(".preview").scrollIntoView({ block: "center" })`);
    await sleep(100);
    const r = await rect(".preview");
    const at = { x: r.x + r.w / 2, y: r.y + r.h / 2 };
    const data = { items: [], files: [img], dragOperationsMask: 1 };
    await send("Input.dispatchDragEvent", { type: "dragEnter", ...at, data });
    await send("Input.dispatchDragEvent", { type: "dragOver", ...at, data });
    await send("Input.dispatchDragEvent", { type: "drop", ...at, data });
    await sleep(1500);
    const d = await draftOf();
    check(d?.has_background_image && d.mode === "image" && !(await api("/api/config")).has_background_image,
      "a background dropped while preparing is the draft's only");
    await click("#draft-apply");
    await sleep(800);
    const live = await api("/api/config");
    check((await draftOf()) === null && live.mode === "image" && live.has_background_image, "Apply makes the draft live");
    check(await evaluate(`document.getElementById("draft-bar").hidden`), "after Apply, no draft bar");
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
