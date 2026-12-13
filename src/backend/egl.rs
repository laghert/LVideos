//! EGL vendor selection on NVIDIA-only Linux machines (adapted from Loafer19/vivi).

use std::path::{Path, PathBuf};

const NVIDIA_VENDOR_JSON: [&str; 2] = [
    "/etc/glvnd/egl_vendor.d/10_nvidia.json",
    "/usr/share/glvnd/egl_vendor.d/10_nvidia.json",
];

#[derive(Debug, Default)]
pub(crate) struct EglEnv {
    pub user_override: bool,
    pub flatpak: bool,
    pub render_drivers: Vec<Option<String>>,
    pub nvidia_json: Option<PathBuf>,
}

pub(crate) fn nvidia_only_vendor(env: &EglEnv) -> Option<&Path> {
    if env.user_override || env.flatpak || env.render_drivers.is_empty() {
        return None;
    }
    let all_nvidia = env
        .render_drivers
        .iter()
        .all(|d| d.as_deref() == Some("nvidia"));
    if !all_nvidia {
        return None;
    }
    env.nvidia_json.as_deref()
}

fn probe() -> EglEnv {
    let var = |k: &str| std::env::var_os(k).is_some();
    let mut render_drivers = Vec::new();
    if let Ok(dir) = std::fs::read_dir("/sys/class/drm") {
        for e in dir.flatten() {
            if !e.file_name().to_string_lossy().starts_with("renderD") {
                continue;
            }
            let driver = std::fs::read_link(e.path().join("device/driver"))
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            render_drivers.push(driver);
        }
    }
    EglEnv {
        user_override: var("__EGL_VENDOR_LIBRARY_FILENAMES") || var("__EGL_VENDOR_LIBRARY_DIRS"),
        flatpak: var("FLATPAK_ID") || Path::new("/.flatpak-info").exists(),
        render_drivers,
        nvidia_json: NVIDIA_VENDOR_JSON
            .iter()
            .map(PathBuf::from)
            .find(|p| p.is_file()),
    }
}

/// Call first thing in `main()`, before any thread, mpv or the Slint backend starts.
pub(crate) fn select_vendor() {
    let env = probe();
    if let Some(json) = nvidia_only_vendor(&env) {
        // SAFETY: called at the top of main() before any other thread exists.
        unsafe {
            std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", json);
        }
        if std::env::var_os("LVIDEOS_LOG").is_some() {
            eprintln!("[egl] NVIDIA-only GPU: EGL vendor {}", json.display());
        }
    }
}
