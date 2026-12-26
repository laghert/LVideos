//! MPRIS2 (`org.mpris.MediaPlayer2.LVideos`) on the session bus (adapted from Loafer19/vivi).

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use zbus::interface;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

const PATH: &str = "/org/mpris/MediaPlayer2";
const TRACK: &str = "/dev/crystalde/LVideos/track";
const BUS_NAME: &str = "org.mpris.MediaPlayer2.LVideos";

#[derive(Debug, Clone)]
pub enum Cmd {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Seek(f64),
    SetPosition(f64),
    Volume(f64),
    Open(String),
    Raise,
    Quit,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub playing: bool,
    pub has_media: bool,
    pub title: String,
    pub url: String,
    pub length: f64,
    pub position: f64,
    pub volume: f64,
    pub rate: f64,
    pub can_next: bool,
    pub can_prev: bool,
}

type Shared = Arc<Mutex<State>>;

struct Root {
    tx: Sender<Cmd>,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        let _ = self.tx.send(Cmd::Raise);
    }
    fn quit(&self) {
        let _ = self.tx.send(Cmd::Quit);
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "LVideos"
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "dev.crystalde.LVideos"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        ["file", "http", "https", "rtsp", "rtmp", "udp"]
            .map(String::from)
            .to_vec()
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        [
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "video/x-msvideo",
            "video/quicktime",
            "video/mpeg",
            "video/ogg",
            "video/x-flv",
            "video/mp2t",
        ]
        .map(String::from)
        .to_vec()
    }
}

struct PlayerIface {
    tx: Sender<Cmd>,
    state: Shared,
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl PlayerIface {
    fn play_pause(&self) {
        let _ = self.tx.send(Cmd::PlayPause);
    }
    fn play(&self) {
        let _ = self.tx.send(Cmd::Play);
    }
    fn pause(&self) {
        let _ = self.tx.send(Cmd::Pause);
    }
    fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }
    fn next(&self) {
        let _ = self.tx.send(Cmd::Next);
    }
    fn previous(&self) {
        let _ = self.tx.send(Cmd::Previous);
    }
    fn seek(&self, offset: i64) {
        let _ = self.tx.send(Cmd::Seek(offset as f64 / 1_000_000.0));
    }
    fn set_position(&self, _track: ObjectPath<'_>, position: i64) {
        let _ = self.tx.send(Cmd::SetPosition(position as f64 / 1_000_000.0));
    }
    fn open_uri(&self, uri: &str) {
        let _ = self.tx.send(Cmd::Open(uri.to_string()));
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !s.has_media {
            "Stopped".into()
        } else if s.playing {
            "Playing".into()
        } else {
            "Paused".into()
        }
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        let r = self.state.lock().unwrap_or_else(|e| e.into_inner()).rate;
        if r > 0.0 { r } else { 1.0 }
    }
    #[zbus(property)]
    fn set_rate(&self, _v: f64) {}

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = HashMap::new();
        if !s.has_media {
            return m;
        }
        if let Ok(p) = ObjectPath::try_from(TRACK) {
            if let Ok(v) = Value::ObjectPath(p).try_into() {
                m.insert("mpris:trackid".into(), v);
            }
        }
        if s.length > 0.0 {
            let us = (s.length * 1_000_000.0) as i64;
            if let Ok(v) = Value::I64(us).try_into() {
                m.insert("mpris:length".into(), v);
            }
        }
        if !s.title.is_empty() {
            if let Ok(v) = Value::from(s.title.clone()).try_into() {
                m.insert("xesam:title".into(), v);
            }
        }
        if !s.url.is_empty() {
            if let Ok(v) = Value::from(s.url.clone()).try_into() {
                m.insert("xesam:url".into(), v);
            }
        }
        m
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).volume / 100.0
    }
    #[zbus(property)]
    fn set_volume(&self, v: f64) {
        let _ = self.tx.send(Cmd::Volume((v * 100.0).clamp(0.0, 150.0)));
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        let p = self.state.lock().unwrap_or_else(|e| e.into_inner()).position;
        (p.max(0.0) * 1_000_000.0) as i64
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.25
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        4.0
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).can_next
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).can_prev
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

pub struct Mpris {
    state: Shared,
    signal_tx: Sender<()>,
}

impl Mpris {
    pub fn start(wakeup: impl Fn() + Send + 'static) -> (Self, Receiver<Cmd>) {
        let (tx, rx) = channel();
        let (wake_tx, wake_rx) = channel::<Cmd>();
        let (signal_tx, signal_rx) = channel::<()>();
        let state = Arc::new(Mutex::new(State {
            rate: 1.0,
            volume: 100.0,
            ..Default::default()
        }));

        std::thread::Builder::new()
            .name("mpris-forward".into())
            .spawn(move || {
                while let Ok(cmd) = wake_rx.recv() {
                    if tx.send(cmd).is_err() {
                        break;
                    }
                    wakeup();
                }
            })
            .ok();

        let state_bg = state.clone();
        std::thread::Builder::new()
            .name("mpris-dbus".into())
            .spawn(move || {
                let Ok(conn) = zbus::blocking::connection::Builder::session()
                    .and_then(|b| b.name(BUS_NAME))
                    .and_then(|b| b.serve_at(PATH, Root { tx: wake_tx.clone() }))
                    .and_then(|b| {
                        b.serve_at(
                            PATH,
                            PlayerIface {
                                tx: wake_tx,
                                state: state_bg,
                            },
                        )
                    })
                    .and_then(|b| b.build())
                else {
                    return;
                };

                while signal_rx.recv().is_ok() {
                    // Coalesce bursts of updates into a single signal emission.
                    while signal_rx.try_recv().is_ok() {}
                    let server = conn.object_server();
                    if let Ok(iface) = server.interface::<_, PlayerIface>(PATH) {
                        let emitter = iface.signal_emitter();
                        let _ = zbus::block_on(async {
                            let p = iface.get();
                            let _ = p.playback_status_changed(emitter).await;
                            let _ = p.metadata_changed(emitter).await;
                            let _ = p.can_go_next_changed(emitter).await;
                            let _ = p.can_go_previous_changed(emitter).await;
                        });
                    }
                }
            })
            .ok();

        (Self { state, signal_tx }, rx)
    }

    pub fn update(&self, next: State) {
        let changed = {
            let mut cur = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let changed = cur.playing != next.playing
                || cur.has_media != next.has_media
                || cur.title != next.title
                || cur.url != next.url
                || (cur.length - next.length).abs() > 0.5
                || cur.can_next != next.can_next
                || cur.can_prev != next.can_prev;
            *cur = next;
            changed
        };
        if changed {
            let _ = self.signal_tx.send(());
        }
    }
}
