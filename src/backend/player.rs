//! Thin wrapper over libmpv2: playback commands + event thread (adapted from Loafer19/vivi).

use libmpv2::events::{Event, EventContext, PropertyData};
use libmpv2::{Format, Mpv};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::thread;

pub const SHUFFLE_PROP: &str = "user-data/lvideos/shuffle";

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    TimePos(f64),
    Duration(f64),
    Pause(bool),
    Volume(f64),
    Mute(bool),
    Speed(f64),
    Title(String),
    TrackCount(i64),
    FileLoaded,
    ListsChanged,
    AbLoop,
    LoopShuffle,
    EndFile(bool),
    StartFile,
    PlaybackRestart,
    Buffering(bool),
    Log(String, String),
}

pub static AUTOPLAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[derive(Clone)]
pub struct Player {
    pub mpv: Arc<Mpv>,
}

impl Player {
    pub fn clone_arc(&self) -> Self {
        self.clone()
    }
    pub fn new(
        wakeup: impl Fn() + Send + 'static,
    ) -> Result<(Self, Receiver<PlayerEvent>), libmpv2::Error> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_property("vo", "libmpv")?;
            init.set_property("hwdec", "auto-safe")?;
            init.set_property("profile", "high-quality")?;
            init.set_property("tone-mapping", "spline")?;
            init.set_property("video-sync", "display-resample")?;
            init.set_property("demuxer-max-bytes", "48MiB")?;
            init.set_property("demuxer-max-back-bytes", "16MiB")?;
            init.set_property("audio-fallback-to-null", "yes")?;
            init.set_property("keep-open", "yes")?;
            init.set_property("idle", "yes")?;
            init.set_property("input-default-bindings", "no")?;
            init.set_property("volume-max", 150i64)?;
            init.set_property("sub-auto", "fuzzy")?;
            for o in [
                "load-stats-overlay",
                "load-console",
                "load-select",
                "load-positioning",
                "load-commands",
                "load-auto-profiles",
            ] {
                init.set_property(o, "no")?;
            }
            let wl = crate::backend::store::watch_later_dir();
            let _ = std::fs::create_dir_all(&wl);
            init.set_property("watch-later-dir", wl.to_string_lossy().as_ref())?;
            init.set_property("resume-playback", "yes")?;
            init.set_property(
                "watch-later-options",
                "start,aid,sid,sub-delay,audio-delay,volume,speed",
            )?;
            if std::env::var_os("LVIDEOS_MPV_DEBUG").is_some() {
                init.set_property("terminal", "yes")?;
                init.set_property("msg-level", "all=v")?;
            }
            Ok(())
        })?;
        let mpv = Arc::new(mpv);
        let (tx, rx) = channel();

        let mut ev = EventContext::new(mpv.ctx);
        ev.disable_deprecated_events()?;
        unsafe {
            libmpv2_sys::mpv_request_log_messages(mpv.ctx.as_ptr(), c"warn".as_ptr());
        }
        ev.observe_property("time-pos", Format::Double, 1)?;
        ev.observe_property("duration", Format::Double, 2)?;
        ev.observe_property("pause", Format::Flag, 3)?;
        ev.observe_property("volume", Format::Double, 4)?;
        ev.observe_property("mute", Format::Flag, 5)?;
        ev.observe_property("speed", Format::Double, 6)?;
        ev.observe_property("media-title", Format::String, 7)?;
        ev.observe_property("track-list/count", Format::Int64, 8)?;
        ev.observe_property("paused-for-cache", Format::Flag, 9)?;
        for (i, p) in [
            "aid",
            "sid",
            "chapter-list/count",
            "audio-device",
            "audio-device-list",
            "playlist-count",
            "playlist-pos",
            "ab-loop-a",
            "ab-loop-b",
            "loop-file",
            "loop-playlist",
            SHUFFLE_PROP,
        ]
        .iter()
        .enumerate()
        {
            ev.observe_property(p, Format::String, 20 + i as u64)?;
        }

        let keep_alive = mpv.clone();
        thread::Builder::new()
            .name("mpv-events".into())
            .spawn(move || {
                let _mpv = keep_alive;
                loop {
                    let msg = match ev.wait_event(1.0) {
                        Some(Ok(Event::Shutdown)) => break,
                        Some(Ok(Event::FileLoaded)) => Some(PlayerEvent::FileLoaded),
                        Some(Ok(Event::EndFile(r))) => Some(PlayerEvent::EndFile(
                            r == libmpv2::mpv_end_file_reason::Error,
                        )),
                        Some(Ok(Event::StartFile)) => Some(PlayerEvent::StartFile),
                        Some(Ok(Event::PlaybackRestart)) => Some(PlayerEvent::PlaybackRestart),
                        Some(Ok(Event::LogMessage { prefix, text, .. })) => Some(PlayerEvent::Log(
                            prefix.to_string(),
                            text.trim_end().to_string(),
                        )),
                        Some(Ok(Event::PropertyChange { name, change, .. })) => {
                            match (name, change) {
                                ("time-pos", PropertyData::Double(v)) => {
                                    Some(PlayerEvent::TimePos(v))
                                }
                                ("duration", PropertyData::Double(v)) => {
                                    Some(PlayerEvent::Duration(v))
                                }
                                ("pause", PropertyData::Flag(v)) => Some(PlayerEvent::Pause(v)),
                                ("volume", PropertyData::Double(v)) => Some(PlayerEvent::Volume(v)),
                                ("mute", PropertyData::Flag(v)) => Some(PlayerEvent::Mute(v)),
                                ("speed", PropertyData::Double(v)) => Some(PlayerEvent::Speed(v)),
                                ("paused-for-cache", PropertyData::Flag(v)) => {
                                    Some(PlayerEvent::Buffering(v))
                                }
                                ("media-title", PropertyData::Str(v)) => {
                                    Some(PlayerEvent::Title(v.to_owned()))
                                }
                                ("track-list/count", PropertyData::Int64(v)) => {
                                    Some(PlayerEvent::TrackCount(v))
                                }
                                (
                                    "aid" | "sid" | "chapter-list/count" | "audio-device"
                                    | "audio-device-list" | "playlist-count" | "playlist-pos",
                                    _,
                                ) => Some(PlayerEvent::ListsChanged),
                                ("ab-loop-a" | "ab-loop-b", _) => Some(PlayerEvent::AbLoop),
                                ("loop-file" | "loop-playlist" | SHUFFLE_PROP, _) => {
                                    Some(PlayerEvent::LoopShuffle)
                                }
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if let Some(m) = msg {
                        if tx.send(m).is_err() {
                            break;
                        }
                        wakeup();
                    }
                }
            })
            .expect("spawn mpv event thread");

        Ok((Self { mpv }, rx))
    }

    pub fn shutdown(&self, max: std::time::Duration) {
        let _ = self.mpv.command("quit", &[]);
        let t0 = std::time::Instant::now();
        #[cfg(target_os = "linux")]
        {
            while t0.elapsed() < max && !children().is_empty() {
                thread::sleep(std::time::Duration::from_millis(50));
            }
            for (sig, wait) in [(libc::SIGTERM, 1000), (libc::SIGKILL, 250)] {
                let left = descendants();
                if left.is_empty() {
                    break;
                }
                for p in left {
                    unsafe { libc::kill(p, sig) };
                }
                let t1 = std::time::Instant::now();
                while t1.elapsed() < std::time::Duration::from_millis(wait)
                    && !children().is_empty()
                {
                    thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        thread::sleep(
            max.min(std::time::Duration::from_millis(300))
                .saturating_sub(t0.elapsed()),
        );
    }

    pub fn save_position(&self) {
        if self.get("path").is_some() {
            if let Err(e) = self.mpv.command("write-watch-later-config", &[]) {
                eprintln!("lvideos: save position: {e:?}");
            }
        }
    }

    pub fn open(&self, path: &str) {
        self.save_position();
        let (mpv, path) = (self.mpv.clone(), path.to_string());
        crate::backend::render::when_ready(move || {
            if let Err(e) = mpv.command("loadfile", &[&quote(&path)]) {
                eprintln!("lvideos: open {path}: {e:?}");
            }
            let play = AUTOPLAY.load(std::sync::atomic::Ordering::Relaxed);
            let _ = mpv.set_property("pause", !play);
        });
    }

    pub fn enqueue(&self, path: &str) {
        let (mpv, path) = (self.mpv.clone(), path.to_string());
        crate::backend::render::when_ready(move || {
            if let Err(e) = mpv.command("loadfile", &[&quote(&path), "append-play"]) {
                eprintln!("lvideos: enqueue {path}: {e:?}");
            }
        });
    }

    pub fn toggle_pause(&self) {
        let _ = self.mpv.command("cycle", &["pause"]);
    }

    pub fn seek_abs(&self, secs: f64) {
        let _ = self
            .mpv
            .command("seek", &[&format!("{secs:.3}"), "absolute"]);
    }

    pub fn seek_rel(&self, secs: f64) {
        let _ = self
            .mpv
            .command("seek", &[&format!("{secs:.3}"), "relative"]);
    }

    pub fn set_volume(&self, v: f64) {
        let _ = self.mpv.set_property("volume", v.clamp(0.0, 150.0));
    }

    pub fn add_volume(&self, d: f64) {
        let _ = self.mpv.command("add", &["volume", &format!("{d}")]);
    }

    pub fn toggle_mute(&self) {
        let _ = self.mpv.command("cycle", &["mute"]);
    }

    pub fn set_speed(&self, speed: f64) {
        let _ = self.mpv.set_property("speed", speed.clamp(0.25, 4.0));
    }

    pub fn playlist_step(&self, next: bool) {
        let _ = self.mpv.command(
            if next {
                "playlist-next"
            } else {
                "playlist-prev"
            },
            &[],
        );
    }

    pub fn set(&self, name: &str, value: &str) {
        if let Err(e) = self.mpv.set_property(name, value) {
            eprintln!("lvideos: set {name}={value}: {e:?}");
        }
    }

    pub fn set_f64(&self, name: &str, value: f64) {
        if let Err(e) = self.mpv.set_property(name, value) {
            eprintln!("lvideos: set {name}={value}: {e:?}");
        }
    }

    pub fn set_i64(&self, name: &str, value: i64) {
        if let Err(e) = self.mpv.set_property(name, value) {
            eprintln!("lvideos: set {name}={value}: {e:?}");
        }
    }

    pub fn get(&self, name: &str) -> Option<String> {
        self.mpv.get_property::<String>(name).ok()
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        self.mpv.get_property::<f64>(name).ok()
    }

    pub fn get_i64(&self, name: &str) -> Option<i64> {
        self.mpv.get_property::<i64>(name).ok()
    }

    pub fn run(&self, cmd: &str) {
        if loads_media(cmd.split_whitespace().next().unwrap_or("")) {
            let (mpv, cmd) = (self.mpv.clone(), cmd.to_string());
            crate::backend::render::when_ready(move || {
                if let Err(e) = mpv.command(&cmd, &[]) {
                    eprintln!("lvideos: command {cmd}: {e:?}");
                }
            });
            return;
        }
        if let Err(e) = self.mpv.command(cmd, &[]) {
            eprintln!("lvideos: command {cmd}: {e:?}");
        }
    }

    pub fn cmd(&self, name: &str, args: &[&str]) {
        let q: Vec<String> = args.iter().map(|a| quote(a)).collect();
        if loads_media(name) {
            let (mpv, name) = (self.mpv.clone(), name.to_string());
            crate::backend::render::when_ready(move || {
                let q: Vec<&str> = q.iter().map(String::as_str).collect();
                if let Err(e) = mpv.command(&name, &q) {
                    eprintln!("lvideos: command {name}: {e:?}");
                }
            });
            return;
        }
        let q: Vec<&str> = q.iter().map(String::as_str).collect();
        if let Err(e) = self.mpv.command(name, &q) {
            eprintln!("lvideos: command {name}: {e:?}");
        }
    }

    /// Tracks of a type ("audio" | "sub" | "video"): (id, label, selected).
    pub fn tracks(&self, kind: &str) -> Vec<(i64, String, bool)> {
        let n: i64 = self.mpv.get_property("track-list/count").unwrap_or(0);
        (0..n)
            .filter_map(|i| {
                let g = |f: &str| self.get(&format!("track-list/{i}/{f}"));
                if g("type")? != kind {
                    return None;
                }
                let id: i64 = self.mpv.get_property(&format!("track-list/{i}/id")).ok()?;
                let mut label = g("title").unwrap_or_default();
                if let Some(lang) = g("lang") {
                    label = if label.is_empty() {
                        lang
                    } else {
                        format!("{label} ({lang})")
                    };
                }
                if label.is_empty() {
                    label = format!("Track {id}");
                }
                if g("external").as_deref() == Some("yes") {
                    label.push_str(" · external");
                }
                Some((id, label, g("selected").as_deref() == Some("yes")))
            })
            .collect()
    }

    /// Audio output devices: (name, description).
    pub fn audio_devices(&self) -> Vec<(String, String)> {
        let n: i64 = self
            .mpv
            .get_property("audio-device-list/count")
            .unwrap_or(0);
        (0..n)
            .filter_map(|i| {
                let name = self.get(&format!("audio-device-list/{i}/name"))?;
                let desc = self
                    .get(&format!("audio-device-list/{i}/description"))
                    .unwrap_or_else(|| name.clone());
                Some((name, desc))
            })
            .collect()
    }

    /// Chapters: (title, start seconds).
    pub fn chapters(&self) -> Vec<(String, f64)> {
        let n: i64 = self.mpv.get_property("chapter-list/count").unwrap_or(0);
        (0..n)
            .map(|i| {
                let t: f64 = self
                    .mpv
                    .get_property(&format!("chapter-list/{i}/time"))
                    .unwrap_or(0.0);
                let title = self
                    .get(&format!("chapter-list/{i}/title"))
                    .unwrap_or_else(|| format!("Chapter {}", i + 1));
                (title, t)
            })
            .collect()
    }

    /// Queue entries: (filename, is_current).
    pub fn queue(&self) -> Vec<(String, bool)> {
        let n: i64 = self.mpv.get_property("playlist/count").unwrap_or(0);
        (0..n)
            .filter_map(|i| {
                let f = self.get(&format!("playlist/{i}/filename"))?;
                let cur = self.get(&format!("playlist/{i}/current")).as_deref() == Some("yes");
                Some((f, cur))
            })
            .collect()
    }

    pub fn play_index(&self, i: i32) {
        self.save_position();
        let _ = self.mpv.command("playlist-play-index", &[&i.to_string()]);
        let _ = self.mpv.set_property("pause", false);
    }

    pub fn remove_index(&self, i: i32) {
        let _ = self.mpv.command("playlist-remove", &[&i.to_string()]);
    }

    pub fn move_index(&self, from: i32, delta: i32) {
        let n: i64 = self.mpv.get_property("playlist/count").unwrap_or(0);
        let to = from + delta;
        if to < 0 || to as i64 >= n {
            return;
        }
        let target = if delta > 0 { to + 1 } else { to };
        let _ = self
            .mpv
            .command("playlist-move", &[&from.to_string(), &target.to_string()]);
    }

    pub fn clear_queue(&self) {
        let _ = self.mpv.command("playlist-clear", &[]);
    }

    /// Compact media badge for the top HUD, e.g. "1080p · HEVC · 60 fps".
    pub fn media_badge(&self) -> String {
        let mut parts = Vec::new();
        if let (Some(w), Some(h)) = (self.get_i64("width"), self.get_i64("height")) {
            if w > 0 && h > 0 {
                let res = if h >= 2100 {
                    "4K".to_string()
                } else if h >= 1400 {
                    "1440p".to_string()
                } else {
                    format!("{h}p")
                };
                parts.push(res);
            }
        }
        if let Some(codec) = self.get("video-codec") {
            let short = codec
                .split([' ', '('])
                .next()
                .unwrap_or(&codec)
                .to_ascii_uppercase();
            if !short.is_empty() {
                parts.push(short);
            }
        }
        if let Some(fps) = self.get_f64("container-fps").filter(|f| *f > 1.0 && *f < 500.0) {
            if (fps.round() - fps).abs() < 0.1 {
                parts.push(format!("{} fps", fps.round() as i64));
            } else {
                parts.push(format!("{fps:.2} fps"));
            }
        }
        parts.join(" · ")
    }
}

fn quote(path: &str) -> String {
    format!(
        "\"{}\"",
        path.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

#[cfg(target_os = "linux")]
fn children_of(path: &std::path::Path) -> Vec<i32> {
    std::fs::read_dir(path.join("task"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|t| std::fs::read_to_string(t.path().join("children")).ok())
        .flat_map(|c| {
            c.split_whitespace()
                .filter_map(|p| p.parse().ok())
                .collect::<Vec<i32>>()
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn children() -> Vec<i32> {
    children_of(std::path::Path::new("/proc/self"))
}

#[cfg(target_os = "linux")]
fn descendants() -> Vec<i32> {
    let mut out = Vec::new();
    let mut todo = children();
    while let Some(p) = todo.pop() {
        if out.contains(&p) {
            continue;
        }
        todo.extend(children_of(std::path::Path::new(&format!("/proc/{p}"))));
        out.push(p);
    }
    out.reverse();
    out
}

fn loads_media(name: &str) -> bool {
    matches!(
        name,
        "loadfile" | "loadlist" | "playlist-play-index" | "playlist-next" | "playlist-prev"
    )
}
