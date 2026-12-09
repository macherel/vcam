#!/usr/bin/env bash
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Downloads the ONNX Runtime shared library into ./lib.
#
#   scripts/fetch-onnxruntime.sh             Linux: lib/libonnxruntime.so
#   scripts/fetch-onnxruntime.sh --windows   Windows, for scripts/package-windows.sh:
#                                            lib/windows-x86_64/onnxruntime.dll
#
# The Linux library comes from the official `onnxruntime` wheel on PyPI (manylinux_2_28, so it
# runs on glibc >= 2.28, e.g. Ubuntu 22.04). The prebuilt binaries that the `ort` crate downloads
# by default need glibc >= 2.38, which is why vcam loads ONNX Runtime dynamically instead.
# The Windows library comes from the official release on GitHub (as in fetch-onnxruntime.ps1).
set -euo pipefail

VERSION=1.32.0
LINUX_URL=https://files.pythonhosted.org/packages/1d/46/e6f356c9539d2eed44126de3421a81e217da2ad91b22dc11b379cb1e384f/onnxruntime-1.32.0-cp311-cp311-manylinux_2_28_x86_64.whl
LINUX_SHA256=5a34fc4dfeb5a7b4a74c95dcba1e773d722abda720b474edf1b0c419dc6d163d
WINDOWS_URL=https://github.com/microsoft/onnxruntime/releases/download/v$VERSION/onnxruntime-win-x64-$VERSION.zip
WINDOWS_SHA256=aaa1d04fcf86bd31e84b90bc0cbde80e632bd0720dcc5d8ba05c4fe45c09d127

windows=0
case "${1:-}" in
    "") ;;
    --windows) windows=1 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
esac

root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if (( windows )); then
    dest="$root/lib/windows-x86_64"
    echo "Downloading onnxruntime $VERSION for Windows..."
    curl -sSfL -o "$tmp/ort.zip" "$WINDOWS_URL"
    echo "$WINDOWS_SHA256  $tmp/ort.zip" | sha256sum -c --quiet
    archive="$tmp/ort.zip"
    prefix="onnxruntime-win-x64-$VERSION"
    members=("$prefix/lib/onnxruntime.dll:onnxruntime.dll"
             "$prefix/LICENSE:onnxruntime-LICENSE.txt"
             "$prefix/ThirdPartyNotices.txt:onnxruntime-ThirdPartyNotices.txt")
else
    dest="$root/lib"
    echo "Downloading onnxruntime $VERSION wheel..."
    curl -sSfL -o "$tmp/ort.whl" "$LINUX_URL"
    echo "$LINUX_SHA256  $tmp/ort.whl" | sha256sum -c --quiet
    archive="$tmp/ort.whl"
    members=("onnxruntime/capi/libonnxruntime.so.$VERSION:libonnxruntime.so.$VERSION"
             "onnxruntime/LICENSE:onnxruntime-LICENSE.txt"
             "onnxruntime/ThirdPartyNotices.txt:onnxruntime-ThirdPartyNotices.txt")
fi

# The license and third-party notices must accompany the library when it is redistributed.
mkdir -p "$dest"
python3 - "$archive" "$dest" "${members[@]}" <<'PY'
import os, shutil, sys, zipfile
archive, dest, *members = sys.argv[1:]
with zipfile.ZipFile(archive) as z:
    for m in members:
        member, name = m.split(":")
        with z.open(member) as src, open(os.path.join(dest, name), "wb") as dst:
            shutil.copyfileobj(src, dst)
PY

if (( windows )); then
    echo "Installed $dest/onnxruntime.dll"
else
    ln -sf "libonnxruntime.so.$VERSION" "$dest/libonnxruntime.so"
    echo "Installed $dest/libonnxruntime.so -> libonnxruntime.so.$VERSION"
fi
