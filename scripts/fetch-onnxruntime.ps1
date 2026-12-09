# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later

# Downloads the ONNX Runtime library for Windows into .\lib (the Windows counterpart of
# fetch-onnxruntime.sh).
#
# The library comes from the official ONNX Runtime release on GitHub. It needs the Microsoft
# Visual C++ runtime, which most PCs have (winget install Microsoft.VCRedist.2015+.x64).
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts\fetch-onnxruntime.ps1
$ErrorActionPreference = 'Stop'

$Version = '1.32.0'
$Url = "https://github.com/microsoft/onnxruntime/releases/download/v$Version/onnxruntime-win-x64-$Version.zip"
$Sha256 = 'aaa1d04fcf86bd31e84b90bc0cbde80e632bd0720dcc5d8ba05c4fe45c09d127'

$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root 'lib'
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("vcam-ort-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "Downloading onnxruntime $Version..."
    $zip = Join-Path $tmp 'ort.zip'
    $ProgressPreference = 'SilentlyContinue'  # the progress bar makes downloads very slow
    Invoke-WebRequest -Uri $Url -OutFile $zip -UseBasicParsing
    $actual = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
    if ($actual -ne $Sha256) { throw "checksum mismatch: got $actual, expected $Sha256" }

    Expand-Archive -Path $zip -DestinationPath $tmp
    $dir = Join-Path $tmp "onnxruntime-win-x64-$Version"
    New-Item -ItemType Directory -Force -Path $dest | Out-Null
    Copy-Item (Join-Path $dir 'lib\onnxruntime.dll') $dest
    # MIT license and third-party notices; must accompany the library when it is redistributed.
    Copy-Item (Join-Path $dir 'LICENSE') (Join-Path $dest 'onnxruntime-LICENSE.txt')
    Copy-Item (Join-Path $dir 'ThirdPartyNotices.txt') (Join-Path $dest 'onnxruntime-ThirdPartyNotices.txt')
    Write-Host "Installed $dest\onnxruntime.dll"
} finally {
    Remove-Item -Recurse -Force $tmp
}
