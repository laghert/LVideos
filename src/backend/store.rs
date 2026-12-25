//! XDG paths, atomic file writes, media file helpers, and recent history.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const APP_DIR: &str = "lvideos";

fn xdg_dir(env: &str, fallback_sub: &str) -> PathBuf {
    if let Some(v) = std::env::var_os(env).filter(|v| !v.is_empty()) {
        return PathBuf::from(v).join(APP_DIR);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(fallback_sub).join(APP_DIR)
}

pub fn config_dir() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

pub fn data_dir() -> PathBuf {
    xdg_dir("XDG_DATA_HOME", ".local/share")
}

pub fn state_dir() -> PathBuf {
    xdg_dir("XDG_STATE_HOME", ".local/state")
}

pub fn watch_later_dir() -> PathBuf {
    state_dir().join("watch_later")
}

pub fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{fname}.tmp.{}.{seq}", std::process::id()));
    let res = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

pub fn display_name(path_or_url: &str) -> String {
    if path_or_url.contains("://") {
        let without_query = path_or_url.split('?').next().unwrap_or(path_or_url);
        let tail = without_query.rsplit('/').next().unwrap_or(path_or_url);
        if !tail.is_empty() {
            return tail.to_string();
        }
        return path_or_url.to_string();
    }
    Path::new(path_or_url)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path_or_url.to_string())
}

pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "webm", "avi", "mov", "m4v", "mpg", "mpeg", "flv", "wmv", "ts", "mts", "m2ts",
    "ogv", "3gp", "vob", "divx",
];

pub const AUDIO_EXTS: &[&str] = &["mp3", "flac", "ogg", "opus", "m4a", "aac", "wav", "wma"];

pub fn is_video_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

pub fn is_media_file(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        let lower = e.to_ascii_lowercase();
        VIDEO_EXTS.contains(&lower.as_str()) || AUDIO_EXTS.contains(&lower.as_str())
    })
}

pub fn format_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".into();
    }
    let total = secs.floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentItem {
    pub path: String,
    pub title: String,
    pub position: f64,
    pub duration: f64,
    pub timestamp: u64,
}

fn recent_file() -> PathBuf {
    data_dir().join("recent.json")
}

pub fn load_recent() -> Vec<RecentItem> {
    let items: Vec<RecentItem> = std::fs::read_to_string(recent_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    items
        .into_iter()
        .filter(|it| it.path.contains("://") || Path::new(&it.path).exists())
        .collect()
}

pub fn record_recent(path: &str, title: &str, position: f64, duration: f64) {
    if path.is_empty() {
        return;
    }
    let mut items = load_recent();
    items.retain(|it| it.path != path);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let clean_title = if title.is_empty() {
        display_name(path)
    } else {
        title.to_string()
    };
    items.insert(
        0,
        RecentItem {
            path: path.to_string(),
            title: clean_title,
            position: position.max(0.0),
            duration: duration.max(0.0),
            timestamp: now,
        },
    );
    items.truncate(16);
    if let Ok(json) = serde_json::to_string_pretty(&items) {
        let _ = write_atomic(&recent_file(), &json);
    }
}
