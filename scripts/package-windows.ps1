# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later

# Builds a shareable vcam release for Windows: dist\vcam-<version>-windows-x86_64.zip
# (the Windows counterpart of package.sh; run it on Windows, with Rust and Python installed).
#
# The archive is self-contained (vcam.exe, the virtual camera DLL, ONNX Runtime, models, an
# installer) and carries what GPL-3.0 asks for when sharing a binary: the license, third-party
# notices, and the complete corresponding source.
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1 [-WithoutRvm]
#   -WithoutRvm   leave out the Robust Video Matting model (GPL-3.0); vcam then uses MediaPipe.
param([switch]$WithoutRvm)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches.Groups[1].Value
$name = "vcam-$version-windows-x86_64"
$stage = Join-Path $root "dist\$name"

if (-not (Test-Path lib\onnxruntime.dll)) { throw 'lib\onnxruntime.dll missing: run scripts\fetch-onnxruntime.ps1' }
if (-not $WithoutRvm -and -not (Test-Path models\rvm_mobilenetv3_fp32.onnx)) {
    throw 'RVM model missing: run scripts\fetch-rvm.ps1, or pass -WithoutRvm'
}
$python = (Get-Command python, py -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (-not $python) { throw 'Python is needed for the third-party notices and the source archive' }

Write-Host '==> Building portable binaries'
# - x86-64-v3 (AVX2, ~2015+ CPUs), as in .cargo/config.toml (RUSTFLAGS replaces it).
# - crt-static: the C runtime linked in, so neither vcam.exe nor the camera DLL (which runs in a
#   Windows service) needs the Visual C++ runtime installed. ONNX Runtime still does.
# - VCAM_PORTABLE: don't fall back to (or embed) this machine's source directory.
# - Path remapping + stripping: no local paths (home directory) left in the binaries.
# - Separate target dir so the dev build isn't invalidated by the different flags.
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3 -C target-feature=+crt-static --remap-path-prefix=$HOME=~ --remap-path-prefix=$root=vcam"
$env:VCAM_PORTABLE = '1'
$env:CARGO_PROFILE_RELEASE_DEBUG = 'false'
$env:CARGO_PROFILE_RELEASE_STRIP = 'symbols'
cargo build --release --locked --target-dir target\dist-build -p vcam -p vcam-camera-windows
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
Remove-Item Env:RUSTFLAGS, Env:VCAM_PORTABLE, Env:CARGO_PROFILE_RELEASE_DEBUG, Env:CARGO_PROFILE_RELEASE_STRIP

Write-Host "==> Staging $name"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path "$stage\lib", "$stage\models", "$stage\source" | Out-Null
Copy-Item target\dist-build\release\vcam.exe, target\dist-build\release\vcam_camera.dll $stage
Copy-Item lib\onnxruntime.dll, lib\onnxruntime-LICENSE.txt, lib\onnxruntime-ThirdPartyNotices.txt "$stage\lib"
Copy-Item models\mediapipe_selfie_segmentation_landscape.onnx "$stage\models"
Copy-Item models\blaze_face_short_range.onnx "$stage\models"
if (-not $WithoutRvm) { Copy-Item models\rvm_mobilenetv3_fp32.onnx "$stage\models" }
Copy-Item LICENSE "$stage\LICENSE"
Copy-Item packaging\windows\install.ps1, packaging\windows\vcam-background.cmd $stage
& $python scripts\third-party-notices.py --target x86_64-pc-windows-msvc "$stage\THIRD_PARTY_NOTICES.txt"
if ($LASTEXITCODE -ne 0) { throw 'third-party-notices.py failed' }

# Complete corresponding source: every tracked or not-ignored file of the working tree, i.e.
# exactly what these binaries were built from (uncommitted changes included).
$sourceScript = @'
import os, subprocess, sys, tarfile
out, prefix = sys.argv[1:]
files = subprocess.check_output(
    ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"]
).decode().split("\0")
with tarfile.open(out, "w:gz") as tar:
    for f in sorted(set(files)):
        if f and os.path.lexists(f):  # skip deleted-but-tracked files
            tar.add(f, arcname=f"{prefix}/{f}", recursive=False)
'@
& $python -c $sourceScript "$stage\source\vcam-$version-src.tar.gz" "vcam-$version"
if ($LASTEXITCODE -ne 0) { throw 'creating the source archive failed' }

(Get-Content -Raw packaging\windows\README.txt).Replace('@VERSION@', $version) |
    Set-Content -Encoding UTF8 "$stage\README.txt"

Write-Host '==> Archiving'
$zip = Join-Path $root "dist\$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Write-Host ("Created dist\$name.zip ({0:N0} MB)" -f ((Get-Item $zip).Length / 1MB))
