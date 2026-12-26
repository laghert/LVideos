# LVideos — Architecture

**LVideos** (`dev.crystalde.LVideos`) is a native GTK4 / Libadwaita video player for **CrystalDE**, pairing a custom Cinema UI with the `libmpv2` rendering backend adapted from `vivi`.

---

## Directory Structure

| File | Responsibility |
|---|---|
| `src/main.rs` | Application bootstrap, EGL vendor selection (`backend::egl::select_vendor`), CLI flags (`--version`, `--help`), file/URL launch handling |
| `build.rs` | Compiles `data/lvideos.gresource.xml` so bundled icons are available at runtime |
| `src/win.rs` | Main `adw::ApplicationWindow`: Welcome screen, `gtk4::GLArea` cinema canvas, auto-hiding HUD, floating control card, OSD pill |
| `src/sidebar.rs` | `adw::OverlaySplitView` + `adw::ViewStack` side panel (`Queue`, `Tracks`, `Chapters`, `FX`) |
| `src/style.css` | Libadwaita-native HUD/welcome styling; surfaces use the system theme |
| `src/backend/player.rs` | `libmpv2` controller, bounded demuxer cache (48/16 MiB), playback/seek/volume/track API |
| `src/backend/render.rs` | Non-blocking FBO rendering into `gtk4::GLArea` (`BLOCK_FOR_TARGET_TIME = false`) |
| `src/backend/egl.rs` | Wayland/EGL vendor and context setup |
| `src/backend/mpris.rs` | MPRIS2 D-Bus integration via `zbus` for Dynamic Island and media keys |
| `src/backend/fx.rs` | Video picture adjustments & 10-band audio equalizer presets |
| `src/backend/abloop.rs` | A-B loop state and frame stepping |
| `src/backend/suboffset.rs` | Subtitle delay and external `.srt`/`.ass` loading |
| `src/backend/bookmarks.rs` | Timestamped video bookmarks |
| `src/backend/store.rs` | Recent media / *Continue Watching* persistence |
| `data/` | Desktop entry, GResource manifest, and scalable app/action icons |
