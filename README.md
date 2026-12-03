# LVideos — video player for CrystalDE

Modern, stable video player for the CrystalDE desktop (Wayland · GTK4 · Libadwaita),
built on **libmpv** with the mpv render API and a libplacebo-backed pipeline
(`gpu-next` quality defaults, HDR→SDR tone mapping, interpolated display-resync playback).

UX is forked in spirit from [Clapper](https://github.com/Rafostar/clapper) (GPL-3.0):
translucent bottom controls with 2.5 s auto-hide, seek bar with fill level,
fullscreen-first playback, playlist-from-directory and seek shortcuts.
Playback is powered by [mpv](https://mpv.io) (GPL-2.0+/LGPL-2.1+).
Licensed **GPL-3.0** — see `LICENSE`.

## Features

- libmpv backend: plays everything mpv does (mp4 / mkv / webm / avi / hevc / av1 / …)
- `hwdec=auto-safe`, `profile=high-quality`, `tone-mapping=spline`, `video-sync=display-resample`, `interpolation=yes`
- Video rendered into a `GtkGLArea` via `mpv_render_context` (OpenGL, EGL/Wayland through libepoxy)
- Libadwaita shell: `adw::HeaderBar` (title = playing file), playlist sidebar (`adw::OverlaySplitView`),
  properties dialog, about dialog
- Auto-hiding OSD controls (2.5 s idle), click/double-click on video, fullscreen (F11 / `f` / double-click)
- Seek bar with current/total time, ±10 s, volume popover + mute, playback-speed popover,
  subtitle & audio track selectors (external subtitle load via `sub-add`)
- Keyboard: `Space` play/pause · `←/→` ±10 s · `↑/↓` volume · `m` mute · `f`/`F11` fullscreen ·
  `n`/`b` next/previous · `l` playlist · `0–9` seek to % · `q` quit · `Esc` leave fullscreen
- Drag & drop files onto the window
- Single instance: `lvideos <file>` a second time hands the file to the running player (`Gio` `open`)
- Opening a file fills the playlist with all media files in its directory (Clapper-style browse)
- **MPRIS** on the session bus (`org.mpris.MediaPlayer2.LVideos`) — CrystalDE Dynamic Island,
  lockscreen and keyboard media keys control LVideos out of the box

## Dependencies (Arch / CachyOS)

```sh
sudo pacman -S --needed mpv gtk4 libadwaita libepoxy vulkan-radeon \
                        glib2        # glib-compile-resources for the build
```

(Vulkan driver per GPU: `vulkan-radeon` / `nvidia-utils` / `vulkan-intel`. mpv ≥ 0.38 required.)

## Build & run

```sh
cargo build --release
./target/release/lvideos                     # empty player, drag a file in
./target/release/lvideos ~/Videos/movie.mkv  # with a file
```

Tests:

```sh
cargo test -p lvideos-player
```

## Install (system)

```sh
sudo install -Dm755 target/release/lvideos /usr/local/bin/lvideos
sudo install -Dm644 crates/lvideos-desktop/data/dev.crystalde.LVideos.desktop \
    /usr/local/share/applications/dev.crystalde.LVideos.desktop
sudo install -Dm644 crates/lvideos-desktop/data/icons/hicolor/scalable/apps/dev.crystalde.LVideos.svg \
    /usr/local/share/icons/hicolor/scalable/apps/dev.crystalde.LVideos.svg
```

## Workspace layout

```
crates/lvideos-player    libmpv FFI (client + render API), event loop, playlist model, track parsing
crates/lvideos-desktop   GTK4/Libadwaita UI, MPRIS D-Bus bridge, gresources (icons)
crates/lvideos-desktop/data  .desktop file + icons (app icon & symbolic)
```

## Notes on the render backend

mpv's render API forces its own VO internally; the `vo=gpu-next` /
`gpu-context=waylandvk` defaults are set for a native-window fallback and for
probing. The in-process render path still goes through mpv's libplacebo-based
`gpu` renderer, so tone mapping, `profile=high-quality` and interpolation apply.
HDR passthrough depends on monitor + compositor support (Wayland HDR protocol).

## What needs a manual test

Automated smoke test covers launch + headless startup only. Manual checks:
actual video playback, seek smoothness, HDR tone mapping, MPRIS from a media
client (`playerctl -l`), Wayland fractional scaling, and the Dynamic Island
integration in CrystalDE.
