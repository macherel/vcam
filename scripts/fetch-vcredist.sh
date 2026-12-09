#!/usr/bin/env bash
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Downloads Microsoft's Visual C++ runtime installer (VC_redist.x64.exe) into
# lib/windows-x86_64, for the Windows installer built by scripts/package-windows.sh: ONNX Runtime
# needs that runtime, and the installer runs this to install or update it. Microsoft allows
# redistributing this file with applications.
#
# The link is the one https://aka.ms/vs/17/release/vc_redist.x64.exe pointed to when this was
# written; Microsoft puts the file's SHA-256 in it. To update: follow the aka.ms link, and copy
# the new link and the hash in it here.
set -euo pipefail

URL=https://download.visualstudio.microsoft.com/download/pr/3d45ef10-4d79-4d96-ba6f-3b0615ee9602/CC0FF0EB1DC3F5188AE6300FAEF32BF5BEEBA4BDD6E8E445A9184072096B713B/VC_redist.x64.exe
SHA256=cc0ff0eb1dc3f5188ae6300faef32bf5beeba4bdd6e8e445a9184072096b713b

root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/lib/windows-x86_64"
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

echo "Downloading the Visual C++ runtime installer..."
curl -sSfL -o "$tmp" "$URL"
echo "$SHA256  $tmp" | sha256sum -c --quiet
mkdir -p "$dest"
chmod 644 "$tmp"
mv "$tmp" "$dest/VC_redist.x64.exe"
trap - EXIT
echo "Installed $dest/VC_redist.x64.exe"
