# vcam

A virtual webcam for Linux and Windows 11 that reads your real camera, finds you in the picture,
and blurs or replaces the background. Any app (Zoom, Teams, Meet in Chrome or Firefox, OBS…) can
pick it like a normal camera. On Windows, see [Windows](#windows).

![A 15-second demo: the camera's picture, then the background blurred, replaced by a beach, with fireworks and a maneki-neko sticker, and with sunglasses and a mustache that follow the face](docs/screenshots/demo.webp)

| Camera | Blur | Background image |
|---|---|---|
| ![The camera's picture: a woman with headphones in her home office](docs/screenshots/camera.jpg) | ![The same picture with the room blurred](docs/screenshots/blur.jpg) | ![The same person in front of a beach](docs/screenshots/background-image.jpg) |

| [Stickers](#stickers) | [Face decorations](#face-decorations) |
|---|---|
| ![A fireworks sticker and a maneki-neko sticker, the cat behind the person's shoulder](docs/screenshots/stickers.jpg) | ![Sunglasses and a mustache on the person's face](docs/screenshots/face-decorations.jpg) |

The person, the room and the beach are AI-generated pictures: they show no real person or place.

Written in Rust, CPU only. Two segmentation models are supported:

| Model | Quality | Segmentation time* | License |
|---|---|---|---|
| [Robust Video Matting](https://github.com/PeterL1n/RobustVideoMatting) (default once downloaded) | Real alpha matte: clean hair, ear and neck edges; keeps chairs out | ~16–25 ms, on its own thread | GPL-3.0, downloaded by a script |
| [MediaPipe selfie segmentation](https://huggingface.co/onnx-community/mediapipe_selfie_segmentation_landscape) (bundled fallback) | Coarse 256×144 mask: blocky edges, can include the chair | ~2 ms | Apache-2.0, in `models/` |

\* i7-1260P, 1280×720. Either way the output keeps up with the camera (~28–30 fps). Compositing
takes about 8 ms per frame on the main thread, in parallel with segmentation.

## Install

vcam installs per user, in your home folder; only the virtual camera module needs sudo. It
needs an x86-64 CPU with AVX2 (from about 2015 on) and glibc 2.35 or newer (Ubuntu 22.04 or
newer).

1. **The virtual camera** (once per machine). This loads the module now and at every boot:

   ```bash
   sudo apt install v4l2loopback-utils v4l-utils
   sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1
   echo v4l2loopback | sudo tee /etc/modules-load.d/v4l2loopback.conf
   echo 'options v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1' \
     | sudo tee /etc/modprobe.d/v4l2loopback.conf
   ```

   Optional: `sudo apt install ffmpeg` for video backgrounds.

2. **vcam itself**: download `vcam-<version>-linux-x86_64.tar.gz` from the
   [Releases](https://github.com/macherel/vcam/releases) page (or
   [build it](#building-a-release)), then:

   ```bash
   tar -xzf vcam-1.1.0-linux-x86_64.tar.gz
   cd vcam-1.1.0-linux-x86_64
   ./install.sh --service
   ```

   This copies the folder to `~/.local/opt/vcam-<version>` and links it as `~/.local/bin/vcam`.
   `--service` also starts vcam now and at every login, as a systemd user service
   ([packaging/vcam.service](packaging/vcam.service)), which restarts it if it fails (for example
   when v4l2loopback isn't loaded yet at login). Leave it out
   to start `vcam` yourself. Leaving it running is cheap: vcam only uses the camera while an app
   watches the virtual camera.

3. **Use it**: pick **VCam** as the camera in your video app, and open
   **http://127.0.0.1:8137/** to change the background, the stickers, the face decoration, the
   camera and so on.

**Tray icon**: vcam shows a camera icon in the top bar (KDE, most desktops, and GNOME with the
AppIndicator extension, built into Ubuntu; elsewhere on GNOME, install "AppIndicator and
KStatusNotifierItem Support"). Its menu opens the settings page (as an app, in a window of its
own, when a Chromium-based browser is installed: Chrome, Chromium, Edge, Brave or Vivaldi; the
default browser wins if it is one of them, otherwise the page opens in the default browser), turns
"Start at login" on or off
(enables or disables the service; shown only once the service is installed) and quits vcam
(stopping the service when it runs as one). `--no-tray` hides it.

**Managing the service**

```bash
systemctl --user status vcam          # is it running?
journalctl --user -u vcam -f          # live log
systemctl --user restart vcam
systemctl --user disable --now vcam   # stop it and don't start at login
```

**Upgrading**: unpack the new release and run its `./install.sh`. It moves the `vcam` link to the
new version and restarts the service. Old versions stay in `~/.local/opt` until you delete them.

**Uninstalling**: `./install.sh --uninstall` from any release folder removes vcam, its link and
its service. Your settings stay in `~/.config/vcam`; delete that folder too to start fresh.

**Working on vcam while the service runs**: stop the service first (`systemctl --user stop vcam`).
Otherwise two vcams fight over the camera and the virtual camera.

## Windows

vcam also runs on Windows 11, where the camera is read through Media Foundation and VCam is a
Windows virtual camera (`MFCreateVirtualCamera`, which Windows 10 doesn't have).

The virtual camera's frames are served by a small DLL,
[crates/vcam-camera-windows](crates/vcam-camera-windows), which the Windows Camera Frame Server
service loads when an app opens VCam. It copies vcam's frames out of memory shared with vcam
([crates/vcam-shm](crates/vcam-shm)) and tells vcam how many apps are watching, so the real
camera only runs while someone is. The DLL must be registered for the whole machine, which needs
administrator rights once, at install.

Packaging from Linux, as a zip and an installer (`vcam-<version>-setup.exe`, made with NSIS):

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install mingw-w64 nsis
./scripts/fetch-onnxruntime.sh --windows
./scripts/fetch-vcredist.sh    # Microsoft's Visual C++ runtime installer, run by ours
./scripts/package-windows.sh   # → dist/vcam-<version>-windows-x86_64.zip and dist/vcam-<version>-setup.exe
```

The installer ([packaging/windows/vcam.nsi](packaging/windows/vcam.nsi)) installs to
`C:\Program Files\vcam`, registers the camera, installs or updates the Visual C++ runtime that
ONNX Runtime needs, adds Start menu shortcuts and optionally starts vcam at login; it uninstalls
from Settings > Apps. Neither it nor vcam is signed, so Windows warns
about an unknown publisher ("More info", then "Run anyway").

Or on Windows (Rust, Python and Git installed), as a zip only:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fetch-onnxruntime.ps1
powershell -ExecutionPolicy Bypass -File scripts\fetch-rvm.ps1        # optional, recommended
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1  # → dist\vcam-<version>-windows-x86_64.zip
```

Installing from the zip instead: `powershell -ExecutionPolicy Bypass -File .\install.ps1 -Startup`
copies vcam to `C:\Program Files\vcam`, registers the camera and starts vcam now and at login
(with no window; log in `%LOCALAPPDATA%\vcam\vcam.log`). Its `README.txt` has the details.
Settings are kept in `%APPDATA%\vcam`.

On Windows vcam shows an icon in the notification area: a click opens the settings page (as an
app, in Edge or another Chromium-based browser, the default one if it is), and its
menu turns "Start with Windows" on or off (the `vcam` value of
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`) and quits vcam. `--no-tray` hides it.
The Start menu's "vcam settings" opens the same window: it runs `vcam --open-settings`, which also
works on Linux (e.g. from a launcher).

Not on Windows yet: the low-light frame rate setting, and camera controls on VCam itself.

## Building from source

1. **Rust** (if missing): `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`

2. **v4l2loopback**, the kernel module that provides the virtual camera: see [Install](#install),
   step 1. `exclusive_caps=1` is required, because Chrome and other WebRTC apps ignore the device
   without it.

3. **ONNX Runtime**, the neural-net inference engine. It is loaded at runtime from `lib/`:

   ```bash
   ./scripts/fetch-onnxruntime.sh
   ```

4. **RVM model** (recommended; without it vcam uses the lower-quality MediaPipe model):

   ```bash
   ./scripts/fetch-rvm.sh
   ```

   RVM is GPL-3.0 licensed, so it is downloaded into `models/` but not committed.

5. **Build**: `cargo build --release`, then run `./target/release/vcam` (see [Usage](#usage)), or
   [build a release archive](#building-a-release) and install it as described in
   [Install](#install).

   While working on vcam, `cargo run --profile fast -- <options>` builds a binary as fast to run
   that rebuilds in seconds after a change, where `--release` takes minutes (it optimizes the
   whole program at once); it lands in `./target/fast/vcam`.

## Usage

```bash
# Blurred background (default)
./target/release/vcam

# Stronger blur
./target/release/vcam --blur-radius 10

# Replace the background with a picture (scaled and cropped to fill the frame)
./target/release/vcam --mode image --image ~/Pictures/office.jpg

# ...or an animated GIF, or a video that plays in a loop (videos need ffmpeg)
./target/release/vcam --mode image --image ~/Videos/beach.mp4

# Plain copy, to check the camera → virtual camera path
./target/release/vcam --mode passthrough
```

Then select **VCam** as the camera in your video app. `vcam --help` lists all options:
`--input`/`--output` devices, `--width`/`--height`/`--fps`, `--model` (force a model),
`--matte-resolution` (RVM input resolution, default 540 lines), `--model-size` (exact RVM input
size), `--threads` (inference threads), and
`--smoothing` (MediaPipe only: mask stability vs. lag).

**Cameras:** vcam prefers MJPEG, which most USB webcams offer at 720p30. For cameras without it,
it falls back to YUYV, then NV12, then GREY, and picks the largest size that still reaches `--fps`. For
example, it uses 640×360 @ 30 fps rather than 1280×720 @ 10 fps, scaled up to the output
resolution. Use `--input-format` (or the web UI) to force a format. The web UI's device list, or
`v4l2-ctl -d /dev/video0 --list-formats-ext`, shows what a camera offers.

Newer laptops with MIPI cameras (e.g. Intel IPU6) don't expose a standard webcam device. They need
the vendor's relay service (`v4l2-relayd` / libcamera), which provides one, usually in NV12 or
YUYV, that vcam can then use via `--input /dev/videoN`.

**Greyscale (GREY) cameras** work too: the infrared camera that laptops use for face login, and
monochrome industrial or microscope cameras. The picture is black and white, which background
images and blur keep in colour. On an infrared camera, segmentation still finds you, but edges are
softer than with a colour camera, clothes can look very different (a green hoodie shows as white),
and the image depends on the infrared in the room: bulbs give plenty, LED lighting almost none.
The camera's own infrared light usually stays off on Linux; the third-party
`linux-enable-ir-emitter` tool can switch it on.

Run with `RUST_LOG=debug` for more logging. vcam prints fps and per-frame timings every 5 seconds.

## Animated backgrounds

Besides still images, image mode can show:
- **Animations** (animated GIF, WebP or PNG). They're decoded in pure Rust, so they need nothing
  extra, and they loop with their own frame timing.
- **Videos** (MP4, WebM, MOV, MKV, anything ffmpeg reads). They play in a loop, without sound,
  scaled and cropped to fill the frame. They need the `ffmpeg` program (`sudo apt install
  ffmpeg`); without it, vcam refuses video uploads with a clear message and `/api/status` reports
  `"video_backgrounds": false`.

Animations and videos play on their own thread, and vcam always uses the latest frame, so they
never slow down the camera image. They pause while the background isn't shown (blur or off), so
an unused video costs nothing; a 960×540 video uses about 13% of one CPU core while playing.
Uploads and downloads from a link are limited to 300 MB (and 2 minutes for a download), and very long animations are refused in favour of a video file
(their frames are kept in memory).

## Backgrounds from a link

Instead of uploading a file, you can paste a link in the web UI (or use `PUT /api/background/url`).
vcam downloads it itself, so it works with sites that don't let other web pages read their images.

A link can be:

- a web address: `http://…` or `https://…`;
- a local file: a `file:///…` link, or the full path of a file on the computer running vcam, such
  as `/home/me/Pictures/beach.jpg`, `~/Pictures/beach.jpg` or, on Windows, `C:\Users\me\beach.jpg`.
  vcam reads it with your permissions. This is how to keep your own images in the favorites;
  with an update interval, vcam reads the file again at that interval (handy for an image another
  program rewrites).

When you choose a file or drop one in the web UI, its path goes in the link field, ready to keep
with ☆. Browsers don't tell web pages where a file is, so vcam looks for it: a file with the same
name, size and bytes in your pictures, videos, downloads, desktop and documents folders, then the
rest of your home folder (hidden folders skipped, 3 seconds at most). If it isn't found, the field
stays empty: paste the path yourself.

Choose an update interval to show a live image, such as a webcam snapshot. vcam then downloads a
new image at that interval. The link can contain the current local date and time:

| Placeholder | | Placeholder | |
|---|---|---|---|
| `{YYYY}` | year, `2026` | `{DD}` | day, `02` |
| `{YY}` | year, `26` | `{hh}` | hour, `17` |
| `{MM}` | month, `12` | `{mm}` | minute, rounded down to the interval, `20` |

For example, with a 10-minute interval, at 17:24
`https://example.com/webcam/{YYYY}/{MM}/{DD}/{hh}-{mm}.jpg`
becomes `…/2026/12/02/17-20.jpg`. Sites often publish an image a few minutes late. When the
newest one isn't online yet (HTTP 403 or 404, or no such file), vcam shows the previous one, up to 6 intervals
back, and tries again every minute. The link is saved, so it keeps updating after a restart.
Uploading a file, downloading a link once or removing the background stops it.

Pictures, videos and webcam images found online belong to their owners: use only those you have
the right to use.

**Favorites.** The ☆ button next to the link keeps it, with its update interval, under a name of
your choice; click a favorite to use it again. They're saved in `~/.config/vcam/favorites.json`.
The list is folded under **Favorites**; unfolded, it shows 5 rows at once and scrolls for the
others (change how many with **Advanced**). Hover a favorite to see its link; 🔄 shows its update
interval.

Favorites can be sorted into folders, and folders into folders (32 levels deep): with **Advanced**
on, **+** creates one; a click on a folder opens or closes it. Also with **Advanced** on, drag a
favorite or a folder by its **⋮⋮** handle to move it: between two rows, or onto a folder to put it inside. **✎** renames, **×**
removes (a folder with everything in it).

The page has no right-click menu.

## Stickers

Stickers are images placed in the picture: the 30 built-in images (twelve maneki-nekos, beckoning
lucky cats, and eighteen objects: plants, things for the desk, toys, seasonal ones...) and your
own images, as many as you like at once. Turn them on under "Stickers" in the web
UI and add some with "+" (after On/Off), which opens the new sticker's settings. Each one is then
handled in the preview: drag
it to move it, drag its corner handle to resize it, or drag the round handle on its top edge to
tilt it (Shift: by 15°; it holds straight within 3° of upright, sideways or upside down). The
keyboard works too: arrow keys move it, Shift+arrows resize it, R tilts it 5° clockwise
(Shift+R the other way) and M mirrors it. Hovering it shows a gear, which opens its settings, and a "×", which removes it (Enter and
Delete on a focused sticker do the same). They're part of the background: you're composited in front of them, so
they disappear behind you when you lean over them. In passthrough mode there's no segmentation,
so they're drawn on top. Their positions and sizes are relative to the frame, so they stay right
when the resolution changes.

A sticker's settings choose what it shows, "One image" (picked in the list of images) or "Random
image" (see below), and set its size and "Animation": every built-in image moves (the cats'
paw beckons, the objects have their own animation), as do animated images and SVGs with moving
parts (see below); untick it to keep the sticker still. "Tilt" turns it (−180° to 180°) around its
centre, "Straighten" sets it back upright, and "Mirror" swaps its left and right (upside down is
mirrored and tilted 180°). Corners of a tilted sticker that go past the frame's edges are cut
off.

The built-in images are original vector art in [web/nekos/](web/nekos/) (the cats) and
[web/stickers/](web/stickers/) (the objects), rendered with resvg at the current size. The cats:

| Image | Look |
|---|---|
| `classic` | White calico, red collar, gold koban coin |
| `kuro` | Black cat with gold linework (wards off bad luck) |
| `kin` | All gold (wealth) |
| `sakura` | Pastel pink with a cherry blossom |
| `chibi` | Round kawaii cat with big sparkly eyes |
| `neon` | Glowing neon outlines |
| `pixel` | 8-bit pixel art |
| `ukiyo` | Vintage woodblock print, with waves and a red cartouche |
| `cyber` | Chrome cyborg with a glowing visor, cables and a tablet |
| `spooky` | Stitched, striped cat with big round eyes and curly ears |
| `watercolor` | Soft watercolour washes under an ink sketch |
| `steampunk` | Bronze cat with goggles, a copper bracer and brass gears |

The objects, each with its own tag and animation:

| Image | Look | Animation | Tag |
|---|---|---|---|
| `monstera` | Monstera with split leaves in a terracotta pot | Sways, each leaf at its own pace | `plant` |
| `cactus` | Smiling cactus in flower, in a striped pot | Sways, its flower bobs | `plant` |
| `bonsai` | Little tree in a shallow tray | Sways, its foliage breathes | `plant` |
| `mug` | Steaming mug of coffee with a heart | Steam wavers, the heart beats | `desk` |
| `books` | A stack of books with an apple on top | The apple wobbles | `desk` |
| `globe` | Desk globe on a brass stand (invented landmasses) | Turns one way, then the other | `desk` |
| `lava-lamp` | Purple lava lamp with orange wax | The wax rises and sinks | `retro` |
| `radio` | Retro transistor radio | The speaker pulses, notes float up | `retro` |
| `rubber-duck` | Yellow rubber duck | Bobs and rocks | `fun` |
| `rocket` | Toy rocket taking off | The flame flickers, it shakes | `fun` |
| `robot` | Tin toy robot | Waves hello, its lights blink | `fun` |
| `christmas-tree` | Small decorated Christmas tree with a present | The baubles twinkle, the star shines | `seasonal` |
| `snowman` | Snowman with a carrot nose, a top hat and a scarf | Waves, his scarf flutters, snow falls | `seasonal` |
| `jack-o-lantern` | Carved pumpkin lit by a candle, for Halloween | The candlelight flickers | `seasonal` |
| `easter-eggs` | Painted Easter eggs in a basket | The eggs wobble | `seasonal` |
| `heart-balloon` | Heart-shaped balloon on a string, for Valentine's Day | Floats and sways | `seasonal` |
| `sandcastle` | Sandcastle with a flag and a seashell, for summer | The flag flaps | `seasonal` |
| `fireworks` | Fireworks bursting in three colours, for New Year | Bursts in turn, sparks twinkle | `seasonal` |

Choosing an image also turns the stickers on. Each image's artwork is served at
`/stickers/<image>.svg`.

**Choosing an image.** In a sticker's settings, "One image" lists the images switched on; the
tags above them narrow the list down to the images with that tag (several tags: with any of
them), "All" shows them all again. The tags chosen stay while you reopen the same sticker's
settings.

**Random stickers.** "Random image" in a sticker's settings makes it
show another image each time an app starts using the virtual camera, picked among the images with
one of the tags chosen in its settings (click a tag to use it or not; only the tags of images
switched on are offered, and a random sticker starts with `maneki-neko`). Below the tags, a
preview shows the images it picks from, the one showing now outlined: click one (or reach it with
the arrow keys and press Enter) to show it now; the sticker stays random. Several
random stickers avoid showing the same image while they can. The next images are picked (and
drawn) when the camera turns off, and at startup, so they're there from the first frame; the web
UI shows them in the meantime.

**Tags, and switching images off.** With "Advanced" ticked, the gear button beside the
"Stickers" title opens the list of every image. Type a tag in an image's "+ tag" field and press
Enter to add it; the existing tags it doesn't have yet are suggested below the field, filtered as
you type (click one, or reach them with the Down arrow); "×" on a tag removes it. The built-in cats start
with the `maneki-neko` tag, the objects with theirs (see above). Untick an image to switch it off: it's hidden from the menu and never
picked at random, nor offered in a sticker's settings (at least one stays on); "Switch them all
on" puts them all back.

**Ordering the images.** Drag an image by its ⋮⋮ handle (top-left of its tile) to move it in the
list: a blue line shows where it goes, beside the nearest tile, so dropping it left of a row's
first tile puts it at the start of that row (left of the very first one, first); on the keyboard, the arrow keys on the handle move it one place, Home and End to the start
or the end, and Alt+Left/Right do the same from anywhere in the tile. The order is saved, and a
sticker's settings list the images in it.

**Your own images.** Click "Add images…" in that list, or drop images on it: the new images are
added at the end of the list, pulse briefly and the first one's "+ tag" field gets the focus, ready to tag it. A sticker's settings
then offer them. "×" on one of your images
(or Delete on the keyboard) deletes it; stickers showing it switch to another image. The images
live in `~/.config/vcam/stickers/` (`<config dir>/stickers/` with `--config-dir`; vcam moves the
older `nekos/` folder there), so you can also copy files there: SVG, PNG, JPEG, WebP or GIF, up to
20 MB and 4096×4096 pixels. Animated GIF, WebP and PNG (APNG) play in a loop at their own pace
(up to 300 frames); the checkbox then reads "Play the animation", and unticking it shows the
first frame only (`"wave": false` in the API). Use transparency for anything that isn't part of
the picture. Files copied into the folder are listed after the others, by file name, each time
you open the menu or the list, so there's no need to restart vcam; an edited file is picked up within a couple of
seconds.

**API.** `PATCH /api/config` with `stickers`:

```json
{"stickers": {"enabled": true, "items": [
  {"id": 1, "x": 0.76, "y": 0.62, "size": 0.34, "wave": true, "image": "kuro"},
  {"id": 2, "x": 0.05, "y": 0.1, "size": 0.3, "wave": true, "image": "kin", "random": true,
   "tags": ["maneki-neko"], "angle": -15, "flip": true}]}}
```

`items` replaces the whole list; x and y are the top-left corner and size is the height, all as
fractions of the frame (of the sticker untilted); `angle` tilts it clockwise in degrees (−180 to
180, 0 by default) and `flip` mirrors it; `image` is a built-in name or the file name of your
image. To change some
stickers only, send `"update": [{"id": 2, "x": 0.4}]`. `"disabled": ["spooky"]` switches images
off, `"tags": {"kuro": ["maneki-neko", "black"]}` sets an image's tags and
`"order": ["kuro", "my-cat.png"]` puts these images first, in that order (the others follow).
`GET /api/stickers` lists the images in that order with their proportions and tags,
`POST /api/stickers?name=my-cat.png` (the file as the body) adds one at the end and `DELETE /api/stickers/my-cat.png` deletes it. Settings saved by older
versions (a single maneki-neko under `overlay`) become one sticker.

- An SVG moves when it has moving parts, like the built-in images: an element with a
  `data-anim` attribute, whose `transform` attribute (or `opacity`, for `fade`) vcam rewrites in
  each frame. `rotate A1 A2 CX CY` turns it by A1 to A2 degrees (clockwise) around (CX, CY),
  `move X1 Y1 X2 Y2` moves it, `scale S1 S2 CX CY` scales it around (CX, CY), `fade O1 O2`
  changes its opacity. Each value goes smoothly from the first to the second and back once per
  cycle; add `@0.25` to start a part a quarter of a cycle late, `x2` to make it go twice per
  cycle. `data-anim-seconds="2"` on the `<svg>` element sets the cycle's length (1.4 s by
  default). For example `<g data-anim="rotate -5 5 100 200" transform="">` sways a group around
  (100, 200). The cats' rig, the raised paw in a group `<g id="paw" transform="rotate(0 X Y)">`,
  also works: the paw beckons. Other SVGs and still images don't move ("Animation" is then
  greyed out).
- SVG text isn't drawn (vcam is built without font support): convert text to paths first (in
  Inkscape, Path → Object to Path). Images an SVG links to are looked up next to it.

## Face decorations

vcam can draw decorations on your face that follow it, 32 of them:

- on your head: cat ears, bunny ears, reindeer antlers, a party hat, a wizard hat, a top hat,
  a crown, a flower crown, a Santa hat, a pirate hat, a hard hat, a halo, a headband, and hearts
  going round your head;
- on your eyes and forehead: blush, sunglasses, round glasses, heart glasses, 3D glasses, an eye
  patch, a superhero mask, a Venetian mask, a bindi and a third eye;
- on your chin and under your nose: a Santa beard, a goatee, a mustache, a handlebar mustache,
  cat whiskers, a clown nose, a pig snout, and snow falling around you.

Click them under "Face decoration" in the web UI. Each click puts one
on or takes it off, so you can wear several at once (a crown with sunglasses and a mustache).
"Off" hides them without forgetting which ones you chose, and "On" brings them back:
you can pick them while they're off and switch them on when you're ready. They're sized to your face, follow it when you move closer or
further away, and turn when you tilt your head. The beard and the mustache also follow your head tilting
back or forward, and they all follow your head turning left or right: the
ears, crown, mustache and beard are drawn unwrapped around the head, like a label
peeled off a can, so they turn with it and show their sides (the beard reaches your ears, the
crown goes all the way round), the glasses are a rigid, gently curved frame on the bridge of
your nose with temples back to your ears, and pointed hats stay over the middle of your head. Everyone in the picture gets them (up to four
faces). They're drawn on top of everything, headwear first, and they work in every mode,
including passthrough.

Faces are found by MediaPipe's [BlazeFace short-range model](https://huggingface.co/unity/inference-engine-blaze-face)
(Apache-2.0, bundled in `models/`), on the same ONNX Runtime as segmentation. Faces are found once
per frame, however many decorations are worn, and only while one is worn. There are two passes:
the whole frame first, then a square around each face, so that the face fills the model's input
and the eyes are found precisely even when your head is small in the picture. That takes about
1.5 ms, plus 1.5 ms per face. The size comes from the face's box, which stays the same when you
turn your head. Positions are smoothed with a One Euro filter: steady when you hold still,
without lag when you move. A face that's lost (turned away,
hidden) keeps its decoration for a quarter of a second, then it fades out. The model is made for
faces within about 2 m of the camera, as in a video call.

**Debug.** Tick "Show what the face detector finds" to see, on each face and in every frame, what
the detector returns, before smoothing: the face's box (white), the eyes (red: right, green:
left), the nose tip (blue), the mouth (yellow) and the ears (magenta: right, cyan: left). Right
and left are the person's: their right eye is on the left of the picture. It works with or
without decorations.

**Your own decorations.** With "Advanced" on, the gear beside "Face decoration" opens the
decoration manager, as for the sticker images: untick a decoration to switch it off (it's no
longer offered, nor drawn, and comes back when ticked again), and add your own images (SVG, PNG,
JPEG, WebP or GIF; a transparent background works best) with "+" or by dropping them there. For
each of yours, choose where it goes: on the head (its bottom edge just above the eyebrows, kept
over the middle of the head like the pointed hats), over the eyes (centred between them), under
the nose or round the chin (its top edge at the mouth); then its size and height. They're drawn
flat, sized to the face and turned with its tilt, in the same order as the built-in ones
(headwear first). The files are kept in `~/.config/vcam/decorations/` (or the `decorations`
folder of `--config-dir`), where you can also copy them; an animation shows its first frame.

The artwork is original vector art in [web/decorations/](web/decorations/), also served at
`/decorations/<id>.svg`. API: `GET /api/decorations` lists them, and `PATCH /api/config` with
`{"decoration": {"enabled": true, "styles": ["crown", "sunglasses"], "debug": false}}` sets the
ones chosen (`[]` for none) and whether they're shown (`enabled`, which keeps the choice when
false). `"disabled": ["santa-hat"]` switches decorations off, and
`"custom": {"my-hat.png": {"place": "head", "size": 2.4, "shift": 0}}` places one of yours
(`place`: `head`, `eyes`, `nose` or `chin`; `size`: its width in distances between the eyes,
0.3 to 8, `null` for the place's default; `shift`: down, or up if negative, -3 to 3).
`POST /api/decorations?name=my-hat.png` (the file as the body) adds one of yours and
`DELETE /api/decorations/my-hat.png` deletes it. `GET /api/status` shows `faces` (found in the
last frame), `face_ms` and `decorations_folder`.

## Features

Some features can be switched off, to keep the settings page simple. In the web UI, type the
Konami code (↑ ↑ ↓ ↓ ← → ← → B A, outside of a text field) to open the features panel:

| Feature | | Default |
|---|---|---|
| `blur` | The Blur mode | on |
| `background_image` | The Image mode: an image, animation or video behind you | on |
| `background_links` | Backgrounds from a link (once or updated at regular intervals) and favorite links | on |
| `stickers` | The stickers (images in the background) | on |
| `face_decorations` | Face decorations (and finding faces) | on |
| `face_debug` | Showing what the face detector finds (needs `face_decorations`) | off |
| `model_choice` | Choosing the segmentation model (switched off, the model in use is kept) | off |
| `title_bar` | The web UI's title bar | off |
| `status_panel` | The web UI's Status panel | off |

A feature switched off is hidden in the web UI, refused by the API (409) and has no effect: with
the Blur or Image mode switched off while in use, the camera image is passed through unchanged.
Its settings are kept, and are back when it's switched on again. "Restore the defaults" in the
panel (or `DELETE /api/features`) switches every feature back to its default. The API equivalent
of the panel is `PATCH /api/config` with e.g. `{"features": {"face_decorations": true}}`; the
features are saved with the other settings.

## Web UI and REST API

While vcam runs, open **http://127.0.0.1:8137/** to change settings live:
- background mode (blur, image or off);
- blur strength;
- a background image, animated GIF or video, by uploading it, pasting a link to it, or dropping it
  (or a link, or an image dragged from another web page) on the background field or on the preview;
- the model (RVM or MediaPipe);
- the RVM matte resolution (360p to 1080p);
- MediaPipe smoothing;
- the devices: camera, its format, resolution and frame rate, the virtual camera, and the output
  resolution;
- the stickers: on/off, each one's image (or the tags a random one picks among), waving, and its
  position and size, which you set by dragging it in the preview; the images' tags;
- the face decorations: on/off (keeping the ones chosen), which ones (several at once), those
  switched off, your own and where they go, and the face detector's debug view.

![The web UI: the preview with two stickers on a beach background, the Background panel in Image mode, and the Effects panel with the face decorations](docs/screenshots/web-ui.png)

The page shows the settings you change often: the background mode and image, favorite links,
the stickers and the face decorations. The **Background** panel sits next to the preview, the
**Effects** panel (stickers and face decorations, side by side) below it, and **Devices** under
Background. Each of the three has an **Advanced** switch for the others: blur strength, links and
the model in Background; the stickers' options and the face detector's debug view in Effects; the
camera's format, resolution and frame rate, the idle delay and the output resolution in Devices. Help texts are hidden: hover (or tap) the **?** next to a setting to read them. The
**Preview** (open) and **Devices** (folded) panels fold with a click on their title; a folded
preview requests no frames, so it doesn't keep the camera on. These choices are remembered by
the browser.

**Language:** the page and the tray menu speak English, French and German. The menu at the
bottom of the page (each language with its flag) chooses one; "Automatic" (the default) follows the system's language
(`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG` on Linux; the user's locale on Windows) for both
the page and the tray menu; failing that, the page tries the browser's languages, and both fall
back to English. The choice is saved with the other
settings (`"language": "auto" | "en" | "fr" | "de"` in `PATCH /api/config`) and the page reloads
in the new language; the tray menu follows within a second. Messages coming from vcam itself (the
API's errors) stay in English. The translations live in
[web/js/locales/](web/js/locales/) (one file per language, keyed by the English text), looked up
by [web/js/i18n.js](web/js/i18n.js).

The page also shows a live preview of what video apps receive and, if switched on (see
[Features](#features)), the camera details, fps and timings. Changes apply to the next frame. A model switch loads the new model in the background
while the current one keeps running, so the video doesn't freeze.

**Preparing changes.** To set things up during a call without anyone seeing it, click **Prepare**
above the preview. Until you click **Apply** or **Discard** in the bar that appears, what you
change goes to a draft: the preview (framed in orange) shows it, while video apps keep receiving
the current image. **Apply** sends the whole draft to the virtual camera at once and saves it;
**Discard** throws it away. A draft covers the background (mode, blur strength, image, animation,
video or link), the stickers placed (their images, positions, sizes, tilt and mirroring) and the
face decorations worn. The rest (devices, model, features, language, the image and decoration
libraries) always applies at once. The draft is kept in memory only: it's gone when vcam
restarts. Rendering it costs a second composition of each frame, only while the preview is open.

The same server provides a REST API, documented with OpenAPI:

| Endpoint | |
|---|---|
| `GET /api/status` | Camera, output, model, fps, timings, last error |
| `GET /api/config` | Current settings |
| `PATCH /api/config` | Change settings, e.g. `{"mode": "blur", "blur_radius": 12}` |
| `PUT /api/background` | Upload a background: image, animated GIF/WebP/PNG, or video |
| `GET /api/background/favorites` / `POST` | Favorite links, in folders (a folder has `items`): list, add (`{"name", "url", "refresh_minutes", "folder"}`) |
| `POST /api/background/favorites/folders` | New folder: `{"name", "parent"}` |
| `PATCH /api/background/favorites/{id}` / `DELETE` | Rename a favorite or folder (`{"name"}`), remove it (a folder with its contents) |
| `PUT /api/background/favorites/order` | Move favorites and folders: the whole tree, ids only: `[{"id": 4, "items": [{"id": 1}]}, {"id": 2}]` |
| `GET /api/background/locate?name=…&size=…` | Where a file chosen in the web page is on this computer: `{"path"}`, or 404 |
| `PUT /api/background/url` | Download (or read, for a local file) the background from a link, once or every few minutes: `{"url": "https://…/{hh}-{mm}.jpg", "refresh_minutes": 10}` |
| `GET /api/background` / `DELETE` | Thumbnail of the background / remove it |
| `GET /api/preview` | JPEG snapshot of the current output |
| `GET /api/devices` | Cameras (formats, sizes, frame rates) and virtual camera outputs |
| `GET /api/decorations` | Face decorations (built-in, then yours), to use in `decoration.styles` |
| `POST /api/decorations?name=…` / `DELETE /api/decorations/{id}` | Add one of your decorations (the file as the body) / delete it |
| `DELETE /api/features` | Switch every feature back to its default (see [Features](#features)) |
| `POST /api/draft` / `GET` | Start preparing changes (see above) / read the draft (404 when none) |
| `PATCH /api/draft` | Change the draft, as `PATCH /api/config` (what a draft doesn't cover applies live) |
| `POST /api/draft/apply` / `DELETE /api/draft` | Apply the draft / throw it away |
| `…/api/background…?draft=true` | `PUT`, `PUT …/url`, `GET` and `DELETE` on the draft's background |
| `GET /api/openapi.json` | OpenAPI 3.1 document |
| `GET /docs` | Swagger UI, to read the docs and try requests |

```bash
curl -X PATCH -H 'content-type: application/json' -d '{"mode":"blur","blur_radius":15}' \
  http://127.0.0.1:8137/api/config
curl -X PUT -H 'content-type: image/jpeg' --data-binary @beach.jpg http://127.0.0.1:8137/api/background
curl -X PATCH -H 'content-type: application/json' -d '{"mode":"image"}' http://127.0.0.1:8137/api/config
curl -X PATCH -H 'content-type: application/json' \
  -d '{"camera":{"device":"/dev/video2","width":1920,"height":1080,"fps":30}}' \
  http://127.0.0.1:8137/api/config
```

Invalid values return `400`, and valid values that can't be used right now return `409`. For
example, `image` mode without a background image, or a model that isn't installed. Both come with
`{"error": "..."}`.

**Devices.** `camera` and `output` changes reopen the devices before the request returns. The
camera image is scaled (and cropped to fill) to the output resolution, so the two are independent:
- **Camera changes** (device, format, resolution, frame rate) don't change what video apps
  receive, so they're safe during a call. There's only a short pause while the new camera starts.
- **Output changes** (virtual camera device or resolution) reopen the virtual camera.
  v4l2loopback refuses a new resolution while an app is reading it, so close the call first.

**Camera only when needed.** vcam opens the real camera only while some app reads the virtual
camera, or while the web UI's preview is open. When the last app stops, the camera, and its
light, turn off after 3 seconds, and segmentation stops. The delay covers apps that briefly close
and reopen their stream; change it in the web UI's Devices card or with
`--camera-idle-timeout SECONDS` (0 for right away, `never` to keep the camera on all the time).
Meanwhile vcam keeps feeding the virtual
camera a cheap black placeholder: with `exclusive_caps=1`, v4l2loopback only lists the virtual
camera in apps while it's fed. When an app starts reading, the camera turns back on within a
fraction of a second. This relies on v4l2loopback's "client usage" events (Ubuntu's 0.12.7 build
and newer upstream versions have them). Without them, or with `--dump`, the camera stays on.
`/api/status` reports `readers` and `camera_active`.
The page's "Live preview" switch, top right of the Preview card, turns the preview off so an open
page doesn't keep the camera on. The cat's drag box then shows the cat, so you can still place it.
The choice is remembered in that browser.

**Steady frame rate.** Many webcams lower their frame rate in low light to expose longer: brighter,
but jerky (often 10 fps in the evening). vcam turns that off by default, which is the camera's
`exposure_dynamic_framerate` control, so you keep 30 fps with a somewhat darker picture. The
Devices card's "Steady frame rate in low light" box (`camera.steady_framerate` in the API, or
`--dynamic-framerate` to start without it) changes it live, without restarting the camera. The
camera keeps such settings until it's unplugged, so vcam puts back the original value when it
stops (Ctrl+C or SIGTERM), and other apps are unaffected.

In the Devices card, the menus only offer what the selected camera supports:
- "Auto" shows the format it will use (e.g. "Auto (MJPG)");
- the resolution menu lists that format's sizes;
- the frame rate menu lists the rates the camera offers at that size. On many webcams, YUYV is
  30 fps only at small sizes, while MJPEG is 30 fps at every size.

Changing camera, format or resolution keeps your frame rate if it's still offered, and otherwise
switches to the highest one. `/api/devices` reports these rates per size (`fps`). Only when an
unsupported combination is requested, from the command line or the API, does vcam fall back to the
largest size that reaches the requested frame rate.

If the new device fails to open, vcam restores the previous one and the request returns `409`
with the reason. `/api/status` shows what the camera actually delivers, which can differ from the
requested size. If the camera disappears (e.g. unplugged), vcam keeps running, reports the error
and retries every 2 seconds.

**Saving:** every change made in the web UI or through the API is saved to `~/.config/vcam/`
(`$XDG_CONFIG_HOME/vcam`) and restored at the next start:
- `settings.json` holds the mode, blur strength, smoothing, matte resolution, model, camera idle
  timeout, camera, output, stickers (with the images' tags), face decorations and language;
- `background` holds the original uploaded image, animation or video.

Both files are readable only by you. At startup, an option typed on the command line wins over the
saved value for that setting. If a saved choice can't be used (a camera that isn't plugged in, a
model that isn't installed any more, or image mode with the image gone), vcam falls back to the
command-line default with a warning instead of failing.
`--config-dir DIR` saves somewhere else, and `--no-save` neither restores nor saves. To reset,
delete the folder.

`--http ADDR` changes the address (default `127.0.0.1:8137`) and `--no-http` disables the server.
The API has no authentication, so keep it on `127.0.0.1`. vcam warns if it listens on another
address. It only answers requests addressed to `localhost` or an IP address (403 otherwise), so
that a web page can't reach it through a domain of its own that points to 127.0.0.1 (DNS
rebinding).

## Building a release

The Linux archive (the Windows one is built as described in [Windows](#windows)):

```bash
./scripts/package.sh                 # → dist/vcam-<version>-linux-x86_64.tar.gz (~30 MB)
./scripts/package.sh --without-rvm   # smaller, MediaPipe only
```

The archive is self-contained: unpack it anywhere and run `./vcam`, or install it with
`./install.sh` (see [Install](#install)). It still needs v4l2loopback, and its `README.txt`
explains the setup. vcam finds `models/` and `lib/` next to the executable (or under
`$VCAM_DATA_DIR`, or `<prefix>/share/vcam` when installed in `<prefix>/bin`).

The binary is built for x86-64-v3 (AVX2) rather than this machine's exact CPU, so that it runs
on other machines, and contains no local paths.

Because vcam is GPL-3.0, sharing a binary means passing on the license and the source code. The
archive already includes `LICENSE`, `THIRD_PARTY_NOTICES.txt` (generated by
`scripts/third-party-notices.py`) and `source/vcam-<version>-src.tar.gz`. That source tarball is
the exact working tree the binary was built from, uncommitted changes included. Sharing the git
repository instead also works: others run the two fetch scripts and `cargo build --release`.

## How it works

```
 capture thread            segment thread                  main thread
┌────────────────────┐   ┌─────────────────────────┐   ┌──────────────────────────────────────────┐
│ /dev/video0 MJPEG  │   │ frame N+1:              │   │ frame N (with its own mask):             │
│ mmap → zune-jpeg   ├──▶│ RVM / MediaPipe (ONNX)  │──▶│ upscale mask; estimate real background   │
│ RGB (drop if busy) │   │ → alpha                 │   │ new background: that blur, or an image   │
└────────────────────┘   └─────────────────────────┘   │ matte + RGB→YUYV into the loopback buffer│
                                                       └──────────────────────────────────────────┘
```

An HTTP thread ([src/api.rs](src/api.rs): axum, plus utoipa for the OpenAPI document) validates
changes and stores them in shared state ([src/control.rs](src/control.rs)). The video loop checks
a generation counter once per frame and applies whatever changed.

The web UI is plain HTML, CSS and JavaScript, built into the binary and served at `/`, `/css/…`
and `/js/…`. [web/index.html](web/index.html) holds the markup; [web/css/](web/css/) and
[web/js/](web/js/) hold one file per part of the page (the Background card, stickers, a sticker's
settings, the image library, the language menu, …). The scripts are ES modules, with no build
step: index.html loads [app.js](web/js/app.js), which imports the others and starts the page.
[core.js](web/js/core.js) (API calls, settings, state, `render()`) imports nothing but
[i18n.js](web/js/i18n.js), so it runs before the parts, which all use it. A module changes
another's state through its setters (`setConfig`, `setLibrary`, …), since imports are read-only.
A new file must also be listed in `WEB_FILES` in src/api.rs; a test checks that the page loads
every file listed there, following the imports.

Segmentation of frame N+1 runs while frame N is composited, so the frame rate depends on the
slower of the two stages rather than their sum. Each mask always travels with its own frame, so
it never lags behind the image. The cost is about one frame of extra latency.

- **Capture** ([src/capture/](src/capture/)): reads MJPEG (or YUYV/NV12/GREY) and converts it to
  RGB on its own thread. Talking to the camera is a backend per OS: V4L2 mmap streaming on Linux
  ([v4l2.rs](src/capture/v4l2.rs)), a Media Foundation source reader on Windows
  ([mediafoundation.rs](src/capture/mediafoundation.rs)); decoding and scaling are shared. The channel holds only one frame: if
  processing falls behind, frames are dropped instead of queued, so latency can't build up.
- **Segmentation** ([src/segment.rs](src/segment.rs)): runs ONNX Runtime on its own thread. The
  model type is detected from its inputs.
  - **RVM** gets a 960×540 input by default (the matte resolution setting), and its
    `downsample_ratio` is set so its backbone always works at about 192 px wide (a smaller
    backbone lets the chair leak in; a larger one costs much more CPU for little gain). A larger
    input only makes RVM's built-in guided-filter refiner produce a finer matte, which is much
    cheaper: about 19 ms at 640×360, 24 ms at 960×540 and 31 ms at 1280×720 on 2 threads. Its
    recurrent state is carried between frames, which keeps it stable over time.
  - **MediaPipe** produces a probability map. It gets temporal smoothing plus a contrast curve,
    applied after upscaling so edges stay smooth.
  - ONNX Runtime threads don't spin-wait, which leaves CPU for compositing and the video call.
- **Effects** ([src/effects.rs](src/effects.rs)): scales the mask up bilinearly.
  - **Background estimate:** a mask-weighted blur (4× downscale, three box-blur passes, upscale)
    in which person pixels, slightly dilated, get zero weight. The result is the real background
    with the person removed and the gap filled from the surroundings. In blur mode it is the new
    background, so there's no halo of the person's colours.
  - **Edges:** where alpha is partial, a camera pixel is a mix of person and real background.
    The compositor keeps the sharp camera pixel and swaps only the background's share:
    `out = camera + (1 − α) · (new background − real background)`. Beyond the edge band, the
    estimate above stands in for the real background. This keeps jaw, hand and hair edges as
    sharp as the camera image, without a fringe of the old background, in both modes and with
    both models. Matting and conversion to YUYV happen in a single pass.
- **Output** ([src/output/](src/output/)): the `VirtualCamera` trait, with a backend per OS.
  - **Linux** ([v4l2loopback.rs](src/output/v4l2loopback.rs)): a small raw-ioctl V4L2 mmap
    streaming writer. Streaming is used rather than `write()` because, with `exclusive_caps=1`,
    v4l2loopback can end up advertising no capabilities after a `write()`-based producer exits.
  - **Windows** ([mediafoundation.rs](src/output/mediafoundation.rs)): registers VCam for as long
    as vcam runs and copies each frame into the memory its DLL reads (see
    [Windows](#windows)).

## Debugging

- `vcam --dump frame.yuv` processes about 6 s of camera frames, writes the last one to a file and
  exits, without touching the virtual camera. View it with
  `ffmpeg -f rawvideo -pix_fmt yuyv422 -s 1280x720 -i frame.yuv frame.png`.
- `VCAM_TEST_IMAGE=photo.jpg cargo test --release -- --ignored --nocapture` runs the pipeline on a
  still image, prints segmentation and blur timings, and writes `target/test-{mask,bg,blur,image}.png`.
  Optional variables: `VCAM_TEST_MODEL` (defaults to MediaPipe), `VCAM_TEST_SIZE`,
  `VCAM_TEST_THREADS`, `VCAM_TEST_RATIO`.
- `VCAM_TEST_OUTPUT=/dev/video10 cargo test survives_new_readers -- --ignored` checks, on a real
  v4l2loopback device, that the virtual camera keeps going when apps start and stop reading it.
  `keeps_buffers_when_reader_joins_mid_frame` checks, the same way, that it keeps using all its
  buffers when an app joins while a frame is being rendered, and `readers_survive_others_joining`
  that an app joining doesn't stop the ones already reading. Stop vcam first.

- `node scripts/ui-test.mjs http://127.0.0.1:8137 /tmp/shots` drives the web UI in headless Chrome
  with real mouse and keyboard input: the style picker, dragging and resizing the cat, and checks
  the results through the API. It needs Node.js 22+ and Chrome, and it changes settings, so run it
  against a vcam started with `--dump` and `--config-dir` pointing at a temporary folder. It saves
  screenshots to the given folder.

## Troubleshooting

- **"setting 1280x720 YUYV on /dev/video10 … Invalid argument"**, or `v4l2-ctl -d /dev/video10 -D`
  lists neither *Video Capture* nor *Video Output*: the loopback device is wedged. This happens after
  other tools wrote to it with `write()`. Reload the module:
  `sudo modprobe -r v4l2loopback && sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1`
- **"does not offer any supported format"**: the camera offers none of MJPEG, YUYV, NV12 or GREY. The
  error lists what it does offer; a converter for that format can be added in `src/capture/`.
- **"Device or resource busy"** when an app opens VCam: another app is probably using it already. Since
  version 0.14.0, v4l2loopback lets only one app at a time read a virtual camera (Ubuntu 26.04 has
  0.15.3). Close VCam in the other app first; `fuser -v /dev/video10` lists the programs that have it
  open, vcam included. Writing to several virtual cameras, one per app, is proposed in
  [#5](https://github.com/macherel/vcam/issues/5).
- **"VIDIOC_DQBUF: Invalid argument"**, or VCam stops in one app when another one opens it: this is a
  bug in v4l2loopback 0.12.7 (the one in Ubuntu's 6.8 kernels). vcam makes it rarer, but can't
  prevent it. Open VCam again in the app that stopped.
- **App doesn't list VCam**: make sure `exclusive_caps=1` is set and vcam is running before the app
  opens its camera list.
- **Undefined symbol `__isoc23_strtol` at build time**: this means the `ort` crate's own prebuilt
  ONNX Runtime was linked, which needs glibc ≥ 2.38. vcam uses `load-dynamic` with the library from
  `scripts/fetch-onnxruntime.sh` instead. Keep the `ort` features in `Cargo.toml` as they are.

## Contributing

Bug reports, ideas and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md), and the
[code of conduct](CODE_OF_CONDUCT.md).

## Support the project

vcam is free software. If it is useful to you, you can support its development on
[Buy Me a Coffee](https://buymeacoffee.com/macherel). Donations are optional and do not
unlock features or priority support.

## License

Copyright (C) 2026 Bruno Macherel

vcam is licensed under the [GNU General Public License v3.0 or later](LICENSE).

Third-party components:
- Rust crates under MIT, Apache-2.0, Zlib, BSD, ISC and similar licenses, all compatible with
  GPL-3.0.
- [ONNX Runtime](https://onnxruntime.ai/) (MIT).
- The MediaPipe model (Apache-2.0).
- The RVM model (GPL-3.0).
- On Windows, the installer carries Microsoft's Visual C++ Redistributable, unmodified, to
  install the Visual C++ runtime.

`scripts/third-party-notices.py` lists them all with their license texts.

## Ideas / next steps

- Run RVM on the Intel iGPU through the OpenVINO execution provider, to free the CPU.
- RVM still sometimes counts a small patch of background enclosed by ear, neck and chair as
  person. The larger `rvm_resnet50` model, or a higher `--model-size`, may help at more CPU.
- Video backgrounds, mirror mode, hot-reloading the background, and a D-Bus toggle.
- macOS: a CoreMediaIO Camera Extension for the virtual camera, and AVFoundation for the camera
  (needs an Apple Developer ID to sign the extension).
