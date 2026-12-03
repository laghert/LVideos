//! Parsing of mpv's `track-list` property (JSON string) into typed data.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Audio,
    Video,
    Sub,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct TrackInfo {
    pub id: u64,
    pub kind: TrackKind,
    pub selected: bool,
    pub default_track: bool,
    pub title: Option<String>,
    pub lang: Option<String>,
    /// Extra details, e.g. `1920x1080` or `44.1 kHz`.
    pub detail: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawTrack {
    id: u64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    selected: bool,
    #[serde(rename = "default", default)]
    default_track: bool,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    codec: Option<String>,
    #[serde(default)]
    demux_w: Option<u64>,
    #[serde(default)]
    demux_h: Option<u64>,
    #[serde(default)]
    demux_samplerate: Option<u64>,
}

/// Parses the JSON returned by `mpv_get_property_string("track-list")`.
pub fn parse_track_list(json: &str) -> Vec<TrackInfo> {
    let raw: Vec<RawTrack> = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    raw.into_iter()
        .map(|t| TrackInfo {
            id: t.id,
            kind: match t.kind.as_str() {
                "audio" => TrackKind::Audio,
                "video" => TrackKind::Video,
                "sub" => TrackKind::Sub,
                _ => TrackKind::Unknown,
            },
            selected: t.selected,
            default_track: t.default_track,
            title: t.title,
            lang: t.lang,
            detail: match t.kind.as_str() {
                "video" => {
                    if let (Some(w), Some(h)) = (t.demux_w, t.demux_h) {
                        Some(format!("{w}×{h}"))
                    } else {
                        None
                    }
                }
                "audio" => {
                    if let Some(sr) = t.demux_samplerate {
                        Some(format!("{sr} Hz"))
                    } else {
                        None
                    }
                }
                _ => None,
            },
        })
        .collect()
}

impl TrackInfo {
    /// Label for the track selector popovers, e.g. `#1 · English`.
    pub fn label(&self) -> String {
        let mut label = format!("#{}", self.id);
        let mut parts: Vec<&str> = Vec::new();
        if let Some(lang) = &self.lang {
            parts.push(lang);
        }
        if let Some(title) = &self.title {
            parts.push(title);
        }
        if let Some(detail) = &self.detail {
            parts.push(detail);
        }
        if !parts.is_empty() {
            label.push_str("  ·  ");
            label.push_str(&parts.join(" — "));
        }
        if self.default_track {
            label.push_str("  (default)");
        }
        label
    }
}
