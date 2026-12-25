//! Non-blocking mpv OpenGL render context for GTK4 GtkGLArea (adapted from Loafer19/vivi).

use gtk4::prelude::GLAreaExt;
use libmpv2::Mpv;
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

type GetProcAddressFn = unsafe extern "C" fn(name: *const c_char) -> *mut c_void;
type GlGetIntegerv = unsafe extern "system" fn(pname: u32, data: *mut i32);

struct GlLookup {
    egl: Option<libloading::Library>,
    glx: Option<libloading::Library>,
}

static GL_LOOKUP: OnceLock<GlLookup> = OnceLock::new();

fn gl_lookup() -> &'static GlLookup {
    GL_LOOKUP.get_or_init(|| unsafe {
        GlLookup {
            egl: libloading::Library::new("libEGL.so.1").ok(),
            glx: libloading::Library::new("libGL.so.1").ok(),
        }
    })
}

fn get_proc_address(_ctx: &(), name: &str) -> *mut c_void {
    let Ok(cname) = CString::new(name) else {
        return std::ptr::null_mut();
    };
    let lookup = gl_lookup();
    if let Some(lib) = &lookup.egl {
        unsafe {
            if let Ok(sym) = lib.get::<GetProcAddressFn>(b"eglGetProcAddress\0") {
                let p = sym(cname.as_ptr());
                if !p.is_null() {
                    return p;
                }
            }
        }
    }
    if let Some(lib) = &lookup.glx {
        unsafe {
            if let Ok(sym) = lib.get::<GetProcAddressFn>(b"glXGetProcAddressARB\0") {
                let p = sym(cname.as_ptr());
                if !p.is_null() {
                    return p;
                }
            }
        }
    }
    unsafe { libc::dlsym(libc::RTLD_DEFAULT, cname.as_ptr()) }
}

fn gl_strings() -> (String, String) {
    type GetString = unsafe extern "system" fn(u32) -> *const u8;
    let p = get_proc_address(&(), "glGetString");
    if p.is_null() {
        return Default::default();
    }
    let f: GetString = unsafe { std::mem::transmute(p) };
    let get = |name: u32| {
        let ptr = unsafe { f(name) };
        if ptr.is_null() {
            return String::new();
        }
        unsafe { std::ffi::CStr::from_ptr(ptr.cast()) }
            .to_string_lossy()
            .into_owned()
    };
    (get(0x1F00), get(0x1F01))
}

fn pick_interop(vendor: &str, renderer: &str) -> Option<&'static str> {
    let gl = format!("{vendor} {renderer}").to_ascii_lowercase();
    if gl.contains("nvidia") && !gl.contains("nouveau") {
        Some("cuda")
    } else if ["mesa", "amd", "radeon", "intel", "llvmpipe", "nouveau"]
        .iter()
        .any(|k| gl.contains(k))
    {
        Some("vaapi")
    } else {
        None
    }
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

unsafe extern "C" fn mpv_get_proc_address(
    _ctx: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    if name.is_null() {
        return std::ptr::null_mut();
    }
    let cname = unsafe { std::ffi::CStr::from_ptr(name) };
    let lookup = gl_lookup();
    if let Some(lib) = &lookup.egl {
        unsafe {
            if let Ok(sym) = lib.get::<GetProcAddressFn>(b"eglGetProcAddress\0") {
                let p = sym(cname.as_ptr());
                if !p.is_null() {
                    return p;
                }
            }
        }
    }
    if let Some(lib) = &lookup.glx {
        unsafe {
            if let Ok(sym) = lib.get::<GetProcAddressFn>(b"glXGetProcAddressARB\0") {
                let p = sym(cname.as_ptr());
                if !p.is_null() {
                    return p;
                }
            }
        }
    }
    unsafe { libc::dlsym(libc::RTLD_DEFAULT, cname.as_ptr()) }
}

