#!/usr/bin/env bash
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Downloads the Robust Video Matting model (MobileNetV3, fp32) into ./models.
#
# RVM (https://github.com/PeterL1n/RobustVideoMatting) is licensed under GPL-3.0, which is why it
# is downloaded rather than committed. vcam uses it automatically when present, and falls back to
# the bundled MediaPipe model (Apache-2.0) otherwise.
set -euo pipefail

URL=https://github.com/PeterL1n/RobustVideoMatting/releases/download/v1.0.0/rvm_mobilenetv3_fp32.onnx
SHA256=88d4531297118f595bf2fd60f6f566aec2e559393802d1f436c380f0cbbd2828

root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/models/rvm_mobilenetv3_fp32.onnx"
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

echo "Downloading RVM (MobileNetV3)..."
curl -sSfL -o "$tmp" "$URL"
echo "$SHA256  $tmp" | sha256sum -c --quiet
chmod 644 "$tmp"
mv "$tmp" "$dest"
trap - EXIT
echo "Installed $dest"
