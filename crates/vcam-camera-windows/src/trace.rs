// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! A diagnostic log of what Windows asks of the DLL: `%ProgramData%\vcam\vcam_camera.log`.
//!
//! The DLL runs inside the Camera Frame Server service, where nothing else would show what goes
//! wrong. Each line has the time, the process (the service, or an app) and the event. The file
//! is kept small: it starts over when it passes [`MAX_LEN`].

use std::fmt::Arguments;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LEN: u64 = 1024 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    let base = std::env::var_os("ProgramData").unwrap_or_else(|| "C:\\ProgramData".into());
    PathBuf::from(base).join("vcam").join("vcam_camera.log")
}

/// Appends one line. Never fails: logging problems are ignored.
pub fn write(args: Arguments<'_>) {
    let _guard = LOCK.lock();
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LEN) {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let _ = writeln!(
        f,
        "{}.{:03} [{} {}] {}",
        t.as_secs(),
        t.subsec_millis(),
        exe,
        std::process::id(),
        args
    );
}

/// `trace!("format", args...)`: one line in the log.
macro_rules! trace {
    ($($arg:tt)*) => { $crate::trace::write(format_args!($($arg)*)) };
}
pub(crate) use trace;

/// Logs `what` and the error, if `result` is one, and passes it on.
pub fn check<T>(what: &str, result: windows::core::Result<T>) -> windows::core::Result<T> {
    if let Err(e) = &result {
        trace!("{what} failed: {e} ({:#010x})", e.code().0);
    }
    result
}
