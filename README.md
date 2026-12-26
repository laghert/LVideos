# LVideos — Native Libadwaita Video Player for CrystalDE

Complete rewrite of **LVideos** with a clean, Libadwaita-native interface on top of the **vivi** ([Loafer19/vivi](https://github.com/Loafer19/vivi)) `libmpv2` backend.

## Architecture

- **GUI (`src/win.rs`, `src/sidebar.rs`, `src/style.css`)**: Native GTK4 + Libadwaita:
  - **Welcome Screen**: A focused hero with the app icon, source actions (Open File, Open Folder, Open URL), drop hint, and *Continue Watching* rows.
  - **Non-blocking Cinema Surface (`gtk4::GLArea`)**: `libmpv2` renders into the GLArea FBO with `BLOCK_FOR_TARGET_TIME = false` so the GTK4/Libadwaita UI never stutters or blocks.
  - **Auto-hiding HUD**: Flat translucent top bar with resolution/codec/FPS badge, center OSD feedback pill, and a floating control card with a scrub bar, remaining/total time toggle, transport, volume, speed, tracks, FX, and fullscreen.
  - **Side Panel (`adw::OverlaySplitView` + `adw::ViewStack`)**: Side-by-side with the video, with a standard Libadwaita header and switcher.
    - **Queue**: Playlist management, shuffle, repeat, clear, and an empty-state placeholder.
    - **Tracks**: Audio tracks, subtitle tracks, external `.srt/.ass` loader, audio/subtitle delay, audio output device.
    - **Chapters**: A-B loop, frame step, timestamped bookmarks, chapters, and empty states.
    - **FX**: Video picture controls (brightness, contrast, saturation, gamma, hue, sharpen, deband, aspect ratio) and 10-band audio equalizer with presets.
  - **Iconography**: Adwaita symbolic icons throughout, plus bundled app/frame-step icons registered from a compiled GResource (`build.rs` + `data/lvideos.gresource.xml`).
- **Backend (`src/backend/`)**: Adapted from [Loafer19/vivi](https://github.com/Loafer19/vivi) (`player.rs`, `render.rs`, `egl.rs`, `mpris.rs`, `fx.rs`, `abloop.rs`, `suboffset.rs`, `bookmarks.rs`, `store.rs`).
- **System & CrystalDE Integration**:
  - `APP_ID = "dev.crystalde.LVideos"` with `.desktop` entry and scalable icons (`data/`).
  - Native MPRIS2 D-Bus interface (`src/backend/mpris.rs`) for CrystalDE Dynamic Island and lockscreen media controls.
  - Bounded `libmpv2` demuxer buffers (48 MiB forward / 16 MiB backward) for smooth playback with low memory overhead.

## Documentation

- [Architecture & Backend Modules (`docs/ARCHITECTURE.md`)](docs/ARCHITECTURE.md)

## Build & Install

Requires GTK 4.14+ and Libadwaita 1.8+ (as provided by CrystalDE).

```sh
cargo build --release
install -Dm755 target/release/lvideos ~/.local/bin/lvideos
install -Dm644 data/dev.crystalde.LVideos.desktop ~/.local/share/applications/dev.crystalde.LVideos.desktop
install -Dm644 data/icons/hicolor/scalable/apps/dev.crystalde.LVideos.svg \
  ~/.local/share/icons/hicolor/scalable/apps/dev.crystalde.LVideos.svg
gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor
```
