#!/usr/bin/env bash
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds a shareable vcam release archive: dist/vcam-<version>-linux-x86_64.tar.gz
#
# The archive is self-contained (binary, ONNX Runtime, models) and carries what GPL-3.0 asks for
# when sharing a binary: the license, third-party notices, and the complete corresponding source.
#
# Usage: scripts/package.sh [--without-rvm]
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

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
name="vcam-$version-linux-x86_64"
stage="$root/dist/$name"

[[ -f lib/libonnxruntime.so ]] || { echo "lib/libonnxruntime.so missing: run scripts/fetch-onnxruntime.sh" >&2; exit 1; }
if (( with_rvm )) && [[ ! -f models/rvm_mobilenetv3_fp32.onnx ]]; then
    echo "RVM model missing: run scripts/fetch-rvm.sh, or pass --without-rvm" >&2
    exit 1
fi

echo "==> Building portable binary"
# - x86-64-v3 (AVX2, ~2015+ CPUs), as in .cargo/config.toml (RUSTFLAGS replaces it, so it is
#   repeated here). Never target-cpu=native: it could crash with "illegal instruction" on a
#   colleague's older CPU.
# - VCAM_PORTABLE: don't fall back to (or embed) this machine's source directory.
# - Path remapping + stripping: no local paths (home directory) left in the binary.
# - Separate target dir so the dev build isn't invalidated by the different flags.
RUSTFLAGS="-C target-cpu=x86-64-v3 --remap-path-prefix=$HOME=~ --remap-path-prefix=$root=vcam" \
VCAM_PORTABLE=1 \
CARGO_PROFILE_RELEASE_DEBUG=false \
CARGO_PROFILE_RELEASE_STRIP=symbols \
    cargo build --release --locked --target-dir target/dist-build

echo "==> Staging $name"
rm -rf "$stage"
mkdir -p "$stage/lib" "$stage/models" "$stage/source"
install -m 755 target/dist-build/release/vcam "$stage/vcam"
# Copy the real library (not the symlink) under the name vcam looks for.
install -m 644 "$(readlink -f lib/libonnxruntime.so)" "$stage/lib/libonnxruntime.so"
install -m 644 lib/onnxruntime-LICENSE.txt lib/onnxruntime-ThirdPartyNotices.txt "$stage/lib/"
install -m 644 models/mediapipe_selfie_segmentation_landscape.onnx "$stage/models/"
install -m 644 models/blaze_face_short_range.onnx "$stage/models/"
if (( with_rvm )); then
    install -m 644 models/rvm_mobilenetv3_fp32.onnx "$stage/models/"
fi
install -m 644 LICENSE "$stage/LICENSE"
install -m 755 packaging/install.sh "$stage/install.sh"
install -m 644 packaging/vcam.service "$stage/vcam.service"
./scripts/third-party-notices.py "$stage/THIRD_PARTY_NOTICES.txt"

# Complete corresponding source: every tracked or not-ignored file of the working tree, i.e.
# exactly what this binary was built from (uncommitted changes included).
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

cat > "$stage/README.txt" <<EOF
vcam $version: virtual webcam for Linux with background blur and replacement
==============================================================================

Requirements
  - Linux x86_64 with glibc 2.35 or newer (Ubuntu 22.04+, Debian 12+, Fedora 36+...)
  - A CPU with AVX2 (Intel Haswell / AMD Excavator, ~2015, or newer)
  - The v4l2loopback kernel module, which provides the virtual camera

1. Set up the virtual camera (once per boot, needs sudo)

     sudo apt install v4l2loopback-dkms v4l2loopback-utils   # Debian/Ubuntu, if not installed
     sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1

   To load it automatically at boot:

     echo v4l2loopback | sudo tee /etc/modules-load.d/v4l2loopback.conf
     echo 'options v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1' \\
       | sudo tee /etc/modprobe.d/v4l2loopback.conf

2. Install it for your user (no sudo needed)

     ./install.sh             # copies this folder to ~/.local/opt/vcam-$version, command: vcam
     ./install.sh --service   # ...and start vcam automatically at login (systemd user service)

   To upgrade, run install.sh from the new version's folder. ./install.sh --uninstall removes
   vcam (your settings stay in ~/.config/vcam). With the service:
     systemctl --user status vcam     journalctl --user -u vcam -f

   You can also run vcam straight from this folder (keep lib/ and models/ next to it):

     vcam   (or ./vcam)                          # blurred background
     ./vcam --mode image --image ~/photo.jpg     # replace the background with a picture
     ./vcam --mode image --image ~/clip.mp4      # ...or an animated GIF / a looping video
                                                 # (videos need ffmpeg: sudo apt install ffmpeg)
     ./vcam --help                               # all options

   Then pick "VCam" as the camera in Zoom, Teams, Meet, etc. Stop vcam with Ctrl+C.

   While vcam runs, open http://127.0.0.1:8137/ in a browser to change the background, blur
   strength, model, camera and resolutions live, with a preview. API documentation: http://127.0.0.1:8137/docs
   Changes are saved in ~/.config/vcam and restored the next time vcam starts.
   If your camera is not /dev/video0, pass --input /dev/videoN
   (list cameras with: v4l2-ctl --list-devices).

   vcam uses MJPEG when the camera offers it, otherwise YUYV, NV12 or GREY (possibly at a lower
   resolution to keep 30 fps). Newer laptops with MIPI cameras (e.g. Intel IPU6) need the
   vendor's camera relay service installed first so that a standard webcam device appears.

Troubleshooting
  "Invalid argument" when opening /dev/video10: another program left the virtual camera in a bad
  state. Reload the module:
    sudo modprobe -r v4l2loopback && sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1

License
  vcam is free software under the GNU GPL v3 or later, see LICENSE. You may use, modify and share
  it; if you share it, pass on these license terms and the source code.
  The complete source code of this build is in source/vcam-$version-src.tar.gz.
  Third-party components and their licenses: THIRD_PARTY_NOTICES.txt.
EOF

echo "==> Archiving"
tar -C "$root/dist" -czf "$root/dist/$name.tar.gz" "$name"
echo "Created dist/$name.tar.gz ($(du -h "$root/dist/$name.tar.gz" | cut -f1))"
