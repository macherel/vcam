// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finds vcam's data files (models, the ONNX Runtime library) at runtime, so the same binary works
//! from the source tree (`target/release/vcam`) and from an unpacked release archive.
//!
//! Search order for a relative path such as `models/x.onnx`:
//! 1. `$VCAM_DATA_DIR`
//! 2. the directory containing the executable (release archive layout)
//! 3. `<exe dir>/../share/vcam` (installed under a prefix, e.g. `~/.local/bin` + `~/.local/share/vcam`)
//! 4. the source tree the binary was built from (development builds only; release archives are
//!    built with `VCAM_PORTABLE=1` so no build-machine path is embedded)

use std::path::PathBuf;

pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(d) = std::env::var_os("VCAM_DATA_DIR") {
        dirs.push(PathBuf::from(d));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .and_then(|p| p.parent().map(PathBuf::from))
    {
        let share = exe_dir.join("../share/vcam");
        dirs.push(exe_dir);
        dirs.push(share);
    }
    if option_env!("VCAM_PORTABLE").is_none() {
        dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    }
    dirs
}

/// Returns the first existing `<dir>/<rel>` from [`search_dirs`].
pub fn find(rel: &str) -> Option<PathBuf> {
    search_dirs()
        .into_iter()
        .map(|d| d.join(rel))
        .find(|p| p.exists())
}

/// Human-readable list of the places searched, for error messages.
pub fn searched(rel: &str) -> String {
    search_dirs()
        .iter()
        .map(|d| d.join(rel).display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}
