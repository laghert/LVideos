//! Per-file subtitle delay persistence (adapted from Loafer19/vivi).

use crate::backend::player::Player;
use crate::backend::store;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn offsets_file() -> PathBuf {
    store::data_dir().join("subtitle-offsets.json")
}

pub fn clamp_offset(o: f64) -> f64 {
    ((o * 20.0).round() / 20.0).clamp(-600.0, 600.0)
}

pub fn offset_label(o: f64) -> String {
    if o.abs() < 0.025 {
        return "0.0 s".into();
    }
    let a = o.abs();
    let n = if ((a * 10.0).round() - a * 10.0).abs() < 1e-6 {
        format!("{a:.1}")
    } else {
        format!("{a:.2}")
    };
    format!("{}{n} s", if o > 0.0 { "+" } else { "−" })
}

fn load_map() -> HashMap<String, f64> {
    std::fs::read_to_string(offsets_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_offset(key: &str, o: f64) {
    let mut m = load_map();
    if o.abs() < 0.025 {
        m.remove(key);
    } else {
        m.insert(key.to_string(), o);
    }
    if let Ok(s) = serde_json::to_string_pretty(&m) {
        let _ = store::write_atomic(&offsets_file(), &s);
    }
}

pub fn key_of(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let p = Path::new(path);
    if p.is_file() {
        let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        return Some(c.to_string_lossy().into_owned());
    }
    Some(path.to_string())
}

pub fn apply_saved(p: &Player) -> f64 {
    let Some(path) = p.get("path") else {
        return 0.0;
    };
    let Some(key) = key_of(&path) else {
        return 0.0;
    };
    let o = load_map().get(&key).copied().unwrap_or(0.0);
    p.set_f64("sub-delay", o);
    o
}

pub fn set_offset(p: &Player, o: f64) -> f64 {
    let o = clamp_offset(o);
    p.set_f64("sub-delay", o);
    if let Some(path) = p.get("path") {
        if let Some(key) = key_of(&path) {
            save_offset(&key, o);
        }
    }
    o
}
