// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Virtual camera backend for the systems vcam can't make a virtual camera on yet.

use anyhow::{Result, bail};

use super::VirtualCamera;

pub(super) fn open(
    _device: &str,
    _width: u32,
    _height: u32,
    _fps: u32,
) -> Result<Box<dyn VirtualCamera>> {
    bail!(
        "a virtual camera is not supported on {} yet (use --dump to render to a file)",
        std::env::consts::OS
    )
}
