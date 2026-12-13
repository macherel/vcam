// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// Starting the page; fitting the app window.

"use strict";

// Opened as an app window (vcam's tray icon, vcam --open-settings): fit the window to the page's
// full width, and to its height down to the stickers' settings, within maxAppWindow(). Once
// per window, so a reload doesn't undo the user's own resizing.
const appWindow = matchMedia("(display-mode: standalone)").matches;

// The largest the app window may be, frame included: 90% of the screen, so that it never covers
// it all and leaves room for panels and taskbars (on Wayland, the "available" screen includes
// GNOME's top bar).
const maxAppWindow = () => [Math.floor(screen.availWidth * 0.9), Math.floor(screen.availHeight * 0.9)];

// Right away, before the settings load (they may not, if vcam isn't running): the size the
// browser was started with may not fit this screen.
function keepAppWindowOnScreen() {
  const [maxW, maxH] = maxAppWindow();
  if (outerWidth > maxW || outerHeight > maxH) {
    resizeTo(Math.min(outerWidth, maxW), Math.min(outerHeight, maxH));
  }
}

async function fitAppWindow() {
  if (!appWindow) return;
  try {
    if (sessionStorage.getItem("vcam.fitted")) return;
    sessionStorage.setItem("vcam.fitted", "1");
  } catch {}
  const [maxW, maxH] = maxAppWindow();
  // Page area → window size: plus the frame (title bar, borders, shadows), which differs by
  // desktop.
  const outer = (w, h) => [w + outerWidth - innerWidth, h + outerHeight - innerHeight];
  // Width first: the height depends on the layout (one column below 920 px).
  const scrollbar = innerWidth - document.documentElement.clientWidth;
  const pageWidth = parseFloat(getComputedStyle(document.querySelector("main")).maxWidth) + scrollbar;
  resizeTo(Math.round(Math.min(outer(pageWidth, 0)[0], maxW)), outerHeight);
  await new Promise((r) => setTimeout(r, 150));
  // Down to the bottom of the page: the lowest card, then the language.
  const pageHeight = document.querySelector(".page-foot").getBoundingClientRect().bottom + scrollY;
  resizeTo(outerWidth, Math.round(Math.min(outer(0, pageHeight)[1], maxH)));
}

if (appWindow) keepAppWindowOnScreen();
refresh().then(loadDevices).then(loadLibrary).then(loadDecorations).then(loadFavorites)
  .then(fitAppWindow);
setInterval(refresh, 1000);
setPreview(previewOn);
