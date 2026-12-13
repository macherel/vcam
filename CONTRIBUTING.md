# Contributing to vcam

Thanks for your interest in vcam! Bug reports, ideas and pull requests are all welcome.

Everyone taking part is expected to follow the [code of conduct](CODE_OF_CONDUCT.md).

## Reporting a bug

Open an [issue](https://github.com/macherel/vcam/issues) with:

- your system (Linux distribution or Windows 11 build) and vcam version (`vcam --version`);
- your camera, and what `GET http://127.0.0.1:8137/api/status` returns while vcam runs;
- what you did, what you expected and what happened instead;
- the log: `journalctl --user -u vcam` for the Linux service, or `%LOCALAPPDATA%\vcam\vcam.log`
  on Windows. Running vcam with `RUST_LOG=debug` gives more detail.

Check [Troubleshooting](README.md#troubleshooting) in the README first: it covers the most common
camera and virtual camera problems.

## Suggesting a feature

Open an issue describing what you'd like to do and why. For a larger change, please discuss it in
an issue before writing the code, so that we agree on the approach first.

## Setting up

Follow [Building from source](README.md#building-from-source) in the README: Rust, v4l2loopback,
ONNX Runtime and the RVM model. Then:

```bash
cargo build --release
./target/release/vcam
```

If you run vcam as a service, stop it first (`systemctl --user stop vcam`): two vcams fight over
the camera and the virtual camera.

To work without touching your own settings or the virtual camera, keep the settings in a temporary
folder and write frames to a file instead of the virtual camera:

```bash
XDG_CONFIG_HOME=$(mktemp -d) ./target/release/vcam --dump /dev/null --dump-frames 1000000
```

## Making a change

- **Rust**: format with `cargo fmt --all`, and keep `cargo clippy --workspace --all-targets` free
  of warnings. The Windows code is checked from Linux with
  `cargo clippy --workspace --target x86_64-pc-windows-gnu` (after
  `rustup target add x86_64-pc-windows-gnu` and `sudo apt install mingw-w64`).
- **Web UI** ([web/](web/)): plain HTML, CSS and JavaScript ES modules, with no build step. vcam
  embeds the files in its binary, so rebuild it to see a change.
- **Texts**: the web UI and the tray menu speak English, French and German. When you add or change
  a text, add its translations to [web/js/locales/](web/js/locales/) (keyed by the English text)
  for the web UI, or to [src/i18n.rs](src/i18n.rs) for the tray menu. If you don't speak French or
  German, say so in the pull request and leave the English text: someone will translate it.
- **README**: update it when you change what vcam does, its options or its API.
- **New files** start with the copyright and license header, in the file's comment syntax:

  ```
  // Copyright (C) <year> <your name>
  // SPDX-License-Identifier: GPL-3.0-or-later
  ```

## Testing

```bash
cargo test --workspace
```

The tests run without a camera, a virtual camera or ONNX Runtime. They cover the settings, the
API, the stickers and decorations, and the web page's files.

For changes to the image pipeline, `VCAM_TEST_IMAGE=photo.jpg cargo test --release -- --ignored
--nocapture` runs it on a still image, and for changes to the web UI, `scripts/ui-test.mjs` drives
the page in headless Chrome. [Debugging](README.md#debugging) in the README explains both.

Please also try your change in a real video app (or with `ffplay /dev/video10`), and on Windows if
it touches Windows code and you can.

## Pull requests

- Keep each pull request to one change, and each commit to one step that builds and passes the
  tests.
- Write commit messages in English: a subject line that says what the change does, then, if
  useful, a body that explains why.
- Describe in the pull request what you changed, why, and how you tested it.

## License

vcam is licensed under the [GNU General Public License v3.0 or later](LICENSE). By submitting a
contribution, you agree that it is licensed under the same terms. You keep the copyright on your
contribution.
