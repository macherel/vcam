#!/usr/bin/env python3
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later

"""Generates THIRD_PARTY_NOTICES.txt for a vcam release.

Lists everything shipped with or compiled into the binaries, with license texts:
- the Rust crates linked into `vcam` (and on Windows the virtual camera DLL): normal
  dependencies only, for the target platform, from `cargo metadata`,
- ONNX Runtime (its license and third-party notices are in lib/ next to the library),
- the segmentation models.

Usage: scripts/third-party-notices.py [--target TRIPLE] [OUTPUT]   (default: stdout,
       x86_64-unknown-linux-gnu)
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
Models
{RULE}

Robust Video Matting (models/rvm_mobilenetv3_fp32.onnx, if included)
  By Shanchuan Lin, Linjie Yang, Imran Saleemi, Soumyadip Sengupta
  https://github.com/PeterL1n/RobustVideoMatting
  License: GPL-3.0 (same text as vcam's LICENSE file)

MediaPipe Selfie Segmentation, landscape (models/mediapipe_selfie_segmentation_landscape.onnx)
  Copyright Google LLC; ONNX conversion by onnx-community
  https://huggingface.co/onnx-community/mediapipe_selfie_segmentation_landscape
  License: Apache-2.0 (text below, with the Rust crates)

MediaPipe BlazeFace, short range (models/blaze_face_short_range.onnx)
  Copyright Google LLC; ONNX conversion by Unity Technologies
  https://huggingface.co/unity/inference-engine-blaze-face
  License: Apache-2.0 (text below, with the Rust crates)

Sticker artwork (web/nekos/*.svg, web/stickers/*.svg) and face decorations
(web/decorations/*.svg), embedded in the binary
  Original artwork made for vcam; same license as vcam (GPL-3.0-or-later).

{RULE}
ONNX Runtime (in lib/)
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

"""

CRATES = f"""\
{RULE}
Rust crates compiled into vcam
{RULE}
"""

# Only the Windows installer carries it (the zip does not): it runs it to install the runtime.
VCREDIST = f"""\
{RULE}
Microsoft Visual C++ Redistributable (Windows installer only)
{RULE}

  Copyright (c) Microsoft Corporation
  VC_redist.x64.exe, run by the installer to install the Visual C++ runtime and then deleted.
  Redistributed unmodified, as the Microsoft Visual Studio license terms allow for this file.
  https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist

"""


def shipped_crates(target):
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked",
             "--filter-platform", target],
            cwd=ROOT,
        )
    )
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    # Every workspace member is part of vcam (the program, the Windows camera DLL...).
    members = set(meta["workspace_members"])
    seen, stack = set(), list(members)
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            # kind None = normal dependency; build and dev dependencies are not shipped.
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    seen -= members
    return sorted((packages[p] for p in seen), key=lambda p: (p["name"], p["version"]))


def main():
    args = sys.argv[1:]
    target = "x86_64-unknown-linux-gnu"
    if args[:1] == ["--target"] and len(args) >= 2:
        target, args = args[1], args[2:]
    out = [HEADER] + ([VCREDIST] if "windows" in target else []) + [CRATES]
    for p in shipped_crates(target):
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
    if args:
        with open(args[0], "w", encoding="utf-8") as fh:
            fh.write(text)
    else:
        sys.stdout.write(text)


if __name__ == "__main__":
    main()
