# vcam

A virtual webcam for Linux that reads your real camera, finds you in the picture, and blurs or
replaces the background. Any app (Zoom, Teams, Meet in Chrome or Firefox, OBS…) can pick it like
a normal camera.

Written in Rust, CPU only. At 1280×720 @ 30 fps on an i7-1260P it uses about **7 ms per frame for
blur** and **4–5 ms for image replacement**. Segmentation alone takes about 2 ms.

## Setup

1. **Rust** (if missing): `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`

2. **v4l2loopback**, the kernel module that provides the virtual camera device:

   ```bash
   sudo apt install v4l2loopback-utils v4l-utils
   sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1
   ```

   `exclusive_caps=1` is required: Chrome and other WebRTC apps ignore the device without it.
   To load it automatically at boot:

   ```bash
   echo v4l2loopback | sudo tee /etc/modules-load.d/v4l2loopback.conf
   echo 'options v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1' \
     | sudo tee /etc/modprobe.d/v4l2loopback.conf
   ```

3. **ONNX Runtime**, the neural-net inference engine. It is loaded at runtime from `lib/`:

   ```bash
   ./scripts/fetch-onnxruntime.sh
   ```

4. **Build**: `cargo build --release`

## Usage

```bash
# Blurred background (default)
./target/release/vcam

# Stronger blur
./target/release/vcam --blur-radius 10

# Replace the background with a picture (scaled and cropped to fill the frame)
./target/release/vcam --mode image --image ~/Pictures/office.jpg

# Plain copy, to check the camera → virtual camera path
./target/release/vcam --mode passthrough
```

Then select **VCam** as the camera in your video app. `vcam --help` lists all options:
`--input`/`--output` devices, `--width`/`--height`/`--fps`, `--smoothing` (mask stability vs.
lag), and `--threads` (inference threads).

Run with `RUST_LOG=debug` for more logging. vcam prints fps and per-frame timings every 5 seconds.

## How it works

```
 capture thread                         main thread
┌──────────────────────┐  latest   ┌─────────────────────────────────────────────────────────────┐
│ /dev/video0 (MJPEG)  │  frame    │ segment (256×144, ONNX) → temporal smoothing → upscale mask │
│ mmap → zune-jpeg RGB ├──────────▶│ background (blur at ¼ res, or a preloaded image)            │
└──────────────────────┘ (drop if  │ blend + RGB→YUYV directly into the v4l2loopback mmap buffer │
                          busy)    └─────────────────────────────────────────────────────────────┘
```

- **Capture** ([src/capture.rs](src/capture.rs)): reads MJPEG over V4L2 mmap streaming and decodes
  it on its own thread. The channel holds only one frame: if processing falls behind, frames are
  dropped instead of queued, so latency can't build up.
- **Segmentation** ([src/segment.rs](src/segment.rs)): uses the
  [MediaPipe selfie segmentation (landscape)](https://huggingface.co/onnx-community/mediapipe_selfie_segmentation_landscape)
  model (Apache-2.0, `models/`), run through ONNX Runtime.
- **Effects** ([src/effects.rs](src/effects.rs)): smooths the mask over time, scales it up
  bilinearly, then applies a contrast curve at full resolution so edges stay smooth. Blur means a
  4× downscale, three box-blur passes and an upscale. Blending and conversion to YUYV happen in a
  single pass.
- **Output** ([src/output.rs](src/output.rs)): a small raw-ioctl V4L2 mmap streaming writer.
  Streaming is used rather than `write()` because, with `exclusive_caps=1`, v4l2loopback can end up
  advertising no capabilities after a `write()`-based producer exits.

## Debugging

- `vcam --dump frame.yuv` processes about 6 s of camera frames, writes the last one to a file and
  exits, without touching the virtual camera. View it with
  `ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1280x720 -i frame.yuv frame.png`.
- `VCAM_TEST_IMAGE=photo.jpg cargo test --release -- --ignored` runs the pipeline on a still image
  and writes `target/test-{mask,blur,image}.png`.

## Troubleshooting

- **"setting 1280x720 YUYV on /dev/video10 … Invalid argument"**, or `v4l2-ctl -d /dev/video10 -D`
  lists neither *Video Capture* nor *Video Output*: the loopback device is wedged. This happens after
  other tools wrote to it with `write()`. Reload the module:
  `sudo modprobe -r v4l2loopback && sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1`
- **App doesn't list VCam**: make sure `exclusive_caps=1` is set and vcam is running before the app
  opens its camera list.
- **Undefined symbol `__isoc23_strtol` at build time**: this means the `ort` crate's own prebuilt
  ONNX Runtime was linked, which needs glibc ≥ 2.38. vcam uses `load-dynamic` with the library from
  `scripts/fetch-onnxruntime.sh` instead. Keep the `ort` features in `Cargo.toml` as they are.

## Ideas / next steps

- Better hair and edge quality with a matting model such as Robust Video Matting, possibly on the
  Intel iGPU through the OpenVINO execution provider.
- Run segmentation on its own thread at a lower rate and reuse the mask between runs.
- Video backgrounds, mirror mode, hot-reloading the background, and a tray or D-Bus toggle.
- Shrink the halo around the person in blur mode by excluding them from the blur input.
