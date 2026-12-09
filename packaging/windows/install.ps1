# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later

<#
.SYNOPSIS
Installs vcam on Windows 11, from an unpacked release folder.

.DESCRIPTION
Copies vcam to "C:\Program Files\vcam" and registers its virtual camera (vcam_camera.dll) for
the Windows Camera Frame Server, which only reads machine-wide registrations and files it can
read: that is why this needs administrator rights (it asks for them). Settings stay per user,
in %APPDATA%\vcam.

  install.ps1              install or upgrade
  install.ps1 -Startup     same, and start vcam (with no window) when you log in
  install.ps1 -Uninstall   remove vcam, its camera registration and starting at login
                           (keeps your settings)

Run it from PowerShell:  powershell -ExecutionPolicy Bypass -File .\install.ps1 [-Startup]
#>
param(
    [switch]$Startup,
    [switch]$Uninstall
)
$ErrorActionPreference = 'Stop'

$here = $PSScriptRoot
$target = Join-Path $env:ProgramFiles 'vcam'
# Starting at login: the "vcam" value of this key (also toggled from vcam's tray icon). Older
# versions used a shortcut in the Startup folder instead.
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$shortcut = Join-Path ([Environment]::GetFolderPath('Startup')) 'vcam.lnk'

function Start-Background {
    Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\conhost.exe') `
        -ArgumentList "--headless `"$(Join-Path $target 'vcam-background.cmd')`"" `
        -WorkingDirectory $target
}

# Administrator rights: ask for them by running this script again, elevated, and wait for it.
# vcam itself is then started from here, not from the elevated copy, so that it doesn't run as
# administrator. Starting at login is set for the account the elevated copy
# runs as: yours, unless an administrator signs in for you.
$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
    if ($Startup) { $argList += '-Startup' }
    if ($Uninstall) { $argList += '-Uninstall' }
    $p = Start-Process powershell -Verb RunAs -ArgumentList $argList -Wait -PassThru
    if ($p.ExitCode -eq 0 -and $Startup -and -not $Uninstall) {
        Start-Background
        Write-Host "started vcam"
    }
    exit $p.ExitCode
}

function Stop-Vcam {
    Get-Process vcam -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -and $_.Path.StartsWith($target, [StringComparison]::OrdinalIgnoreCase)
    } | Stop-Process -Force
    Start-Sleep -Milliseconds 500
}

function Unregister-Camera {
    $dll = Join-Path $target 'vcam_camera.dll'
    if (Test-Path $dll) {
        Start-Process regsvr32 -ArgumentList '/s', '/u', "`"$dll`"" -Wait
    }
}

if ($Uninstall) {
    Stop-Vcam
    Unregister-Camera
    if (Test-Path $shortcut) { Remove-Item $shortcut; Write-Host "removed $shortcut" }
    Remove-ItemProperty -Path $runKey -Name 'vcam' -ErrorAction SilentlyContinue
    if (Test-Path $target) {
        # The Frame Server may still hold the DLL: it is deleted at the next restart then.
        Remove-Item -Recurse -Force $target -ErrorAction SilentlyContinue
        if (Test-Path $target) {
            Write-Warning "some files of $target are in use; delete it after restarting Windows"
        } else {
            Write-Host "removed $target"
        }
    }
    Write-Host "vcam is uninstalled. Your settings are still in $env:APPDATA\vcam (delete it to reset)."
    exit 0
}

foreach ($f in 'vcam.exe', 'vcam_camera.dll', 'lib\onnxruntime.dll') {
    if (-not (Test-Path (Join-Path $here $f))) {
        throw "run this script from an unpacked vcam release folder ($f is missing)"
    }
}
if ([Environment]::OSVersion.Version.Build -lt 22000) {
    Write-Warning "the virtual camera needs Windows 11; on this Windows, vcam can't provide a camera"
}
foreach ($f in 'msvcp140.dll', 'vcruntime140_1.dll') {
    if (-not (Test-Path (Join-Path $env:SystemRoot "System32\$f"))) {
        Write-Warning ("the Microsoft Visual C++ runtime (needed by ONNX Runtime) seems missing; " +
            "install it with: winget install Microsoft.VCRedist.2015+.x64")
        break
    }
}

# 1. Copy the release folder. A running vcam, and the camera DLL that the Frame Server may hold,
# would block the copy: stop vcam and unregister the camera first.
if ((Resolve-Path $here).Path -ne $target) {
    Stop-Vcam
    Unregister-Camera
    New-Item -ItemType Directory -Force -Path $target | Out-Null
    $dllTarget = Join-Path $target 'vcam_camera.dll'
    if (Test-Path $dllTarget) {
        # In use by the Frame Server: a loaded DLL can't be overwritten, but it can be renamed.
        $old = "$dllTarget.old-" + [Guid]::NewGuid().ToString('N')
        try { Move-Item $dllTarget $old } catch { }
    }
    Copy-Item -Recurse -Force (Join-Path $here '*') $target
    Get-ChildItem $target -Filter 'vcam_camera.dll.old-*' | Remove-Item -ErrorAction SilentlyContinue
}
Write-Host "installed vcam in $target"

# 2. Register the virtual camera's media source.
$p = Start-Process regsvr32 -ArgumentList '/s', "`"$(Join-Path $target 'vcam_camera.dll')`"" -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "registering vcam_camera.dll failed (regsvr32 exit code $($p.ExitCode))" }
Write-Host "registered the VCam virtual camera"

# 3. Start at login, with no window.
if ($Startup) {
    if (Test-Path $shortcut) { Remove-Item $shortcut }
    $cmd = "`"$(Join-Path $env:SystemRoot 'System32\conhost.exe')`" --headless `"$(Join-Path $target 'vcam-background.cmd')`""
    Set-ItemProperty -Path $runKey -Name 'vcam' -Value $cmd
    Write-Host "vcam will start when you log in (log: $env:LOCALAPPDATA\vcam\vcam.log)"
}

Write-Host ""
Write-Host "Pick 'VCam' as the camera in your video app, and open http://127.0.0.1:8137/ to change"
Write-Host "the background. Without -Startup, start vcam yourself: & '$target\vcam.exe'"
