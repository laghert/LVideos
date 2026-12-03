//! MPRIS D-Bus bridge (`org.mpris.MediaPlayer2.LVideos`).
//!
//! A dedicated thread runs a zbus server; the GTK UI pushes [`Snapshot`]
//! updates and receives commands through an unbounded tokio channel drained
//! on the GTK main context.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use std::time::Instant;
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, Str, Variant};
use zbus::{connection, interface};

pub const BUS_NAME: &str = "org.mpris.MediaPlayer2.LVideos";
pub const PATH: &str = "/org/mpris/MediaPlayer2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Playing,
    Paused,
    Stopped,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Playing => "Playing",
            Status::Paused => "Paused",
            Status::Stopped => "Stopped",
        }
    }
}

/// Read-only state snapshot the UI publishes to the MPRIS thread.
#[derive(Clone)]
pub struct Snapshot {
    pub title: String,
    pub url: Option<String>,
    pub status: Status,
    /// Playback position at `stamp`.
    pub pos: f64,
    pub stamp: Instant,
    pub duration: Option<f64>,
    pub rate: f64,
    pub volume: f64,
    pub has_track: bool,
    pub can_next: bool,
    pub can_prev: bool,
    pub fullscreen: bool,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            title: String::new(),
            url: None,
            status: Status::Stopped,
            pos: 0.0,
            stamp: Instant::now(),
            duration: None,
            rate: 1.0,
            volume: 1.0,
            has_track: false,
            can_next: false,
            can_prev: false,
            fullscreen: false,
        }
    }
}

impl Snapshot {
    fn live_position(&self) -> f64 {
        match self.status {
            Status::Playing => self.pos + self.stamp.elapsed().as_secs_f64() * self.rate,
            _ => self.pos,
        }
    }
}

/// Commands from MPRIS clients back into the GTK UI.
#[derive(Debug, Clone)]
pub enum MprisCommand {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    /// Relative seek in seconds.
    Seek(f64),
    /// Absolute position in seconds.
    SetPosition(f64),
    OpenUri(String),
    SetRate(f64),
    SetVolume(f64),
    Raise,
    Quit,
    SetFullscreen(bool),
}

/// What changed since the last push — `seeked_to` triggers the `Seeked` signal.
#[derive(Clone)]
pub struct Update {
    pub snapshot: Snapshot,
    pub seeked_to: Option<f64>,
}

struct Shared {
    state: Mutex<Snapshot>,
    cmd: tokio::sync::mpsc::UnboundedSender<MprisCommand>,
}

fn send_cmd(shared: &Shared, cmd: MprisCommand) {
    let _ = shared.cmd.send(cmd);
}

// ---------------------------------------------------------------------------
// org.mpris.MediaPlayer2 (root)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct RootIface(Arc<Shared>);

