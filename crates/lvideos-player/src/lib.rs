#![allow(unsafe_op_in_unsafe_fn)]
//! lvideos-player — libmpv backend wrapper and playlist model for LVideos.
//!
//! This crate is UI-free: the desktop crate owns the GTK4 integration and
//! drives the mpv instance through [`mpv::Mpv`] and [`render::MpvRenderCtx`].

pub mod ffi;
pub mod mpv;
pub mod playlist;
pub mod render;
pub mod tracks;

/// Sensible mpv defaults, mirroring a Clapper-class setup:
/// hwdec, gpu-next-quality pipeline, HDR→SDR tone mapping and
/// display-resampled interpolated playback.
pub const DEFAULT_MPV_OPTIONS: &[(&str, &str)] = &[
    ("hwdec", "auto-safe"),
    // Render into the GTK GLArea via mpv_render_context — vo must stay
    // libmpv, otherwise mpv creates its own Wayland window next to the UI.
    ("vo", "libmpv"),
    ("profile", "high-quality"),
    ("tone-mapping", "spline"),
    ("video-sync", "display-resample"),
    ("interpolation", "yes"),
    ("keep-open", "yes"),
    ("idle", "yes"),
    ("sub-auto", "fuzzy"),
    ("terminal", "no"),

    // Bufory demuxera: domyślne 150/75 MiB RAM; lokalne pliki nie potrzebują
    // tak głębokiego bufora, jakość obrazu nie zmienia się ani o bit.
    ("demuxer-max-bytes", "48MiB"),
    ("demuxer-max-back-bytes", "16MiB"),

];

/// Formats seconds as `m:ss` / `h:mm:ss`; `None` renders as `--:--`.
pub fn format_time(seconds: Option<f64>) -> String {
    match seconds {
        Some(s) if s.is_finite() && s >= 0.0 => {
            let total = s.round() as u64;
            let h = total / 3600;
            let m = (total % 3600) / 60;
            let sec = total % 60;
            if h > 0 {
                format!("{h}:{m:02}:{sec:02}")
            } else {
                format!("{m}:{sec:02}")
            }
        }
        _ => "--:--".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_formatting() {
        assert_eq!(format_time(Some(0.0)), "0:00");
        assert_eq!(format_time(Some(61.4)), "1:01");
        assert_eq!(format_time(Some(3661.0)), "1:01:01");
        assert_eq!(format_time(None), "--:--");
        assert_eq!(format_time(Some(-1.0)), "--:--");
    }
}
