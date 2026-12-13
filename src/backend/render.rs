//! Non-blocking mpv OpenGL render context for GTK4 GtkGLArea (adapted from Loafer19/vivi).

use gtk4::prelude::GLAreaExt;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType};
use libmpv2::Mpv;
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

type EpoxyGetProcAddress = unsafe extern "C" fn(name: *const c_char) -> *mut c_void;
type GlGetIntegerv = unsafe extern "system" fn(pname: u32, data: *mut i32);

static EPOXY: OnceLock<Option<libloading::Library>> = OnceLock::new();

fn epoxy_lib() -> Option<&'static libloading::Library> {
    EPOXY
        .get_or_init(|| unsafe { libloading::Library::new("libepoxy.so.0").ok() })
        .as_ref()
}

fn get_proc_address(_ctx: &(), name: &str) -> *mut c_void {
    let Ok(cname) = CString::new(name) else {
        return std::ptr::null_mut();
    };
    if let Some(lib) = epoxy_lib() {
        unsafe {
            if let Ok(sym) =
                lib.get::<EpoxyGetProcAddress>(b"epoxy_get_proc_address\0")
            {
                return sym(cname.as_ptr());
            }
        }
    }
    std::ptr::null_mut()
}

pub fn current_fbo() -> i32 {
    let mut fbo: i32 = 0;
    let p = get_proc_address(&(), "glGetIntegerv");
    if !p.is_null() {
        const GL_FRAMEBUFFER_BINDING: u32 = 0x8CA6;
        let f: GlGetIntegerv = unsafe { std::mem::transmute(p) };
        unsafe { f(GL_FRAMEBUFFER_BINDING, &mut fbo) };
    }
    fbo
}

static READY: AtomicBool = AtomicBool::new(false);
type Job = Box<dyn FnOnce() + Send>;
static WAITING: Mutex<Vec<Job>> = Mutex::new(Vec::new());

/// Run `f` once the GtkGLArea has created the mpv render context.
/// Never runs before the window/GLArea is realized, preventing phantom background playback.
pub fn when_ready(f: impl FnOnce() + Send + 'static) {
    if READY.load(Ordering::Acquire) {
        f();
        return;
    }
    WAITING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Box::new(f));
}

pub fn mark_ready_and_flush() {
    READY.store(true, Ordering::Release);
    let jobs = std::mem::take(&mut *WAITING.lock().unwrap_or_else(|e| e.into_inner()));
    for j in jobs {
        j();
    }
}

pub fn mark_unready() {
    READY.store(false, Ordering::Release);
}

pub struct GtkMpvRender {
    ctx: RenderContext,
    _mpv: Arc<Mpv>,
}

impl GtkMpvRender {
    /// Must be called on the GTK main thread inside `glarea.connect_realize` with GL current.
    pub fn new(
        mpv: Arc<Mpv>,
        area_weak: gtk4::glib::SendWeakRef<gtk4::GLArea>,
    ) -> Result<Self, String> {
        let handle = unsafe { &mut *mpv.ctx.as_ptr() };
        let mut ctx = RenderContext::new(
            handle,
            vec![
                RenderParam::ApiType(RenderParamApiType::OpenGl),
                RenderParam::InitParams(OpenGLInitParams {
                    get_proc_address,
                    ctx: (),
                }),
            ],
        )
        .map_err(|e| format!("RenderContext::new failed: {e:?}"))?;

        let queued = Arc::new(AtomicBool::new(false));
        ctx.set_update_callback(move || {
            if !queued.swap(true, Ordering::AcqRel) {
                let area = area_weak.clone();
                let q = queued.clone();
                gtk4::glib::idle_add_once(move || {
                    q.store(false, Ordering::Release);
                    if let Some(a) = area.upgrade() {
                        a.queue_render();
                    }
                });
            }
        });

        Ok(Self { ctx, _mpv: mpv })
    }

    /// Non-blocking render into the currently bound GtkGLArea FBO.
    pub fn render(&self, fbo: c_int, width: i32, height: i32) {
        if width <= 0 || height <= 0 {
            return;
        }
        if let Err(e) = self.ctx.render::<()>(fbo, width, height, true) {
            eprintln!("lvideos: mpv render error: {e:?}");
        }
    }
}