impl RootIface {
    fn shared(&self) -> &Shared {
        &self.0
    }
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl RootIface {
    fn can_quit(&self) -> bool {
        true
    }
    fn can_raise(&self) -> bool {
        true
    }
    fn has_track_list(&self) -> bool {
        false
    }
    fn identity(&self) -> String {
        "LVideos".to_string()
    }
    fn desktop_entry(&self) -> String {
        "dev.crystalde.LVideos".to_string()
    }
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["file".to_string()]
    }
    fn supported_mime_types(&self) -> Vec<String> {
        [
            "video/mp4", "video/x-matroska", "video/webm", "video/x-msvideo",
            "video/quicktime", "video/mpeg", "video/ogg", "video/mp2t",
            "audio/mpeg", "audio/flac", "audio/ogg", "audio/x-wav",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    fn raise(&self) {
        send_cmd(self.shared(), MprisCommand::Raise);
    }

    fn quit(&self) {
        send_cmd(self.shared(), MprisCommand::Quit);
    }

    // Fullscreen property (get + set)
    #[zbus(property)]
    fn fullscreen(&self) -> bool {
        self.shared().state.lock().unwrap().fullscreen
    }

    #[zbus(property)]
    fn set_fullscreen(&self, fullscreen: bool) {
        send_cmd(self.shared(), MprisCommand::SetFullscreen(fullscreen));
    }

    #[zbus(property)]
    fn can_set_fullscreen(&self) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------
// org.mpris.MediaPlayer2.Player
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct PlayerIface(Arc<Shared>);

impl PlayerIface {
    fn shared(&self) -> &Shared {
        &self.0
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl PlayerIface {
    fn next(&self) {
        send_cmd(self.shared(), MprisCommand::Next);
    }

    fn previous(&self) {
        send_cmd(self.shared(), MprisCommand::Prev);
    }

    fn pause(&self) {
        send_cmd(self.shared(), MprisCommand::Pause);
    }

    fn play_pause(&self) {
        send_cmd(self.shared(), MprisCommand::PlayPause);
    }

    fn stop(&self) {
        send_cmd(self.shared(), MprisCommand::Stop);
    }

    fn play(&self) {
        send_cmd(self.shared(), MprisCommand::Play);
    }

    fn seek(&self, offset_us: i64) {
        send_cmd(self.shared(), MprisCommand::Seek(offset_us as f64 / 1_000_000.0));
    }

    fn set_position(&self, _track_id: ObjectPath, position_us: i64) {
        send_cmd(self.shared(), MprisCommand::SetPosition(position_us as f64 / 1_000_000.0));
    }

    fn open_uri(&self, uri: String) {
        send_cmd(self.shared(), MprisCommand::OpenUri(uri));
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.shared().state.lock().unwrap().status.as_str().to_string()
    }

    #[zbus(property)]
    fn loop_status(&self) -> String {
        "None".to_string()
    }

    #[zbus(property)]
    fn set_loop_status(&self, _value: String) {}

    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.shared().state.lock().unwrap().rate
    }

    #[zbus(property)]
    fn set_rate(&self, rate: f64) {
        send_cmd(self.shared(), MprisCommand::SetRate(rate));
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn set_shuffle(&self, _value: bool) {}

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Variant<'static>> {
        let state = self.shared().state.lock().unwrap().clone();
        let mut md: HashMap<String, Variant<'static>> = HashMap::new();
        md.insert(
            "mpris:trackid".into(),
            Variant::ObjectPath(
                ObjectPath::from_static_str("/org/mpris/LVideos/Track/0").unwrap(),
            ),
        );
        if let Some(dur) = state.duration {
            md.insert("mpris:length".into(), Variant::I64((dur * 1_000_000.0) as i64));
        }
        if !state.title.is_empty() {
            md.insert("xesam:title".into(), Variant::Str(Str::from(state.title.clone())));
        }
        if let Some(url) = &state.url {
            md.insert("xesam:url".into(), Variant::Str(Str::from(url.clone())));
        }
        md
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.shared().state.lock().unwrap().volume
    }

    #[zbus(property)]
    fn set_volume(&self, volume: f64) {
        send_cmd(self.shared(), MprisCommand::SetVolume(volume.clamp(0.0, 1.5)));
    }

    /// Position does not emit change signals; clients read it on demand.
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        (self.shared().state.lock().unwrap().live_position() * 1_000_000.0) as i64
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.25
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        2.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.shared().state.lock().unwrap().can_next
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.shared().state.lock().unwrap().can_prev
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
        self.shared().state.lock().unwrap().has_track
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }

    #[zbus(signal)]
    async fn seeked(
        &self,
        #[allow(unused_variables)]
        signal_emitter: &zbus::object_server::SignalEmitter<'_>,
        position_us: i64,
    ) -> zbus::Result<()>;
}

// ---------------------------------------------------------------------------
// Bridge
// ---------------------------------------------------------------------------

pub struct Bridge {
    /// UI → MPRIS updates. Send from the GTK main loop with `try_send`.
    pub update_tx: tokio::sync::mpsc::Sender<Update>,
    /// MPRIS → UI commands, drained on the glib main context.
    pub cmd_rx: tokio::sync::mpsc::UnboundedReceiver<MprisCommand>,
}

pub fn spawn(initial: Snapshot) -> anyhow::Result<Bridge> {
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<MprisCommand>();
    let (update_tx, update_rx) = tokio::sync::mpsc::channel::<Update>(64);

    let shared = Arc::new(Shared {
        state: Mutex::new(initial),
        cmd: cmd_tx,
    });

    std::thread::Builder::new()
        .name("lvideos-mpris".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("lvideos-mpris: runtime: {e}");
                    return;
                }
            };
            if let Err(e) = rt.block_on(run(shared.clone(), update_rx)) {
                eprintln!("lvideos-mpris: {e:#}");
            }
        })
        .expect("spawn mpris thread");

    Ok(Bridge { update_tx, cmd_rx })
}

async fn run(
    shared: Arc<Shared>,
    mut update_rx: tokio::sync::mpsc::Receiver<Update>,
) -> anyhow::Result<()> {
    let conn = connection::Builder::session()
        .name(BUS_NAME)
        .serve_at(PATH, RootIface(shared.clone()))
        .serve_at(PATH, PlayerIface(shared.clone()))
        .build()
        .await?;

    let emitter = SignalEmitter::new(&conn, PATH).unwrap();

    while let Some(update) = update_rx.recv().await {
        {
            let mut state = shared.state.lock().unwrap();
            *state = update.snapshot;
        }
        emit_changed(&conn, &emitter).await;
        if let Some(pos) = update.seeked_to {

            let server = conn.object_server();
            if let Ok(r) = server.interface::<_, PlayerIface>(PATH).await {
                let _ = r.seeked(&emitter, (pos * 1_000_000.0) as i64).await;
            }
        }
    }
    
    Ok(())
}

async fn emit_changed(_conn: &zbus::Connection, emitter: &SignalEmitter<'_>) {
    // Emit property change notifications for everything clients cache.
    let server = _conn.object_server();
    if let Ok(r) = server.interface::<_, RootIface>(PATH).await {
        let iface = r.get().await;
        let _ = iface.fullscreen_changed(emitter).await;
    }
    if let Ok(r) = server.interface::<_, PlayerIface>(PATH).await {
        let iface = r.get().await;
        let _ = iface.playback_status_changed(emitter).await;
        let _ = iface.metadata_changed(emitter).await;
        let _ = iface.rate_changed(emitter).await;
        let _ = iface.volume_changed(emitter).await;
        let _ = iface.can_go_next_changed(emitter).await;
        let _ = iface.can_go_previous_changed(emitter).await;
        let _ = iface.can_seek_changed(emitter).await;
    }
}
