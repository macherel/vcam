// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! The language of the user interface: English, French or German.
//!
//! The web UI translates itself (web/js/i18n.js); this module holds the setting, the language the
//! system asks for, and the few texts vcam shows itself (the tray menu).

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The language chosen in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// The system's (for the tray) or the browser's (for the web UI), if one of the others;
    /// else English.
    #[default]
    Auto,
    En,
    Fr,
    De,
}

impl Language {
    /// Auto resolved with the system's language.
    pub fn resolved(self) -> Language {
        match self {
            Language::Auto => system().unwrap_or(Language::En),
            l => l,
        }
    }

    /// From a locale or language tag such as `fr_FR.UTF-8`, `de-CH` or `en`.
    pub fn from_tag(tag: &str) -> Option<Language> {
        let code = tag
            .split(['_', '-', '.', '@'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match code.as_str() {
            "en" => Some(Language::En),
            "fr" => Some(Language::Fr),
            "de" => Some(Language::De),
            _ => None,
        }
    }
}

/// The language the system asks for, if it's one of those vcam speaks.
#[cfg(not(windows))]
pub fn system() -> Option<Language> {
    // LANGUAGE may list several, in order of preference ("de:en"); "C" and "POSIX" mean none.
    for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let Ok(value) = std::env::var(var) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        return value.split(':').find_map(Language::from_tag);
    }
    None
}

#[cfg(windows)]
pub fn system() -> Option<Language> {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    (n > 1)
        .then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
        .and_then(|tag| Language::from_tag(&tag))
}

/// The setting in use: set at startup and on each change (0 = not set yet: Auto).
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Records the language setting (the tray menu follows it).
pub fn set(language: Language) {
    let code = match language {
        Language::Auto => 0,
        Language::En => 1,
        Language::Fr => 2,
        Language::De => 3,
    };
    CURRENT.store(code, Ordering::Relaxed);
}

/// The language vcam's own texts are shown in: the setting, Auto resolved.
pub fn current() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::En,
        2 => Language::Fr,
        3 => Language::De,
        _ => Language::Auto,
    }
    .resolved()
}

/// The texts vcam shows itself.
#[derive(Clone, Copy, Debug)]
pub enum Text {
    OpenSettings,
    /// Linux.
    #[cfg_attr(windows, allow(dead_code))]
    StartAtLogin,
    #[cfg_attr(not(windows), allow(dead_code))]
    StartWithWindows,
    Exit,
    ToolTip,
}

/// `text` in the current language.
pub fn tr(text: Text) -> &'static str {
    translate(text, current())
}

fn translate(text: Text, language: Language) -> &'static str {
    use Language::*;
    use Text::*;
    match (text, language) {
        (OpenSettings, Fr) => "Ouvrir les réglages",
        (OpenSettings, De) => "Einstellungen öffnen",
        (OpenSettings, _) => "Open settings",
        (StartAtLogin, Fr) => "Lancer à l'ouverture de session",
        (StartAtLogin, De) => "Bei der Anmeldung starten",
        (StartAtLogin, _) => "Start at login",
        (StartWithWindows, Fr) => "Lancer au démarrage de Windows",
        (StartWithWindows, De) => "Mit Windows starten",
        (StartWithWindows, _) => "Start with Windows",
        (Exit, Fr) => "Quitter",
        (Exit, De) => "Beenden",
        (Exit, _) => "Exit",
        (ToolTip, Fr) => "Caméra virtuelle vcam",
        (ToolTip, De) => "Virtuelle Kamera vcam",
        (ToolTip, _) => "vcam virtual camera",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_and_texts() {
        assert_eq!(Language::from_tag("fr_FR.UTF-8"), Some(Language::Fr));
        assert_eq!(Language::from_tag("de-CH"), Some(Language::De));
        assert_eq!(Language::from_tag("EN"), Some(Language::En));
        assert_eq!(Language::from_tag("es_ES"), None);
        assert_eq!(Language::from_tag("C"), None);
        assert_eq!(Language::Fr.resolved(), Language::Fr);
        assert_eq!(translate(Text::Exit, Language::De), "Beenden");
        assert_eq!(translate(Text::Exit, Language::En), "Exit");
        let json = serde_json::to_string(&Language::Fr).unwrap();
        assert_eq!(json, r#""fr""#);
    }
}
