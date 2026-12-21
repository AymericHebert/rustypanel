# RustyPanel

<img src="assets/layers.svg" alt="Layers" width="88">

A Rust utility for cooler LCD wallpapers on Windows 10 and 11 x64. This is a hardware test build. LOVINGCOOL playback has been observed on a 480 × 480 screen. Verification of the switching fix on hardware is pending.

## First run

1. Exit LcdWall and any vendor screen software using the same USB interface. Leave your fan and pump configuration alone.
2. Run `rustypanel.exe`. Check the display status. The built-in profiles cover LOVINGCOOL (USB serial, VID 33C3, automatic resolution when playback starts) and Thermalright Trofeo Vision 1920 × 462 (WinUSB, 0416:5408).
3. Drag a local picture onto a display or choose **Change wallpaper**. **Contain** keeps the whole picture visible. **Fill** crops the edges. The **Size** slider centers the image at 25–100% while keeping the LCD buffer at its target dimensions. Upgrading from 0.1.1 changes the built-in LOVINGCOOL profile from Fill to Contain by default. Rotation defaults to the value inferred from the LCD.
4. In **Library**, select a target display and click a thumbnail. Files are referenced in place. Removing a library shortcut keeps the original.
5. Closing the window keeps playback running by default. Click the tray icon or choose **Open RustyPanel** to restore the window. Use the tray menu to exit. If the main window stops responding for six seconds after you choose Exit, the tray terminates the process. Unsaved changes may be lost. Change startup, close behavior and appearance in Settings.

Settings are stored under the user's roaming application data folder in RustyPanel/config/settings.json. Startup is opt-in and uses the current user's Windows Run key. Disable it before moving or deleting the executable.

## Troubleshooting a frozen window

Windows uses DirectX 12 by default in 0.1.3. To compare with the previous renderer, launch `rustypanel.exe --opengl`. Close any other RustyPanel instances first.

A local log at `%APPDATA%\RustyPanel\config\rustypanel.log` records the renderer, settings saves, extended gaps between UI frames, and tray actions. The log contains no wallpaper paths or device serial numbers. An idle window can also mean it was minimized or hidden. If a switch freezes, choose Exit from the tray and keep the log for troubleshooting.

## Add a compatible display

Open **LCD models → Add LCD** or duplicate an existing profile. USB discovery lists devices by ID, including unrelated USB hardware. Check the vendor and product IDs against the LCD's hardware IDs in Device Manager. Only test a device known to use the selected protocol. No profile can teach RustyPanel a new wire protocol.

Choose the protocol, display name and resolution. Send the test pattern and check the white border, dark top stripe and color bars before saving. Testing pauses normal playback. Back or Cancel releases the device. Export custom profiles as JSON for sharing. Imported profiles require the same test. Each custom model matches one exact VID/PID pair. The built-in LOVINGCOOL profile skips explicitly configured IDs.

## Media and limitations

- JPEG, PNG, BMP, TIFF, ICO, WebP stills, animated GIFs and Thermalright .zt themes. FFmpeg is optional for video, HEIC and AVIF and must be on PATH or beside the executable. Codec availability depends on your FFmpeg build.
- Videos use up to 90 seconds at 20 fps. The first pass prepares a temporary disk cache of up to 1,800 frames per display. Changing an image or restarting the app rebuilds it. CPU usage overlay adds per-frame work.
- Previews show a still frame. CPU usage is the only live metric in this version. No GPU or temperature monitoring, vendor library migration or automatic updater yet.
- One display per USB ID. Devices with different protocols need a new implementation. Do not assume that a similar model name means compatibility.

## Build and test

Use stable Rust with the Windows MSVC toolchain and the Windows SDK. Run `cargo test --locked` and `cargo build --release --locked`. The executable is in `target/release`. Non-Windows builds are for UI and media testing only.

The opaque UI uses eframe and egui. The profile schema and packet tests are in `src/model.rs`, USB transport in `src/device.rs`, decoding in `src/media.rs` and playback in `src/play.rs`.

## Credits

Rust port based on the supplied GPLv3 LcdWall C# source. Thermalright protocol research credited by LcdWall to [thermalright-trcc-linux](https://github.com/Lexonight1/thermalright-trcc-linux). Optional [FFmpeg](https://ffmpeg.org/) is distributed separately. RustyPanel is independent of the hardware vendors.

[GNU GPL version 3](LICENSE)
