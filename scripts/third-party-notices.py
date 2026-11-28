#!/usr/bin/env python3
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later

"""Generates THIRD_PARTY_NOTICES.txt for a vcam release.

Lists everything shipped with or compiled into the binary, with license texts:
- the Rust crates linked into `vcam` (normal dependencies only, from `cargo metadata`),
- ONNX Runtime (its license and third-party notices are in lib/ next to the library),
- the segmentation models.

Usage: scripts/third-party-notices.py [OUTPUT]   (default: stdout)
"""

import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LICENSE_PREFIXES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")
RULE = "=" * 78

HEADER = f"""\
vcam third-party notices
{RULE}

Copyright (C) 2026 Bruno Macherel
vcam is licensed under the GNU General Public License v3.0 or later (see LICENSE).
It includes or uses the following third-party components.

{RULE}
Segmentation models
{RULE}

Robust Video Matting (models/rvm_mobilenetv3_fp32.onnx, if included)
  By Shanchuan Lin, Linjie Yang, Imran Saleemi, Soumyadip Sengupta
  https://github.com/PeterL1n/RobustVideoMatting
  License: GPL-3.0 (same text as vcam's LICENSE file)

MediaPipe Selfie Segmentation, landscape (models/mediapipe_selfie_segmentation_landscape.onnx)
  Copyright Google LLC; ONNX conversion by onnx-community
  https://huggingface.co/onnx-community/mediapipe_selfie_segmentation_landscape
  License: Apache-2.0 (text below, with the Rust crates)

Maneki-neko artwork (web/nekos/*.svg, embedded in the binary)
  Original artwork made for vcam; same license as vcam (GPL-3.0-or-later).

{RULE}
ONNX Runtime (lib/libonnxruntime.so.*)
{RULE}

  Copyright (c) Microsoft Corporation
  License: MIT, see lib/onnxruntime-LICENSE.txt
  Its own third-party notices: lib/onnxruntime-ThirdPartyNotices.txt

{RULE}
Swagger UI (served at /docs, embedded in the binary)
{RULE}

  Copyright SmartBear Software Inc.
  https://github.com/swagger-api/swagger-ui
  License: Apache-2.0 (text below, with the Rust crates; bundled via utoipa-swagger-ui-vendored)

{RULE}
Rust crates compiled into the vcam binary
{RULE}
"""


def shipped_crates():
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked",
             "--filter-platform", "x86_64-unknown-linux-gnu"],
            cwd=ROOT,
        )
    )
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    seen, stack = set(), [root]
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            # kind None = normal dependency; build and dev dependencies are not shipped.
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    seen.discard(root)
    return sorted((packages[p] for p in seen), key=lambda p: (p["name"], p["version"]))


def main():
    out = [HEADER]
    for p in shipped_crates():
        crate_dir = os.path.dirname(p["manifest_path"])
        out.append(f"\n{'-' * 78}\n{p['name']} {p['version']}\n  License: {p['license']}\n")
        if p.get("repository"):
            out.append(f"  Source: {p['repository']}\n")
        files = sorted(
            f for f in os.listdir(crate_dir) if f.upper().startswith(LICENSE_PREFIXES)
        )
        if not files:
            out.append("  (no license file shipped with this crate)\n")
        for f in files:
            with open(os.path.join(crate_dir, f), encoding="utf-8", errors="replace") as fh:
                out.append(f"\n--- {f} ---\n{fh.read().rstrip()}\n")
    text = "".join(out)
    if len(sys.argv) > 1:
        with open(sys.argv[1], "w", encoding="utf-8") as fh:
            fh.write(text)
    else:
        sys.stdout.write(text)


if __name__ == "__main__":
    main()
