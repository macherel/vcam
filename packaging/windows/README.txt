vcam @VERSION@: virtual webcam for Windows 11 with background blur and replacement
=================================================================================

Requirements
  - Windows 11 (the virtual camera uses an API that Windows 10 doesn't have), x64
  - A CPU with AVX2 (Intel Haswell / AMD Excavator, ~2015, or newer)
  - The Microsoft Visual C++ runtime: the installer installs or updates it. With the zip, most
    PCs have it already (if not: winget install Microsoft.VCRedist.2015+.x64)

Install
  The easiest way is the installer, vcam-@VERSION@-setup.exe: it asks for administrator rights
  (needed once, to register the virtual camera for the Windows camera service), installs vcam
  in C:\Program Files\vcam, and can start it whenever you log in. Remove it from Settings >
  Apps > Installed apps.

  From this folder instead (the zip), from PowerShell:

    powershell -ExecutionPolicy Bypass -File .\install.ps1 -Startup

  This does the same: copies vcam to C:\Program Files\vcam, registers the VCam camera, and
  starts vcam now and whenever you log in. To remove it:
    powershell -ExecutionPolicy Bypass -File "C:\Program Files\vcam\install.ps1" -Uninstall

  Either way, vcam runs with no window (log: %LOCALAPPDATA%\vcam\vcam.log), and your settings
  are kept in %APPDATA%\vcam. To see the log live, quit it (Task Manager) and run
  "C:\Program Files\vcam\vcam.exe" in a terminal. Leaving vcam running is cheap: it only uses
  your camera while an app watches VCam. To upgrade, install the new version over the old one.

  vcam's icon in the notification area (next to the clock; it may hide behind the ^ arrow) opens
  the settings page in a window of its own (click it), and its menu (right-click) turns "Start with Windows" on or off
  and quits vcam.

Windows may warn that the installer or install.ps1 comes from an unknown publisher (they are not
signed): choose "More info" then "Run anyway".

Use
  Pick "VCam" as the camera in Teams, Zoom, Meet, etc., then open http://127.0.0.1:8137/ in a
  browser to change the background, blur strength, model, camera and resolutions live, with a
  preview. API documentation: http://127.0.0.1:8137/docs

  Video backgrounds need ffmpeg in your PATH (winget install Gyan.FFmpeg).

  vcam reads MJPEG from the camera when it offers it, otherwise YUY2, NV12 or L8 (greyscale).
  Apps get VCam as NV12 or YUY2, in vcam's output size or one of the usual sizes (1920x1080,
  1280x720, 960x540, 640x480, 640x360), cropped to fit, never stretched.

License
  vcam is free software under the GNU GPL v3 or later, see LICENSE. You may use, modify and share
  it; if you share it, pass on these license terms and the source code.
  The complete source code of this build is in source\vcam-@VERSION@-src.tar.gz.
  Third-party components and their licenses: THIRD_PARTY_NOTICES.txt.
