//! Timestamped bookmarks per media file.

use crate::backend::store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub time: f64,
    pub label: String,
}

fn bookmarks_file() -> PathBuf {
    store::data_dir().join("bookmarks.json")
}

fn load_all() -> HashMap<String, Vec<Bookmark>> {
    std::fs::read_to_string(bookmarks_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_all(m: &HashMap<String, Vec<Bookmark>>) {
    if let Ok(s) = serde_json::to_string_pretty(m) {
        let _ = store::write_atomic(&bookmarks_file(), &s);
    }
}

pub fn list_for(path: &str) -> Vec<Bookmark> {
    if path.is_empty() {
        return Vec::new();
    }
    let mut list = load_all().remove(path).unwrap_or_default();
    list.sort_by(|a, b| a.time.total_cmp(&b.time));
    list
}

pub fn add(path: &str, time: f64, label: Option<String>) -> Vec<Bookmark> {
    if path.is_empty() || !time.is_finite() || time < 0.0 {
        return Vec::new();
    }
    let mut all = load_all();
    let list = all.entry(path.to_string()).or_default();
    let lbl = label.unwrap_or_else(|| format!("Bookmark {}", store::format_time(time)));
    list.push(Bookmark { time, label: lbl });
    list.sort_by(|a, b| a.time.total_cmp(&b.time));
    let out = list.clone();
    save_all(&all);
    out
}

pub fn remove(path: &str, index: usize) -> Vec<Bookmark> {
    if path.is_empty() {
        return Vec::new();
    }
    let mut all = load_all();
    if let Some(list) = all.get_mut(path) {
        list.sort_by(|a, b| a.time.total_cmp(&b.time));
        if index < list.len() {
            list.remove(index);
        }
        let out = list.clone();
        if list.is_empty() {
            all.remove(path);
        }
        save_all(&all);
        return out;
    }
    Vec::new()
}
