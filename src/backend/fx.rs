//! Audio/video effects: 10-band equalizer with presets + video picture adjustments
//! (adapted from Loafer19/vivi).

use crate::backend::player::Player;
use crate::backend::store;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const BANDS: [u32; 10] = [60, 170, 310, 600, 1000, 3000, 6000, 12000, 14000, 16000];

pub const PRESETS: &[(&str, [f32; 11])] = &[
    ("Flat", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Cinema", [1.0, 4.0, 3.0, 1.0, 0.0, -1.0, 1.0, 2.0, 3.0, 2.0, 1.0]),
    ("Bass", [0.0, 6.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Vocal", [0.0, -2.0, -1.0, 1.0, 3.0, 4.0, 3.0, 2.0, 0.0, -1.0, -1.0]),
    ("Night", [0.0, -5.0, -3.0, -1.0, 1.0, 2.0, 2.0, 1.0, 0.0, -1.0, -1.0]),
    ("Rock", [-2.0, 5.0, 3.0, -2.0, -3.0, -1.0, 2.0, 5.0, 6.0, 6.0, 6.0]),
    ("Pop", [-1.0, -1.5, 3.0, 5.0, 5.5, 3.5, 0.0, -1.5, -1.5, -1.0, -1.0]),
    ("Classical", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -4.0, -4.0, -4.0, -5.0]),
    ("Headphones", [-2.0, 3.0, 7.0, 3.5, -2.0, -1.5, 1.0, 3.0, 6.0, 8.0, 9.0]),
];

pub const ASPECT_RATIOS: &[(&str, &str)] = &[
    ("Auto", "-1"),
    ("16:9", "16:9"),
    ("21:9", "21:9"),
    ("4:3", "4:3"),
    ("16:10", "16:10"),
    ("1:1", "1:1"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FxState {
    // Video picture (-100..=100, default 0)
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub gamma: f32,
    pub hue: f32,
    pub sharpen: f32, // 0.0..=2.0
    pub deband: bool,
    pub aspect_index: usize,

    // Audio 10-band EQ
    pub eq_enabled: bool,
    pub eq_preset: String,
    pub eq_preamp: f32, // -12..=12 dB
    pub eq_bands: [f32; 10],
}

impl Default for FxState {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            gamma: 0.0,
            hue: 0.0,
            sharpen: 0.0,
            deband: false,
            aspect_index: 0,
            eq_enabled: false,
            eq_preset: "Flat".into(),
            eq_preamp: 0.0,
            eq_bands: [0.0; 10],
        }
    }
}

fn fx_file() -> PathBuf {
    store::config_dir().join("fx.toml")
}

impl FxState {
    pub fn load() -> Self {
        std::fs::read_to_string(fx_file())
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(s) = toml::to_string_pretty(self) {
            let _ = store::write_atomic(&fx_file(), &s);
        }
    }

    pub fn reset_video(&mut self) {
        self.brightness = 0.0;
        self.contrast = 0.0;
        self.saturation = 0.0;
        self.gamma = 0.0;
        self.hue = 0.0;
        self.sharpen = 0.0;
        self.deband = false;
        self.aspect_index = 0;
    }

    pub fn reset_audio(&mut self) {
        self.eq_enabled = false;
        self.eq_preset = "Flat".into();
        self.eq_preamp = 0.0;
        self.eq_bands = [0.0; 10];
    }

    pub fn apply_preset(&mut self, name: &str) {
        if let Some((_, vals)) = PRESETS.iter().find(|(n, _)| *n == name) {
            self.eq_preset = name.to_string();
            self.eq_preamp = vals[0];
            self.eq_bands.copy_from_slice(&vals[1..]);
            self.eq_enabled = name != "Flat";
        }
    }

    pub fn apply_video(&self, p: &Player) {
        p.set_i64("brightness", self.brightness.round() as i64);
        p.set_i64("contrast", self.contrast.round() as i64);
        p.set_i64("saturation", self.saturation.round() as i64);
        p.set_i64("gamma", self.gamma.round() as i64);
        p.set_i64("hue", self.hue.round() as i64);
        p.set("deband", if self.deband { "yes" } else { "no" });

        let aspect = ASPECT_RATIOS
            .get(self.aspect_index)
            .map(|(_, v)| *v)
            .unwrap_or("-1");
        p.set("video-aspect-override", aspect);

        if self.sharpen > 0.05 {
            let amt = self.sharpen.clamp(0.0, 2.0);
            let spec = format!("@lvideos-sharpen:lavfi=[unsharp=5:5:{amt:.2}:5:5:0.0]");
            p.cmd("vf", &["add", &spec]);
        } else {
            p.cmd("vf", &["remove", "@lvideos-sharpen"]);
        }
    }

    pub fn apply_audio(&self, p: &Player) {
        if !self.eq_enabled {
            p.cmd("af", &["remove", "@lvideos-eq"]);
            return;
        }
        let mut chain = Vec::new();
        if self.eq_preamp.abs() > 0.05 {
            chain.push(format!("volume={:.1}dB", self.eq_preamp));
        }
        for (freq, gain) in BANDS.iter().zip(self.eq_bands.iter()) {
            if gain.abs() > 0.05 {
                chain.push(format!("equalizer=f={freq}:t=q:w=1.41:g={gain:.1}"));
            }
        }
        if chain.is_empty() {
            p.cmd("af", &["remove", "@lvideos-eq"]);
        } else {
            let spec = format!("@lvideos-eq:lavfi=[{}]", chain.join(","));
            p.cmd("af", &["add", &spec]);
        }
    }

    pub fn apply_all(&self, p: &Player) {
        self.apply_video(p);
        self.apply_audio(p);
    }
}
