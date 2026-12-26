//! Klatki podglądu paska przewijania, generowane w tle zaraz po otwarciu pliku.
//! Najeżdżanie kursorem tylko czyta gotowe obrazki, więc nic nie czeka na ffmpeg.

use gtk4::gdk_pixbuf::Pixbuf;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const MAX_FRAMES: usize = 120;
const WORKERS: usize = 2;

pub struct Frames {
    dir: PathBuf,
    generation: Arc<AtomicU64>,
    pending: Arc<AtomicUsize>,
    state: RefCell<State>,
}

#[derive(Default)]
struct State {
    dir: PathBuf,
    count: usize,
    duration: f64,
    loaded: HashMap<usize, Pixbuf>,
}

/// Kolejność od rzadkiej do gęstej: cały pasek ma przybliżony podgląd już po kilku klatkach.
fn order(count: usize) -> VecDeque<usize> {
    let mut seen = vec![false; count];
    let mut out = VecDeque::with_capacity(count);
    for step in [16, 8, 4, 2, 1] {
        for i in (0..count).step_by(step) {
            if !seen[i] {
                seen[i] = true;
                out.push_back(i);
            }
        }
    }
    out
}

fn count_for(duration: f64) -> usize {
    ((duration / 1.5).ceil() as usize).clamp(1, MAX_FRAMES)
}

impl Frames {
    pub fn new() -> Self {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        Self {
            dir: base.join(format!("lvideos-thumbs-{}", std::process::id())),
            generation: Arc::new(AtomicU64::new(0)),
            pending: Arc::new(AtomicUsize::new(0)),
            state: RefCell::default(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Czy ffmpeg jeszcze dokłada klatki bieżącego pliku.
    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::Relaxed) > 0
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let old = std::mem::take(&mut *self.state.borrow_mut()).dir;
        if !old.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(old);
        }
    }

    pub fn start(&self, path: &str, duration: f64) {
        self.stop();
        // Strumieni nie próbkujemy: każda klatka to osobne pobieranie.
        if path.is_empty() || path.contains("://") || duration <= 0.5 {
            return;
        }
        let gen_now = self.generation.load(Ordering::SeqCst);
        let dir = self.dir.join(format!("g{gen_now}"));
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let count = count_for(duration);
        *self.state.borrow_mut() = State {
            dir: dir.clone(),
            count,
            duration,
            loaded: HashMap::new(),
        };
        let queue = Arc::new(Mutex::new(order(count)));
        for _ in 0..WORKERS {
            let (queue, dir, path) = (queue.clone(), dir.clone(), path.to_string());
            let (generation, pending) = (self.generation.clone(), self.pending.clone());
            pending.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                while generation.load(Ordering::SeqCst) == gen_now {
                    let Some(i) = queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front() else {
                        break;
                    };
                    let at = ((i as f64 + 0.5) * duration / count as f64).min(duration - 0.1);
                    let tmp = dir.join(format!("{i}.part.jpg"));
                    let mut cmd = Command::new("ffmpeg");
                    cmd.args(["-loglevel", "error", "-nostdin", "-threads", "1"]);
                    // Długie filmy: wystarczy najbliższa klatka kluczowa.
                    if duration > 600.0 {
                        cmd.arg("-noaccurate_seek");
                    }
                    let ok = cmd
                        .args(["-ss", &format!("{:.2}", at.max(0.0)), "-i", &path])
                        .args(["-an", "-sn", "-frames:v", "1", "-q:v", "6", "-vf", "scale=240:-2", "-y"])
                        .arg(&tmp)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                        .is_ok_and(|s| s.success());
                    if ok {
                        let _ = std::fs::rename(&tmp, dir.join(format!("{i}.jpg")));
                    }
                }
                pending.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }

    /// Gotowa klatka najbliżej chwili `at` (w sekundach).
    pub fn at(&self, at: f64) -> Option<Pixbuf> {
        let mut st = self.state.borrow_mut();
        if st.count == 0 {
            return None;
        }
        let want = ((at / st.duration * st.count as f64) as usize).min(st.count - 1);
        for off in 0..st.count {
            for i in [want.checked_sub(off), Some(want + off)].into_iter().flatten() {
                if i >= st.count {
                    continue;
                }
                if let Some(p) = st.loaded.get(&i) {
                    return Some(p.clone());
                }
                if let Ok(p) = Pixbuf::from_file(st.dir.join(format!("{i}.jpg"))) {
                    st.loaded.insert(i, p.clone());
                    return Some(p);
                }
            }
        }
        None
    }

    pub fn cleanup(&self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_covers_every_frame_once() {
        for count in [1, 5, 33, MAX_FRAMES] {
            let mut got: Vec<usize> = order(count).into_iter().collect();
            assert_eq!(got[0], 0);
            got.sort_unstable();
            assert_eq!(got, (0..count).collect::<Vec<_>>());
        }
    }

    #[test]
    fn frame_count_is_bounded() {
        assert_eq!(count_for(1.0), 1);
        assert_eq!(count_for(30.0), 20);
        assert_eq!(count_for(7200.0), MAX_FRAMES);
    }
}
