//! mpv render context (OpenGL) — used by the GTK4 GLArea surface.

use std::ffi::{c_int, c_void, CString};

use crate::ffi;

/// Callback signature resolving GL symbols. The desktop crate provides this
/// (via libepoxy's `epoxy_eglGetProcAddress`).
pub type GetProcAddressFn =
    unsafe extern "C" fn(ctx: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;

/// Frame waker installed at context creation; fires from mpv render threads
/// whenever a new frame is ready.
pub type WakeFn = Box<dyn Fn() + Send + Sync>;

struct WakerBox {
    f: WakeFn,
}

unsafe extern "C" fn on_update(user: *mut c_void) {
    let waker = user as *const WakerBox;
    if !waker.is_null() {
        ((*waker).f)();
    }
}

/// Heap allocation shared with the C callback. Freed in `Drop`.
struct WakerPtr(*mut WakerBox);
unsafe impl Send for WakerPtr {}
unsafe impl Sync for WakerPtr {}

pub struct MpvRenderCtx {
    ctx: *mut ffi::mpv_render_context,
    waker: Option<WakerPtr>,
}

unsafe impl Send for MpvRenderCtx {}
unsafe impl Sync for MpvRenderCtx {}

impl MpvRenderCtx {
    /// Creates the render context against `mpv`. Must be called with a GL
    /// context current and before `mpv_initialize`.
    pub unsafe fn new(
        mpv: &crate::mpv::Mpv,
        get_proc_address: GetProcAddressFn,
        get_proc_ctx: *mut c_void,
        wake: WakeFn,
    ) -> anyhow::Result<Self> {
        let api = CString::from_vec_with_nul(ffi::MPV_RENDER_API_TYPE_OPENGL.to_vec()).unwrap();
        let init = ffi::mpv_opengl_init_params {
            get_proc_address: Some(get_proc_address),
            get_proc_address_ctx: get_proc_ctx,
        };

        let mut params = [
            ffi::mpv_render_param {
                type_: ffi::MPV_RENDER_PARAM_API_TYPE,
                data: api.as_ptr() as *mut c_void,
            },
            ffi::mpv_render_param {
                type_: ffi::MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: &init as *const _ as *mut c_void,
            },
            ffi::mpv_render_param {
                type_: ffi::MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let mut ctx: *mut ffi::mpv_render_context = std::ptr::null_mut();
        let err = ffi::mpv_render_context_create(&mut ctx, mpv.raw(), params.as_mut_ptr());
        if err < 0 {
            anyhow::bail!("mpv_render_context_create: {}", ffi::error_string(err));
        }

        let waker = Box::into_raw(Box::new(WakerBox { f: wake }));
        ffi::mpv_render_context_set_update_callback(ctx, Some(on_update), waker as *mut c_void);

        Ok(Self {
            ctx,
            waker: Some(WakerPtr(waker)),
        })
    }

    /// Renders the current mpv frame into `fbo` (`0` = the GLArea's default
    /// framebuffer). Must be called with the GL context current.
    pub fn render(&self, fbo: i32, w: i32, h: i32) {
        if self.ctx.is_null() {
            return;
        }
        let fbo = ffi::mpv_opengl_fbo {
            fbo,
            w,
            h,
            internal_format: 0,
        };
        let mut flip_y: c_int = 0; // ignored by mpv, kept for API completeness
        let mut block: c_int = 1; // wait for the target time → smooth video-sync
        let mut params = [
            ffi::mpv_render_param {
                type_: ffi::MPV_RENDER_PARAM_OPENGL_FBO,
                data: &fbo as *const _ as *mut c_void,
            },
            ffi::mpv_render_param {
                type_: ffi::MPV_RENDER_PARAM_FLIP_Y,
                data: &mut flip_y as *mut c_int as *mut c_void,
            },
            ffi::mpv_render_param {
                type_: ffi::MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: &mut block as *mut c_int as *mut c_void,
            },
            ffi::mpv_render_param {
                type_: ffi::MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        unsafe {
            ffi::mpv_render_context_render(self.ctx, params.as_mut_ptr());
        }
    }

    pub fn report_swap(&self) {
        if !self.ctx.is_null() {
            unsafe { ffi::mpv_render_context_report_swap(self.ctx) };
        }
    }

    pub fn disable_callback(&self) {
        if !self.ctx.is_null() {
            unsafe { ffi::mpv_render_context_set_update_callback(self.ctx, None, std::ptr::null_mut()) };
        }
    }
}

impl Drop for MpvRenderCtx {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe {
                ffi::mpv_render_context_set_update_callback(self.ctx, None, std::ptr::null_mut());
                ffi::mpv_render_context_free(self.ctx);
            }
            self.ctx = std::ptr::null_mut();
        }
        if let Some(w) = self.waker.take() {
            let _ = unsafe { Box::from_raw(w.0) };
        }
    }
}
