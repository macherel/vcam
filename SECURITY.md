# Security policy

## Supported versions

Security fixes go into the latest release only. Please upgrade to it before reporting a problem.

| Version | Supported |
|---|---|
| 1.0.x | Yes |
| Older | No |

## Reporting a vulnerability

Please don't report vulnerabilities in public issues. Report them privately, either:

- through GitHub: [Report a vulnerability](https://github.com/macherel/vcam/security/advisories/new)
  (the "Security" tab of the repository), which is preferred; or
- by email to [dev@macherel.fr](mailto:dev@macherel.fr).

Please include what an attacker could do, the vcam version and system, and the steps to reproduce
it. A proof of concept helps.

vcam is maintained by one person in their spare time. You can expect an acknowledgement within a
week, and an assessment soon after. Once a fix is released, the problem is published as a GitHub
security advisory, crediting you unless you'd rather not be named.

## What counts

vcam sees your camera and runs on your machine, so the most important problems are those that
let someone else see the camera picture, or run code or change files on the machine. For example:

- a web page, another program or another user on the machine that can use the web UI or the REST
  API (served on `127.0.0.1:8137`, without authentication), read the preview or change the
  settings;
- an image, animation, video or link used as a background, or a sticker image, that makes vcam
  run code, read files it shouldn't or reach other machines;
- on Windows, the virtual camera DLL, which runs inside the Windows Camera Frame Server service,
  and the installer, which runs as administrator.

These are not vulnerabilities in vcam:

- running the web UI on an address other than `127.0.0.1` with `--http`: the API has no
  authentication, and vcam warns about it;
- problems in the components vcam uses (ONNX Runtime, the models, v4l2loopback, ffmpeg), unless
  vcam's use of them makes the problem worse. Please report those to their projects.
