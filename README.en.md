# Nítido

[Español](README.md) · **English**

![Nítido: the same frame before and after enhancement](imagenes/portada-en.png)

*A 360p test drawing enlarged to 1080p with Nítido's effects, at medium intensity. With real video, the result depends on its quality.*

Improves the picture of VLC and other video players on Windows, live: FSR upscaling, sharpening and noise reduction, with adjustable intensity.

*Nítido* is Spanish for "sharp". The app is in Spanish and English.

Written in Rust; the image effects are WGSL shaders that run on the graphics card.

**Download:** [Nitido-Windows.zip](https://github.com/Johnpunkpreem/nitido/releases/latest/download/Nitido-Windows.zip). Extract `Nitido.exe` to a permanent folder. Windows may warn about an unknown publisher, because the program is not signed. You can also [build it](#building).

## How to use it

1. Open `Nitido.exe`. It stays next to the clock; click its icon to open the panel.
2. Open a video in your player. It is enhanced automatically.
3. To enlarge it, keep the player **in a window** and press `Ctrl+F10`. If you use the player's own full screen, the player has already enlarged the video, so only sharpness and noise are improved.

<img src="imagenes/panel-en.png" width="400" alt="Nítido panel with intensity, noise reduction, shortcuts and starting with Windows">

| Shortcut | Action |
|---|---|
| `Ctrl+F9` | Turn on or off |
| `Ctrl+F10` | Full screen (`Esc` or double-click to exit) |
| `Ctrl+F11` | Compare: original on the left, enhanced on the right |
| `Ctrl+F7` / `Ctrl+F8` | Less / more intensity |

When it opens, Nítido looks for installed players and adds them to the list. Under **Players** you can turn them off without removing them, or search again.

**Automatic quality:** Nítido measures how long the graphics card takes for each frame. If it cannot keep up, noise reduction is paused first and then FSR upscaling, and both come back when there is room. Sharpness and intensity do not change. Every option stays available: with *Use everything anyway*, or by clearing the checkbox, they are always applied.

**Start with Windows:** tick that box in the panel and Nítido will be ready next to the clock when you turn on the computer, without opening its window. It is off by default.

Settings are saved per player in `%APPDATA%\Nitido\ajustes.json`.

## Limits

- DRM-protected video (Netflix, Disney+) is captured as a black picture.
- In Nítido's full screen the keyboard controls the player, but the mouse does not.
- Tested with VLC, MPC-HC, the Windows 11 Media Player, Windows Media Player, Stremio 5 and Asómate (up to 4 cameras; if it opens a second window, that one is not enhanced). The others are untested.
- With the Windows 11 Media Player, its title bar and buttons are also processed and enlarged.
- HDR is not supported.

## Building

Needs Rust and the Visual Studio C++ build tools.

```powershell
cargo build --release
```

For testing: `NITIDO_GPU=intel` forces a graphics card and `NITIDO_CARGA=4` pretends it is four times slower.

## Code

| File | Purpose |
|---|---|
| `src/players.rs` | Finds the player and the video area |
| `src/detect.rs` | Looks for installed players |
| `src/bars.rs` | Detects black bars so they can be cropped |
| `src/capture.rs` | Captures the window and passes it to wgpu |
| `src/quality.rs` | Automatic quality |
| `src/render.rs`, `src/shaders.wgsl` | Effects |
| `src/engine.rs` | Overlay window, shortcuts and tray icon |
| `src/panel.rs`, `src/settings.rs` | Panel and settings |
| `src/startup.rs` | Starting with Windows |
| `src/messages.rs` | Languages and notices |

## Support the project

Nítido is free and has no ads. If you find it useful, you can [buy me a coffee on Ko-fi](https://ko-fi.com/johnpunkpreem) to help me create more apps.
Giving [this project](https://github.com/Johnpunkpreem/nitido) a star also helps, and costs nothing.

## License

[MIT](LICENSE). Third-party components: [LICENCIAS.md](LICENCIAS.md) (in Spanish).
