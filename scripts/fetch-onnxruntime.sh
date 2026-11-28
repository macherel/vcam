#!/usr/bin/env bash
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Downloads the ONNX Runtime shared library into ./lib.
#
# The library comes from the official `onnxruntime` wheel on PyPI (manylinux_2_28, so it runs on
# glibc >= 2.28, e.g. Ubuntu 22.04). The prebuilt binaries that the `ort` crate downloads by
# default need glibc >= 2.38, which is why vcam loads ONNX Runtime dynamically instead.
set -euo pipefail

VERSION=1.32.0
URL=https://files.pythonhosted.org/packages/1d/46/e6f356c9539d2eed44126de3421a81e217da2ad91b22dc11b379cb1e384f/onnxruntime-1.32.0-cp311-cp311-manylinux_2_28_x86_64.whl
SHA256=5a34fc4dfeb5a7b4a74c95dcba1e773d722abda720b474edf1b0c419dc6d163d

root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/lib"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

echo "Downloading onnxruntime $VERSION wheel..."
curl -sSfL -o "$tmp/ort.whl" "$URL"
echo "$SHA256  $tmp/ort.whl" | sha256sum -c --quiet

mkdir -p "$dest"
python3 - "$tmp/ort.whl" "$dest" "$VERSION" <<'PY'
import sys, zipfile, shutil, os
whl, dest, ver = sys.argv[1:]
files = {
    f"onnxruntime/capi/libonnxruntime.so.{ver}": f"libonnxruntime.so.{ver}",
    # MIT license and third-party notices; must accompany the library when it is redistributed.
    "onnxruntime/LICENSE": "onnxruntime-LICENSE.txt",
    "onnxruntime/ThirdPartyNotices.txt": "onnxruntime-ThirdPartyNotices.txt",
}
with zipfile.ZipFile(whl) as z:
    for member, name in files.items():
        with z.open(member) as src, open(os.path.join(dest, name), "wb") as dst:
            shutil.copyfileobj(src, dst)
PY
ln -sf "libonnxruntime.so.$VERSION" "$dest/libonnxruntime.so"
echo "Installed $dest/libonnxruntime.so -> libonnxruntime.so.$VERSION"
