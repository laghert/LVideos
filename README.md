# LVideos — Native Libadwaita Video Player for CrystalDE

Complete rewrite of **LVideos** with a native **GTK4 + Libadwaita** Cinema UI on top of the **vivi** ([Loafer19/vivi](https://github.com/Loafer19/vivi)) `libmpv2` backend.

## Architecture

- **GUI (`src/win.rs`, `src/sidebar.rs`, `src/style.css`)**: Native GTK4 + Libadwaita:
  - **Welcome Screen (`adw::StatusPage`)**: Open File, Open Folder, Open URL, and *Continue Watching* (`adw::PreferencesGroup`).
  - **Non-blocking Cinema Surface (`gtk4::GLArea`)**: `libmpv2` renders into the GLArea FBO with `BLOCK_FOR_TARGET_TIME = false` so the GTK4/Libadwaita UI never stutters or blocks.
  - **Auto-hiding HUD**: Translucent `adw::HeaderBar` with resolution/codec/FPS badge, center OSD feedback pill, and floating `osd` bottom controls with scrub bar and remaining/total time toggle.
  - **Native Side Panel (`adw::OverlaySplitView` + `adw::ViewStack`)**:
    - **Queue**: Playlist management, shuffle, repeat, clear.
    - **Tracks**: Audio tracks, subtitle tracks, external `.srt/.ass` loader, audio/subtitle delay, audio output device.
    - **Chapters**: A-B loop, frame step, timestamped bookmarks, chapters.
    - **FX**: Video picture controls (brightness, contrast, saturation, gamma, hue, sharpen, deband, aspect ratio) and 10-band audio equalizer with presets.
- **Backend (`src/backend/`)**: Adapted from [Loafer19/vivi](https://github.com/Loafer19/vivi) (`player.rs`, `render.rs`, `egl.rs`, `mpris.rs`, `fx.rs`, `abloop.rs`, `suboffset.rs`, `bookmarks.rs`, `store.rs`).
- **System & CrystalDE Integration**:
  - `APP_ID = "dev.crystalde.LVideos"` with `.desktop` entry and scalable icons (`data/`).
  - Native MPRIS2 D-Bus interface (`src/backend/mpris.rs`) for CrystalDE Dynamic Island and lockscreen media controls.
  - Bounded `libmpv2` demuxer buffers (48 MiB forward / 16 MiB backward) for smooth playback with low memory overhead.

## Documentation

- [Architecture & Backend Modules (`docs/ARCHITECTURE.md`)](docs/ARCHITECTURE.md)

## Build & Install

```sh
cargo build --release
install -Dm755 target/release/lvideos ~/.local/bin/lvideos
```
