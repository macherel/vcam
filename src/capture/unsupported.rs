// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Camera backend for the systems vcam can't read cameras on yet (macOS: AVFoundation, Windows:
//! Media Foundation): no cameras. Keeps the rest of vcam building and testable there.

use anyhow::{Result, bail};

use super::{CameraInfo, CameraStream, CaptureConfig, DeviceList, Outlet};

pub(super) fn open(
    _cfg: &CaptureConfig<'_>,
    _outlet: Outlet,
) -> Result<(CameraInfo, Box<dyn CameraStream>)> {
    bail!(
        "reading a camera is not supported on {} yet",
        std::env::consts::OS
    )
}

pub(super) fn list_devices() -> DeviceList {
    DeviceList::default()
}
