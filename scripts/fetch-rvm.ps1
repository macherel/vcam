# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later

# Downloads the Robust Video Matting model (MobileNetV3, fp32) into .\models (the Windows
# counterpart of fetch-rvm.sh).
#
# RVM (https://github.com/PeterL1n/RobustVideoMatting) is licensed under GPL-3.0, which is why it
# is downloaded rather than committed. vcam uses it automatically when present, and falls back to
# the bundled MediaPipe model (Apache-2.0) otherwise.
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts\fetch-rvm.ps1
$ErrorActionPreference = 'Stop'

$Url = 'https://github.com/PeterL1n/RobustVideoMatting/releases/download/v1.0.0/rvm_mobilenetv3_fp32.onnx'
$Sha256 = '88d4531297118f595bf2fd60f6f566aec2e559393802d1f436c380f0cbbd2828'

$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root 'models\rvm_mobilenetv3_fp32.onnx'
$tmp = "$dest.download"

Write-Host 'Downloading RVM (MobileNetV3)...'
$ProgressPreference = 'SilentlyContinue'  # the progress bar makes downloads very slow
try {
    Invoke-WebRequest -Uri $Url -OutFile $tmp -UseBasicParsing
    $actual = (Get-FileHash -Algorithm SHA256 $tmp).Hash.ToLower()
    if ($actual -ne $Sha256) { throw "checksum mismatch: got $actual, expected $Sha256" }
    Move-Item -Force $tmp $dest
} finally {
    if (Test-Path $tmp) { Remove-Item $tmp }
}
Write-Host "Installed $dest"
