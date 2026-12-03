//! Safe wrapper around the libmpv client API.

use std::ffi::{CStr, CString};
use std::path::PathBuf;
use tokio::sync::mpsc::UnboundedSender;
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::ffi;

/// Events surfaced from the mpv event thread to the UI.
#[derive(Debug, Clone)]
pub enum PlayerEvent {
    /// Property change events. Values are pre-converted to Rust types.
    TimePos(Option<f64>),
    Duration(Option<f64>),
    Pause(bool),
    MediaTitle(String),
    FileName(String),
    TrackList(String), // raw JSON, parsed by the UI layer
    Volume(f64),
    Speed(f64),
    Idle(bool),
    EofReached(bool),
    FileLoaded,
    EndFile { reason: i32, error: i32 },
    Shutdown,
}

/// A property observed on the mpv instance (MPV_FORMAT_STRING unless noted).
const OBSERVATIONS: &[(&str, bool)] = &[
    // (property, is_flag)
    ("time-pos", false),
    ("duration", false),
    ("pause", true),
    ("media-title", false),
    ("filename", false),
    ("track-list", false),
    ("volume", false),
    ("speed", false),
    ("idle-active", true),
    ("eof-reached", true),
];

pub struct Mpv {
    ptr: *mut ffi::mpv_handle,
}

// The mpv client API is fully thread-safe except for event consumption,
// which happens on exactly one dedicated thread spawned in `spawn_event_thread`.
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

impl Mpv {
    /// Creates an uninitialized mpv instance (options can still be set).
    pub fn create() -> anyhow::Result<Self> {
        let ptr = unsafe { ffi::mpv_create() };
        if ptr.is_null() {
            anyhow::bail!("mpv_create() failed");
        }
        Ok(Self { ptr })
    }

    pub fn raw(&self) -> *mut ffi::mpv_handle {
        self.ptr
    }

