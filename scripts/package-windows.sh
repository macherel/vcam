#!/usr/bin/env bash
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds the Windows release from Linux:
#   dist/vcam-<version>-windows-x86_64.zip   unpack and run install.ps1, or run vcam.exe from it
#   dist/vcam-<version>-setup.exe            installer (NSIS)
#
# Needs: the Windows Rust target and a MinGW-w64 toolchain to cross-compile, and NSIS:
#   rustup target add x86_64-pc-windows-gnu
#   sudo apt install mingw-w64 nsis
# and ONNX Runtime for Windows, and the Visual C++ runtime installer that the installer runs:
#   scripts/fetch-onnxruntime.sh --windows
#   scripts/fetch-vcredist.sh
#
# Like package.sh, the archive carries what GPL-3.0 asks for when sharing a binary: the license,
# third-party notices, and the complete corresponding source.
#
# Usage: scripts/package-windows.sh [--without-rvm]
#   --without-rvm   leave out the Robust Video Matting model (GPL-3.0); vcam then uses MediaPipe.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

with_rvm=1
for arg in "$@"; do
    case "$arg" in
        --without-rvm) with_rvm=0 ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

target=x86_64-pc-windows-gnu
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
name="vcam-$version-windows-x86_64"
stage="$root/dist/$name"
ort="$root/lib/windows-x86_64"

need() { command -v "$1" >/dev/null || { echo "$1 not found: $2" >&2; exit 1; }; }
need x86_64-w64-mingw32-gcc "sudo apt install mingw-w64"
need makensis "sudo apt install nsis"
rustup target list --installed | grep -qx "$target" \
    || { echo "Rust target missing: rustup target add $target" >&2; exit 1; }
[[ -f "$ort/onnxruntime.dll" ]] \
    || { echo "$ort/onnxruntime.dll missing: run scripts/fetch-onnxruntime.sh --windows" >&2; exit 1; }
[[ -f "$ort/VC_redist.x64.exe" ]] \
    || { echo "$ort/VC_redist.x64.exe missing: run scripts/fetch-vcredist.sh" >&2; exit 1; }
if (( with_rvm )) && [[ ! -f models/rvm_mobilenetv3_fp32.onnx ]]; then
    echo "RVM model missing: run scripts/fetch-rvm.sh, or pass --without-rvm" >&2
    exit 1
fi

echo "==> Building portable binaries for Windows"
# - x86-64-v3 (AVX2, ~2015+ CPUs), as in .cargo/config.toml (RUSTFLAGS replaces it).
# - crt-static: no MinGW runtime DLLs needed next to the binaries (they only use system DLLs).
# - VCAM_PORTABLE: don't fall back to (or embed) this machine's source directory.
# - Path remapping + stripping: no local paths (home directory) left in the binaries.
# - Separate target dir so the dev build isn't invalidated by the different flags.
RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=+crt-static --remap-path-prefix=$HOME=~ --remap-path-prefix=$root=vcam" \
VCAM_PORTABLE=1 \
CARGO_PROFILE_RELEASE_DEBUG=false \
CARGO_PROFILE_RELEASE_STRIP=symbols \
    cargo build --release --locked --target "$target" --target-dir target/dist-windows \
        -p vcam -p vcam-camera-windows
bin="target/dist-windows/$target/release"

# Only DLLs that every Windows has: anything else would have to ship next to the binaries.
for f in vcam.exe vcam_camera.dll; do
    extra="$(x86_64-w64-mingw32-objdump -p "$bin/$f" | awk '/DLL Name/ {print tolower($3)}' \
        | grep -vxE 'kernel32.dll|advapi32.dll|ntdll.dll|msvcrt.dll|ole32.dll|oleaut32.dll|combase.dll|ws2_32.dll|bcrypt.dll|bcryptprimitives.dll|userenv.dll|mf.dll|mfplat.dll|mfreadwrite.dll|user32.dll|gdi32.dll|shell32.dll|api-ms-win-.*' || true)"
    [[ -z "$extra" ]] || { echo "$f needs non-system DLLs: $extra" >&2; exit 1; }
done

echo "==> Staging $name"
rm -rf "$stage"
mkdir -p "$stage/lib" "$stage/models" "$stage/source"
install -m 755 "$bin/vcam.exe" "$bin/vcam_camera.dll" "$stage/"
install -m 644 "$ort/onnxruntime.dll" "$ort/onnxruntime-LICENSE.txt" \
    "$ort/onnxruntime-ThirdPartyNotices.txt" "$stage/lib/"
install -m 644 models/mediapipe_selfie_segmentation_landscape.onnx "$stage/models/"
install -m 644 models/blaze_face_short_range.onnx "$stage/models/"
if (( with_rvm )); then
    install -m 644 models/rvm_mobilenetv3_fp32.onnx "$stage/models/"
fi
install -m 644 LICENSE "$stage/LICENSE"
install -m 644 packaging/windows/install.ps1 "$stage/"
# cmd.exe wants Windows line endings.
sed 's/$/\r/' packaging/windows/vcam-background.cmd > "$stage/vcam-background.cmd"
sed "s/@VERSION@/$version/g" packaging/windows/README.txt > "$stage/README.txt"
./scripts/third-party-notices.py --target "$target" "$stage/THIRD_PARTY_NOTICES.txt"

# Complete corresponding source: every tracked or not-ignored file of the working tree, i.e.
# exactly what these binaries were built from (uncommitted changes included).
python3 - "$stage/source/vcam-$version-src.tar.gz" "vcam-$version" <<'PY'
import os, subprocess, sys, tarfile
out, prefix = sys.argv[1:]
files = subprocess.check_output(
    ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"]
).decode().split("\0")
with tarfile.open(out, "w:gz") as tar:
    for f in sorted(set(files)):
        if f and os.path.lexists(f):  # skip deleted-but-tracked files
            tar.add(f, arcname=f"{prefix}/{f}", recursive=False)
PY

echo "==> Archiving"
rm -f "dist/$name.zip"
python3 - "$root/dist" "$name" <<'PY'
import os, sys, zipfile
dist, name = sys.argv[1:]
with zipfile.ZipFile(os.path.join(dist, name + ".zip"), "w", zipfile.ZIP_DEFLATED) as z:
    for dirpath, _, files in os.walk(os.path.join(dist, name)):
        for f in sorted(files):
            path = os.path.join(dirpath, f)
            z.write(path, os.path.relpath(path, dist))
PY
echo "Created dist/$name.zip ($(du -h "dist/$name.zip" | cut -f1))"

echo "==> Building the installer"
setup="$root/dist/vcam-$version-setup.exe"
makensis -V2 -DVERSION="$version" -DSTAGE="$stage" -DVCREDIST="$ort/VC_redist.x64.exe" \
    -DOUTFILE="$setup" packaging/windows/vcam.nsi
echo "Created dist/vcam-$version-setup.exe ($(du -h "$setup" | cut -f1))"
