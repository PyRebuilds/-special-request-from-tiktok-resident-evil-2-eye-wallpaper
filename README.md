# Resident Evil: Revelations 2 — Interactive ASCII Eye Wallpaper

A lightweight, native **Windows 10 & Windows 11** live desktop wallpaper written in **Rust + Win32** that renders a procedural ASCII recreation of the *Resident Evil: Revelations 2* eye behind your desktop icons and tracks your mouse cursor in real time.

No Wallpaper Engine, Lively Wallpaper, or Python installation required.

---

## Features
- **Procedural ASCII Eye Engine**: 3D-lit wrinkled skin heightfield, corroded riveted steel bulkhead frame with rust and dried blood drips, rotating bloodshot sclera veins, emerald-gold fibrous iris, dynamic pupil dilation, micro-saccades, and natural blinking.
- **Ultra-Low CPU Usage**: Native compiled Rust (~0.45 ms/frame active, ~0% CPU when idle or when a game is running) with dirty-cell ASCII blitting and double-buffered GDI rendering.
- **Multi-Monitor Support**: Runs on **all screens** simultaneously (each eye independently tracking your cursor) or on a single chosen monitor.
- **Windows 10 & Windows 11 (including 24H2 / 25H2)**: Automatically handles both Windows 11's raised desktop (`Progman` + layered child window) and classic `WorkerW` layouts.
- **Game Auto-Stop**: Automatically suspends rendering and audio completely whenever a game opens (Steam, Epic, Riot, Roblox, EA, Ubisoft, Xbox, or D3D fullscreen) and resumes when you close it.
- **Optional Audio**: Muted by default. Includes a built-in procedural dark ambient **Horror Synth** + heartbeat, and supports dropping any `.mp3` file right next to `RE_Rev2_Eye_Wallpaper.exe` with real-time volume control.
- **Native System Tray & Dark Controls Panel**: Click the eye icon in the Windows System Tray (bottom-right near the clock) to adjust volume, audio source, displays, frame rate (`30` / `45` / `60 FPS`), game auto-stop, and **Start with Windows**.

---

## Download & Run
1. Download **`RE_Rev2_Eye_Wallpaper.exe`** from the **Releases** page.
2. Double-click `RE_Rev2_Eye_Wallpaper.exe` to start it behind your desktop icons.
3. Click or right-click the **RE Eye icon** in your Windows System Tray to open **Controls & Volume** or quit cleanly.
4. *(Optional)* Drop any `.mp3` file in the same folder as `RE_Rev2_Eye_Wallpaper.exe` to use custom background music.

> **Note on Windows SmartScreen:** Because this is an open-source indie release without a paid code-signing certificate, Windows may show *"Windows protected your PC"* on first run. Click **More info → Run anyway**, or build it directly from source below.

### CLI Flags
- `--preview` — Opens in a normal resizable window instead of attaching to the desktop.

---

## Build from Source
Requires [Rust](https://rustup.rs/) (Windows MSVC toolchain):

```powershell
cargo build --release
```

The standalone executable will be generated at:
```
target\release\RE_Rev2_Eye_Wallpaper.exe
```

*(Optional: place an `ambient.mp3` inside `assets/` before running `cargo build --release` to embed it directly into the binary.)*

---

## License
MIT — see [LICENSE](LICENSE).
