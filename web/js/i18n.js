// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

// The web UI in English, French and German.
//
// index.html is written in English. Its fixed texts (markup) are translated when the page loads,
// by looking each text up in these tables; the texts built by the script go through tr() and
// trn(). The tables are keyed by the English text; {name} marks a value filled in at run time.
// A text with a singular and a plural is keyed by its English plural and has both forms.
import fr from "./locales/fr.js";
import de from "./locales/de.js";

export const LANGUAGES = { en: "English", fr: "Français", de: "Deutsch" };

// The translations, one file per language (js/locales/).
const TRANSLATIONS = { fr, de };

/// The language setting ("auto", "en", "fr" or "de"), remembered in this browser too so the page
/// is translated right away; the server's copy (config.language) is followed by language.js.
export let languageSetting = "auto";
try { languageSetting = localStorage.getItem("vcam.language") || "auto"; } catch {}
export const setLanguageSetting = (setting) => { languageSetting = setting; };

/// The page's language: "en", "fr" or "de". Changing it reloads the page.
export const lang = chooseLanguage(languageSetting);

/// The language for a setting: "auto" (or nothing) follows the system's language, as the tray
/// menu does (the server fills it in the page), else the browser's languages.
export function chooseLanguage(setting) {
  if (setting && setting !== "auto") return LANGUAGES[setting] ? setting : "en";
  return autoLanguage();
}
/// The language "Automatic" stands for: the system's, else the browser's, else English.
export function autoLanguage() {
  const system = document.querySelector('meta[name="vcam-system-language"]')?.content;
  return LANGUAGES[system] ? system : browserLanguage();
}
function browserLanguage() {
  for (const tag of navigator.languages || [navigator.language]) {
    const code = String(tag || "").slice(0, 2).toLowerCase();
    if (LANGUAGES[code]) return code;
  }
  return "en";
}

/// Fills in {name} with vars.name; numbers are written the language's way (1,5 in French).
function fillIn(text, vars) {
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (m, k) => {
    if (!(k in vars)) return m;
    const v = vars[k];
    return typeof v === "number" ? v.toLocaleString(lang, { maximumFractionDigits: 2 }) : String(v);
  });
}

/// `text` (English) in the page's language, with its {names} filled in.
export function tr(text, vars) {
  let s = lang === "en" ? undefined : TRANSLATIONS[lang]?.[text];
  if (Array.isArray(s)) s = s[s.length - 1];
  return fillIn(s ?? text, vars);
}

/// A text with a number: `one` (English singular) or `other` (English plural, the key), in the
/// page's language; {n} is the number.
export function trn(n, one, other, vars) {
  const forms = lang === "en" ? null : TRANSLATIONS[lang]?.[other];
  let s;
  if (Array.isArray(forms)) s = new Intl.PluralRules(lang).select(n) === "one" ? forms[0] : forms[1];
  else s = forms ?? (n === 1 ? one : other);
  return fillIn(s, { n, ...vars });
}

/// Translates the page's fixed texts: text nodes, and the title, aria-label, placeholder and alt
/// attributes. Run once, on the English markup.
export function translatePage(root = document.body) {
  document.documentElement.lang = lang;
  if (lang === "en") return;
  const table = TRANSLATIONS[lang] || {};
  const lookUp = (text) => {
    const v = table[text];
    return Array.isArray(v) ? v[v.length - 1] : v;
  };
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode: (n) => n.parentElement.closest("script, style") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT,
  });
  const nodes = [];
  while (walker.nextNode()) nodes.push(walker.currentNode);
  for (const node of nodes) {
    const raw = node.nodeValue;
    const text = raw.replace(/\s+/g, " ").trim();
    if (!text) continue;
    const done = lookUp(text);
    if (done === undefined) continue;
    // Keep the spaces around it (they separate it from the next element).
    const lead = /^\s/.test(raw) ? " " : "", trail = /\s$/.test(raw) ? " " : "";
    node.nodeValue = lead + done + trail;
  }
  for (const attr of ["title", "aria-label", "placeholder", "alt"]) {
    for (const el of root.querySelectorAll(`[${attr}]`)) {
      const done = lookUp(el.getAttribute(attr));
      if (done !== undefined) el.setAttribute(attr, done);
    }
  }
}
