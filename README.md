# RustyPanel 0.3.0

<img src="assets/layers.svg" alt="Layers" width="88">

A Windows 10/11 x64 Rust port of LcdWall. This test build brings back the two display cards, portable wallpaper library and background tray controller. The window uses Win32 and GDI. LCD frames use the Windows GDI+ bicubic scaler and JPEG encoder. There is no DirectX or OpenGL window renderer.

## Run

1. Exit earlier versions, LcdWall and any vendor screen software using the same USB interface. Leave fan and pump configuration alone.
2. Extract to a writable folder. To reuse LcdWall selections, copy LcdWall.ini and its Wallpapers folder alongside rustypanel.exe before first launch. Keep the original folder as a backup. RustyPanel reads LcdWall.ini if RustyPanel.ini is absent and saves its own INI. Old RustyPanel 0.1 JSON settings are separate.
3. Run rustypanel.exe. Choose a file or drop an image on a card. Add files copies media into Wallpapers. Click a thumbnail to show it on one or both screens. Removing a wallpaper requests recycling the local library file.
4. Close the window to release the previews and keep playback running. Click the tray icon or launch the executable again to reopen. Right-click for status, Start with Windows and Exit. Startup is opt-in. Disable it before moving the folder.

## Workspace

Use Displays for wallpaper, rotation, fit, size, power and sensor controls. Pause playback in the sidebar to hold the current animation frame. Recent wallpapers are saved in the portable settings.

Library can prompt for the destination on each click or apply directly to a selected display. Right-click a tile for the full menu. LCD models supports adding a compatible model by USB IDs, importing and exporting JSON, duplicating profiles and testing a screen with color bars. Save the profile and choose Manage → Show test pattern. Choose Stop test pattern to return to its wallpaper. Exact USB profiles take priority over the built-in LOVINGCOOL wildcard.

Settings includes System, Light and Dark appearance, close to tray and startup. Existing installations retain their playback settings and default to the dark theme. The LCD stats overlay reuses its rendered graphics while the displayed values stay the same.

## Playback

LOVINGCOOL uses USB serial VID 33C3, the device-reported dimensions and automatic rotation. Small panels including the 480 × 480 TXW818 get full-size frames with a 100 ms animation minimum. Large LOVINGCOOL screens default to half-size animations. Thermalright Trofeo Vision uses WinUSB 0416:5408. Keep automatic rotation unless the mounting requires an override. Images fill the screen with a centered crop as in LcdWall.

GIF and Thermalright ZT animations are prepared before playback. Up to 1,800 packets are cached per selection under %LOCALAPPDATA%\\RustyPanel\\frames. Exit before clearing that folder. Video needs ffmpeg.exe beside the app or on PATH and uses the first 90 seconds at 20 fps. HEIC and AVIF also require a compatible FFmpeg. No automatic software installation or vendor task changes.

The LOVINGCOOL card shows the COM port and the underlying error when a connection fails. Reconnect closes and reopens the connection. If opening or the handshake fails, Reconnect requests a restart of the matching LCD device through Windows. Windows may prompt for administrator approval. After an interrupted session RustyPanel first tries to reopen the port, then attempts one device restart using its existing permissions if the previous device instance matches. It retries the connection every five seconds.

The stats bar follows LcdWall's CPU and GPU layout. CPU temperature comes from Argus or LibreHardwareMonitor. RustyPanel checks stats.argus_path in the portable INI, the running Argus process and the standard installation folders. In Argus enable AI access and kernel sensors for package temperature. RustyPanel also checks LibreHardwareMonitor's local web server on port 8085 for a missing temperature. Missing readings display as dashes.

## Compatible models

The two slots accept overrides named lovingcool.json and thermalright.json next to the executable. Use the corresponding protocol and exact decimal USB IDs for hardware known to implement it. For example, this is the built-in Thermalright unit.

```json
{"name":"Trofeo Vision","protocol":"Thermalright","vid":1046,"pid":21512,"width":1920,"height":462,"rotation":null}
```

For LovingCool use protocol "LovingCool" and the dimensions from the device reply. The original INI keys lovingcool.port, lovingcool.min_frame_ms, lovingcool.anim_scale and the per-display interval_ms can also be set while the app is closed. A new wire protocol requires a driver in src/device.rs and framing in src/model.rs.

## Build and test

Use stable Rust on Windows with the MSVC toolchain and Windows SDK. Run `cargo test --locked` and `cargo build --release --locked`. Native tests cover GDI+ encoding, switching GIF and PNG files using a simulated LCD transport, and window recreation. Physical USB and game compatibility need hardware testing.

## Credits

Rust port based on the supplied GPLv3 LcdWall C# source. Thermalright protocol research credited by LcdWall to [thermalright-trcc-linux](https://github.com/Lexonight1/thermalright-trcc-linux). Optional [FFmpeg](https://ffmpeg.org/) is distributed separately. RustyPanel is independent of the hardware vendors.

[GNU GPL version 3](LICENSE)
