// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The language menu (below the cards), and following the language setting.

import { LANGUAGES, browserLanguage, chooseLanguage, lang, languageSetting, setLanguageSetting, tr } from "./i18n.js";
import { $, config, patch } from "./core.js";

/// Follows the language setting: reloads the page if it asks for another language.
export function followLanguage() {
  const setting = config.language || "auto";
  if (setting !== languageSetting) {
    try { localStorage.setItem("vcam.language", setting); } catch {}
    if (chooseLanguage(setting) !== lang) { location.reload(); return; }
    setLanguageSetting(setting);
  }
  // The menu's entries: Automatic (with the browser's language), then each language.
  const list = $("language-list");
  if (!list.children.length) {
    const auto = browserLanguage();
    const entries = [["auto", tr("Automatic ({name})", { name: LANGUAGES[auto] }), auto],
      ...Object.entries(LANGUAGES).map(([code, name]) => [code, name, code])];
    for (const [value, name, flagOf] of entries) {
      const li = document.createElement("li");
      li.role = "option";
      li.tabIndex = -1;
      li.dataset.value = value;
      if (value === "auto") li.classList.add("auto"); else li.lang = value;
      li.append(flag(flagOf), name);
      list.append(li);
    }
  }
  for (const li of list.children) li.setAttribute("aria-selected", String(li.dataset.value === setting));
  // The button shows the choice.
  const chosen = [...list.children].find((li) => li.dataset.value === setting) || list.firstElementChild;
  const button = $("language");
  if (button.dataset.value !== setting) {
    button.dataset.value = setting;
    const chev = document.createElement("span");
    chev.className = "chev";
    chev.textContent = "▾";
    chev.setAttribute("aria-hidden", "true");
    button.classList.toggle("auto", setting === "auto");
    button.replaceChildren(...[...chosen.childNodes].map((n) => n.cloneNode(true)), chev);
  }
}

// The language menu: opens upwards (it's at the bottom of the page); arrows, Enter, Escape.
function openLanguageMenu() {
  const list = $("language-list");
  list.hidden = false;
  $("language").setAttribute("aria-expanded", "true");
  (list.querySelector('[aria-selected="true"]') || list.firstElementChild).focus();
}
function closeLanguageMenu(refocus) {
  const list = $("language-list");
  if (list.hidden) return;
  list.hidden = true;
  $("language").setAttribute("aria-expanded", "false");
  if (refocus) $("language").focus();
}
function chooseLanguageEntry(li) {
  closeLanguageMenu(true);
  if (li.dataset.value !== (config.language || "auto")) patch({ language: li.dataset.value });
}
$("language").addEventListener("click", () => {
  if ($("language-list").hidden) openLanguageMenu(); else closeLanguageMenu(true);
});
$("language").addEventListener("keydown", (e) => {
  if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); openLanguageMenu(); }
});
$("language-list").addEventListener("click", (e) => {
  const li = e.target.closest('[role="option"]');
  if (li) chooseLanguageEntry(li);
});
$("language-list").addEventListener("keydown", (e) => {
  const opts = [...$("language-list").children];
  const i = opts.indexOf(document.activeElement);
  const moves = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: opts.length - 1 };
  if (e.key in moves) {
    e.preventDefault();
    opts[Math.max(0, Math.min(opts.length - 1, moves[e.key]))].focus();
  } else if ((e.key === "Enter" || e.key === " ") && i >= 0) {
    e.preventDefault();
    chooseLanguageEntry(opts[i]);
  } else if (e.key === "Escape") {
    e.preventDefault();
    closeLanguageMenu(true);
  } else if (e.key === "Tab") {
    closeLanguageMenu(false);
  }
});
// A click elsewhere closes it.
document.addEventListener("pointerdown", (e) => {
  if (!e.target.closest(".lang-menu")) closeLanguageMenu(false);
});
/// A language's flag, drawn (emoji flags don't show on Windows).
function flag(code) {
  const svg = {
    en: `<svg viewBox="0 0 60 40" aria-hidden="true"><g><path d="M0 0h60v40H0z" fill="#012169"/>
      <path d="M0 0l60 40M60 0L0 40" stroke="#fff" stroke-width="8"/>
      <path d="M0 0l60 40M60 0L0 40" stroke="#C8102E" stroke-width="3"/>
      <path d="M30 0v40M0 20h60" stroke="#fff" stroke-width="12"/>
      <path d="M30 0v40M0 20h60" stroke="#C8102E" stroke-width="7"/></g></svg>`,
    fr: `<svg viewBox="0 0 3 2" aria-hidden="true"><path d="M0 0h1v2H0z" fill="#002654"/><path d="M1 0h1v2H1z" fill="#fff"/><path d="M2 0h1v2H2z" fill="#CE1126"/></svg>`,
    de: `<svg viewBox="0 0 5 3" preserveAspectRatio="none" aria-hidden="true"><path d="M0 0h5v1H0z" fill="#000"/><path d="M0 1h5v1H0z" fill="#DD0000"/><path d="M0 2h5v1H0z" fill="#FFCE00"/></svg>`,
  }[code];
  const t = document.createElement("template");
  t.innerHTML = svg;
  return t.content.firstElementChild;
}
