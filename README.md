# RustyPanel 0.4.2

RustyPanel is a portable Windows 10 and 11 x64 app for LOVINGCOOL and Thermalright LCDs. Frame a picture, GIF or video for each display, add CPU and GPU readings, and keep playback running from the system tray.

[Windows builds](https://github.com/AymericHebert/rustypanel/actions/workflows/windows.yml?query=branch%3Amain) · [Display setup](#display-setup) · [Build from source](#build-from-source)

![RustyPanel display cards showing the same wallpaper framed for a square and a wide screen](docs/screenshots/displays.png)

## Get started

1. Open **Windows builds** above, choose the latest successful run on `main`, and download **RustyPanel-Windows-x64** under **Artifacts**. GitHub requires sign-in for artifact downloads.
2. Exit any previous copy from the tray. Close other LCD software using the same USB interface. Leave fan and pump controls alone.
3. Extract the archive into a writable folder and run `rustypanel.exe`. To upgrade an existing portable installation, replace just the executable. Keep `RustyPanel.ini`, `Wallpapers`, profile JSON files and any existing `ffmpeg.exe`.
4. Choose a file on a display card or drop it onto the card. Select **Edit wallpaper** to make adjustments. **Apply** saves the draft. **Cancel** or **Esc** discards it. The LCD continues playing the current wallpaper while you edit.

By default, closing the window leaves playback running. Click the tray icon to reopen RustyPanel or right-click it to exit. You can change this behavior in **Settings**.

## Edit wallpaper

![Crop tab with a 480 × 480 TXW818 preview, source overview, zoom and comparison controls](docs/screenshots/crop.png)

| Tab | Controls | Saved for |
| --- | --- | --- |
| **Crop** | Drag the preview or move the rectangle in the overview. Scroll to zoom. Use the grid or hold to compare with the original framing. | Each wallpaper on each display |
| **Layout** | Select Fill or Contain, set the wallpaper size from 25% to 100%, and choose automatic rotation or a fixed angle. | The selected display |
| **Stats** | Show CPU and GPU temperatures, usage and bars independently. Choose the color, opacity, size and top or bottom edge. | The selected display |

**Changing fit or size clears the current wallpaper’s custom crop when you apply.** Rotation keeps the crop. Reset crop returns to the display’s fit and size settings. The source file stays intact.

| Layout | Stats |
| --- | --- |
| ![Layout tab showing Fill, size presets and automatic rotation](docs/screenshots/layout.png) | ![Stats tab showing sensor choices, accent color and bar position](docs/screenshots/stats.png) |

Pause, step or seek to inspect an animation. The crop applies across the clip. Seeking only affects the preview. The editor uses sample readings, and the LCD shows live values or dashes for unavailable sensors.

## Display setup

- **LOVINGCOOL** uses USB serial and the dimensions and angle reported by the device. Leave rotation on **Automatic** for a standard TXW818 mounting. The 480 × 480 panel defaults to full resolution at up to 10 fps. While offline, the built-in preview assumes 480 × 480 and a 0° mounting angle until a device is detected.
- **Thermalright Trofeo Vision** uses WinUSB with USB ID `0416:5408`. Check the crop for its wide display independently.
- **Other models** can use **LCD models → Add model** or **Import JSON** with an existing supported protocol. Exact USB profiles take priority over the LOVINGCOOL wildcard. Use **Manage → Show test pattern** to verify the screen.

<details>
<summary>Media, sensors and troubleshooting</summary>

- **Library** copies imported files into `Wallpapers`. Right-click a thumbnail to pick a destination, open its folder or remove the library copy.
- **Media** supports still images, animated GIFs and Thermalright ZT themes. Video, HEIC and AVIF need a compatible [FFmpeg](https://ffmpeg.org/download.html) executable beside the app or on PATH. Video playback uses the first 90 seconds at up to 20 fps, subject to the panel limit. Up to 1,800 prepared frames per selection are cached under `%LOCALAPPDATA%\RustyPanel\frames`. Exit before clearing the cache.
- **Sensors** can use Argus Monitor or LibreHardwareMonitor. Enable AI access and kernel sensors in Argus for CPU package temperature. RustyPanel checks `stats.argus_path`, running Argus processes and standard install folders. For LibreHardwareMonitor, enable the local web server on port 8085.
- **Reconnect** retries the LOVINGCOOL serial connection. If opening the port or the handshake fails, Windows may ask for permission to restart the matching device. RustyPanel also retries disconnected displays every five seconds.
- **Portable settings** live beside the executable. RustyPanel reads `LcdWall.ini` when `RustyPanel.ini` is absent. The built-in profiles accept `lovingcool.json` and `thermalright.json` overrides with exact decimal USB IDs. The INI supports `lovingcool.port`, `lovingcool.min_frame_ms`, `lovingcool.anim_scale` and per-display `interval_ms`. Exit before editing these files.

</details>

## Build from source

Install stable Rust with the MSVC toolchain and the Windows SDK. From the repository root, run

```powershell
cargo test --locked
cargo build --release --locked
```

The executable is in `target\release\rustypanel.exe`. With FFmpeg on PATH, run `cargo test --release --locked ffmpeg_preview -- --ignored` to check video seeking and cropping. The tests simulate LCD transfers. USB reconnects, physical orientation and live sensors still need hardware checks.

## Credits and license

RustyPanel is a native Win32 Rust port of LcdWall, distributed under the [GNU GPL v3](LICENSE). Thermalright protocol research is credited by LcdWall to [thermalright-trcc-linux](https://github.com/Lexonight1/thermalright-trcc-linux). RustyPanel is independent of the hardware vendors.