unsafe extern "C" fn mpv_update_trampoline(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let cb = unsafe { &*(ctx as *const Box<dyn Fn() + Send + 'static>) };
    cb();
}

pub struct GtkMpvRender {
    ctx: *mut libmpv2_sys::mpv_render_context,
    update_cb: Option<*mut Box<dyn Fn() + Send + 'static>>,
    _mpv: Arc<Mpv>,
}

impl Drop for GtkMpvRender {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe {
                libmpv2_sys::mpv_render_context_set_update_callback(
                    self.ctx,
                    None,
                    std::ptr::null_mut(),
                );
                libmpv2_sys::mpv_render_context_free(self.ctx);
            }
            self.ctx = std::ptr::null_mut();
        }
        if let Some(cb) = self.update_cb.take() {
            unsafe {
                drop(Box::from_raw(cb));
            }
        }
    }
}

impl GtkMpvRender {
    /// Must be called on the GTK main thread inside `glarea.connect_realize` with GL current.
    pub fn new(
        mpv: Arc<Mpv>,
        area_weak: gtk4::glib::SendWeakRef<gtk4::GLArea>,
    ) -> Result<Self, String> {
        let (vendor, renderer) = gl_strings();
        if let Some(interop) = pick_interop(&vendor, &renderer) {
            let _ = mpv.set_property("gpu-hwdec-interop", interop);
        }

        let mut gl_init = libmpv2_sys::mpv_opengl_init_params {
            get_proc_address: Some(mpv_get_proc_address),
            get_proc_address_ctx: std::ptr::null_mut(),
        };
        let mut params = [
            libmpv2_sys::mpv_render_param {
                type_: libmpv2_sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: c"opengl".as_ptr() as *mut c_void,
            },
            libmpv2_sys::mpv_render_param {
                type_: libmpv2_sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut gl_init as *mut libmpv2_sys::mpv_opengl_init_params).cast(),
            },
            libmpv2_sys::mpv_render_param {
                type_: libmpv2_sys::mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let mut ctx: *mut libmpv2_sys::mpv_render_context = std::ptr::null_mut();
        let rc = unsafe {
            libmpv2_sys::mpv_render_context_create(&mut ctx, mpv.ctx.as_ptr(), params.as_mut_ptr())
        };
        if rc < 0 || ctx.is_null() {
            return Err(format!("mpv_render_context_create failed: {rc}"));
        }

        let queued = Arc::new(AtomicBool::new(false));
        let cb: Box<dyn Fn() + Send + 'static> = Box::new(move || {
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
        let raw_cb = Box::into_raw(Box::new(cb));
        unsafe {
            libmpv2_sys::mpv_render_context_set_update_callback(
                ctx,
                Some(mpv_update_trampoline),
                raw_cb.cast(),
            );
        }

        Ok(Self {
            ctx,
            update_cb: Some(raw_cb),
            _mpv: mpv,
        })
    }

    /// Non-blocking render into the currently bound GtkGLArea FBO
    /// with `MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME = 0`.
    pub fn render(&self, fbo: c_int, width: i32, height: i32) {
        if width <= 0 || height <= 0 || self.ctx.is_null() {
            return;
        }
        let mut gl_fbo = libmpv2_sys::mpv_opengl_fbo {
            fbo,
            w: width,
            h: height,
            internal_format: 0,
        };
        let mut flip_y: c_int = 1;
        let mut block_for_target_time: c_int = 0;
        let mut params = [
            libmpv2_sys::mpv_render_param {
                type_: libmpv2_sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&mut gl_fbo as *mut libmpv2_sys::mpv_opengl_fbo).cast(),
            },
            libmpv2_sys::mpv_render_param {
                type_: libmpv2_sys::mpv_render_param_type_MPV_RENDER_PARAM_FLIP_Y,
                data: (&mut flip_y as *mut c_int).cast(),
            },
            libmpv2_sys::mpv_render_param {
                type_: libmpv2_sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&mut block_for_target_time as *mut c_int).cast(),
            },
            libmpv2_sys::mpv_render_param {
                type_: libmpv2_sys::mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let rc = unsafe { libmpv2_sys::mpv_render_context_render(self.ctx, params.as_mut_ptr()) };
        if rc < 0 {
            eprintln!("lvideos: mpv render error: {rc}");
        }
    }
}