    /// Monotonic id used as update-callback user data by render contexts.
    pub fn update_id_counter(&self) -> i64 {
        use std::sync::atomic::{AtomicI64, Ordering};
        static NEXT: AtomicI64 = AtomicI64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// Sets a pre-initialize option, ignoring failures from unknown options.
    pub fn set_option_string(&self, name: &str, value: &str) {
        let name = CString::new(name).unwrap();
        let value = CString::new(value).unwrap();
        unsafe {
            ffi::mpv_set_option_string(self.ptr, name.as_ptr(), value.as_ptr());
        }
    }

    pub fn initialize(&self) -> anyhow::Result<()> {
        let err = unsafe { ffi::mpv_initialize(self.ptr) };
        if err < 0 {
            anyhow::bail!("mpv_initialize: {}", ffi::error_string(err));
        }
        Ok(())
    }

    pub fn command(&self, args: &[&str]) -> anyhow::Result<()> {
        let cargs: Vec<CString> = args.iter().map(|s| CString::new(*s).unwrap()).collect();
        let mut ptrs: Vec<*const std::ffi::c_char> = cargs.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let err = unsafe { ffi::mpv_command(self.ptr, ptrs.as_ptr()) };
        if err < 0 {
            anyhow::bail!("mpv_command {:?}: {}", args, ffi::error_string(err));
        }
        Ok(())
    }

    pub fn get_property_string(&self, name: &str) -> Option<String> {
        let cname = CString::new(name).unwrap();
        unsafe {
            let raw = ffi::mpv_get_property_string(self.ptr, cname.as_ptr());
            if raw.is_null() {
                return None;
            }
            let s = CStr::from_ptr(raw).to_string_lossy().into_owned();
            ffi::mpv_free(raw as *mut _);
            Some(s)
        }
    }

    pub fn get_property_f64(&self, name: &str) -> Option<f64> {
        self.get_property_string(name)
            .and_then(|s| s.trim().parse().ok())
    }

    pub fn get_property_bool(&self, name: &str) -> Option<bool> {
        self.get_property_string(name).map(|s| s == "yes" || s == "true")
    }

    pub fn set_property_string(&self, name: &str, value: &str) -> anyhow::Result<()> {
        let cname = CString::new(name).unwrap();
        let cvalue = CString::new(value).unwrap();
        let err = unsafe { ffi::mpv_set_property_string(self.ptr, cname.as_ptr(), cvalue.as_ptr()) };
        if err < 0 {
            anyhow::bail!("mpv_set_property_string {name}: {}", ffi::error_string(err));
        }
        Ok(())
    }

    pub fn set_property_f64(&self, name: &str, value: f64) -> anyhow::Result<()> {
        self.set_property_string(name, &format!("{value}"))
    }

    pub fn set_property_bool(&self, name: &str, value: bool) -> anyhow::Result<()> {
        self.set_property_string(name, if value { "yes" } else { "no" })
    }

    /// Starts the dedicated event consumption thread and observes our properties.
    pub fn spawn_event_thread(self: &Arc<Self>, tx: UnboundedSender<PlayerEvent>) -> JoinHandle<()> {
        for (name, is_flag) in OBSERVATIONS {
            let name_c = CString::new(*name).unwrap();
            let fmt = if *is_flag { ffi::MPV_FORMAT_FLAG } else { ffi::MPV_FORMAT_STRING };
            unsafe {
                ffi::mpv_observe_property(self.ptr, 0, name_c.as_ptr(), fmt);
            }
        }
        unsafe {
            ffi::mpv_request_log_messages(self.ptr, b"error\0".as_ptr() as *const _);
        }

        let ptr = SendPtr(self.ptr);
        let handle = self.clone();
        std::thread::Builder::new()
            .name("lvideos-mpv-events".into())
            .spawn(move || {
                let p = ptr;
                event_loop(p.0, handle, tx)
            })
            .expect("spawn mpv event thread")
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { ffi::mpv_terminate_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

/// Raw mpv pointer crossing a thread boundary (the API is thread-safe by design).
struct SendPtr(*mut std::ffi::c_void);
unsafe impl Send for SendPtr {}

fn event_loop(ptr: *mut ffi::mpv_handle, _handle: Arc<Mpv>, tx: UnboundedSender<PlayerEvent>) {
    // mpv is destroyed from the main thread's Mpv::drop; once that happens
    // wait_event returns MPV_EVENT_SHUTDOWN / NONE and we exit.
    loop {
        let ev = unsafe { ffi::mpv_wait_event(ptr, 0.5) };
        if ev.is_null() {
            break;
        }
        unsafe {
            let raw = &*ev;
            match raw.event_id {
                ffi::MPV_EVENT_NONE => {
                    // Keep looping; timeout tick.
                }
                ffi::MPV_EVENT_SHUTDOWN => {
                    let _ = tx.send(PlayerEvent::Shutdown);
                    break;
                }
                ffi::MPV_EVENT_PROPERTY_CHANGE => {
                    let prop = raw.data as *const ffi::mpv_event_property;
                    if prop.is_null() {
                        continue;
                    }
                    let name = CStr::from_ptr((*prop).name).to_string_lossy().into_owned();
                    let value = property_value((*prop).format, (*prop).data);
                    send_property(&tx, &name, value);
                }
                ffi::MPV_EVENT_FILE_LOADED => {
                    let _ = tx.send(PlayerEvent::FileLoaded);
                }
                ffi::MPV_EVENT_END_FILE => {
                    let data = raw.data as *const ffi::mpv_event_end_file;
                    let (reason, error) = if data.is_null() {
                        (-1, 0)
                    } else {
                        ((*data).reason, (*data).error)
                    };
                    let _ = tx.send(PlayerEvent::EndFile { reason, error });
                }
                _ => {}
            }
        }
    }
}

/// Converts the observed property payload into a Rust value.
unsafe fn property_value(format: i32, data: *mut std::ffi::c_void) -> Option<PropValue> {
    if data.is_null() {
        return None;
    }
    match format {
        ffi::MPV_FORMAT_FLAG => Some(PropValue::Flag(*(data as *const i32) != 0)),
        ffi::MPV_FORMAT_DOUBLE => Some(PropValue::Double(*(data as *const f64))),
        ffi::MPV_FORMAT_STRING => {
            let p = *(data as *const *const std::ffi::c_char);
            if p.is_null() {
                None
            } else {
                Some(PropValue::Str(CStr::from_ptr(p).to_string_lossy().into_owned()))
            }
        }
        // mpv delivers NULL data with MPV_FORMAT_STRING for unavailable properties.
        _ => None,
    }
}

enum PropValue {
    Flag(bool),
    Double(f64),
    Str(String),
}

fn send_property(tx: &UnboundedSender<PlayerEvent>, name: &str, value: Option<PropValue>) {
    use PlayerEvent::*;
    match (name, value) {
        ("time-pos", Some(PropValue::Double(v))) => {
            let _ = tx.send(TimePos(Some(v)));
        }
        ("time-pos", None) => {
            let _ = tx.send(TimePos(None));
        }
        ("duration", Some(PropValue::Double(v))) => {
            let _ = tx.send(Duration(Some(v)));
        }
        ("duration", None) => {
            let _ = tx.send(Duration(None));
        }
        ("pause", Some(PropValue::Flag(v))) => {
            let _ = tx.send(Pause(v));
        }
        ("volume", Some(PropValue::Double(v))) => {
            let _ = tx.send(Volume(v));
        }
        ("speed", Some(PropValue::Double(v))) => {
            let _ = tx.send(Speed(v));
        }
        ("media-title", Some(PropValue::Str(v))) => {
            let _ = tx.send(MediaTitle(v));
        }
        ("filename", Some(PropValue::Str(v))) => {
            let _ = tx.send(FileName(v));
        }
        ("track-list", Some(PropValue::Str(v))) => {
            let _ = tx.send(TrackList(v));
        }
        ("idle-active", Some(PropValue::Flag(v))) => {
            let _ = tx.send(Idle(v));
        }
        ("eof-reached", Some(PropValue::Flag(v))) => {
            let _ = tx.send(EofReached(v));
        }
        _ => {}
    }
}

/// Well-known directory for user videos, used as FileDialog default.
pub fn videos_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_VIDEOS_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .or_else(|| dirs_home_join("Videos").filter(|p| p.is_dir()))
}

fn dirs_home_join(name: &str) -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(name))
}
