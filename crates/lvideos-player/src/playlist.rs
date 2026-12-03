//! Playlist model (shared with the UI).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub duration: Option<f64>,
}

impl Track {
    pub fn from_path(path: &Path) -> Self {
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self {
            path: path.to_path_buf(),
            title,
            duration: None,
        }
    }
}

/// File extensions LVideos offers for directory scanning.
pub const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "avi", "mov", "m4v", "mpg", "mpeg", "ts", "flv",
    "ogv", "wmv", "hevc", "av1", "m2ts", "mts", "3gp", "asf", "divx", "vob",
    "mp3", "flac", "ogg", "opus", "m4a", "wav",
];

pub fn is_media_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|e| MEDIA_EXTENSIONS.contains(&e.as_str()))
}

#[derive(Debug, Default, Clone)]
pub struct Playlist {
    items: Vec<Track>,
    current: usize,
}

impl Playlist {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> &[Track] {
        &self.items
    }

    pub fn current(&self) -> Option<&Track> {
        self.items.get(self.current)
    }

    pub fn current_index(&self) -> usize {
        self.current
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.current().map(|t| t.path.as_path())
    }

    pub fn set_current_path(&mut self, path: &Path) -> bool {
        if let Some(i) = self.items.iter().position(|t| t.path == path) {
            self.current = i;
            true
        } else {
            false
        }
    }

    /// Appends a track unless it is already in the list; returns its index.
    pub fn append(&mut self, path: &Path) -> usize {
        if let Some(i) = self.items.iter().position(|t| t.path == path) {
            self.current = i;
            return i;
        }
        self.items.push(Track::from_path(path));
        self.items.len() - 1
    }

    pub fn append_many(&mut self, paths: &[PathBuf]) {
        for p in paths {
            self.append(p);
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.current = 0;
    }

    pub fn jump(&mut self, index: usize) -> Option<&Track> {
        if index < self.items.len() {
            self.current = index;
            self.current()
        } else {
            None
        }
    }

    pub fn next(&mut self) -> Option<&Track> {
        if self.current + 1 < self.items.len() {
            self.current += 1;
            self.current()
        } else {
            None
        }
    }

    pub fn prev(&mut self) -> Option<&Track> {
        if self.current > 0 {
            self.current -= 1;
            self.current()
        } else {
            None
        }
    }

    pub fn has_next(&self) -> bool {
        self.current + 1 < self.items.len()
    }

    pub fn has_prev(&self) -> bool {
        self.current > 0
    }

    /// Scans the directory of `file` and fills the playlist with all media
    /// files it contains (sorted by name), jumping to `file`. Clapper-style
    /// "browse directory" behaviour.
    pub fn open_file_with_directory(&mut self, file: &Path) {
        let dir = file.parent().unwrap_or_else(|| Path::new("."));
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| is_media_file(p))
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

        if files.is_empty() || !files.iter().any(|p| p == file) {
            // Directory unreadable or file hidden from scan: play just the file.
            self.clear();
            self.append(file);
            return;
        }
        self.clear();
        self.append_many(&files);
        self.set_current_path(file);
    }

    pub fn set_duration_for(&mut self, path: &Path, duration: f64) {
        if let Some(t) = self.items.iter_mut().find(|t| t.path == path) {
            t.duration = Some(duration);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_dedups_and_sets_current() {
        let mut pl = Playlist::default();
        assert_eq!(pl.append(Path::new("/a.mp4")), 0);
        assert_eq!(pl.append(Path::new("/b.mp4")), 1);
        assert_eq!(pl.append(Path::new("/a.mp4")), 0);
        assert_eq!(pl.current_index(), 0);
        assert_eq!(pl.len(), 2);
    }

    #[test]
    fn next_prev_bounds() {
        let mut pl = Playlist::default();
        for p in ["/a.mp4", "/b.mp4", "/c.mp4"] {
            pl.append(Path::new(p));
        }
        assert!(pl.next().is_some());
        assert!(pl.next().is_some());
        assert!(pl.next().is_none());
        assert!(pl.has_next() == false);
        assert!(pl.prev().is_some());
        assert!(pl.has_prev());
    }
}
