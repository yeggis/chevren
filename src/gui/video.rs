//! Embedded libmpv instance rendering into the egui GL context.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;
use eframe::glow::{self, HasContext};

use super::mpv_ffi::*;

/// Options every embedded instance gets (a caller's `opts` are applied after).
const EMBED_OPTIONS: &[(&str, &str)] = &[
    ("vo", "libmpv"),
    ("config", "no"),
    ("osc", "no"),
    ("input-default-bindings", "no"),
    ("input-vo-keyboard", "no"),
    ("hwdec", "auto-safe"),
];

pub struct EmbeddedMpv {
    lib: Arc<MpvLib>,
    handle: *mut MpvHandle,
    render: *mut MpvRenderContext,
    /// Owned by us, handed to mpv as the update-callback context; freed only
    /// after the render context is gone.
    repaint: *mut egui::Context,
    first_frame_logged: AtomicBool,
}

// SAFETY: libmpv's client API is thread-safe. The render context is only
// used from the GL (paint) thread, which is the single thread that calls
// `paint`; the raw pointers are never exposed.
unsafe impl Send for EmbeddedMpv {}
unsafe impl Sync for EmbeddedMpv {}

unsafe extern "C" fn on_update(ctx: *mut c_void) {
    // SAFETY: `ctx` is the `*mut egui::Context` we registered; it stays valid
    // until after `mpv_render_context_free`, which stops further callbacks.
    let ctx = unsafe { &*(ctx as *const egui::Context) };
    ctx.request_repaint();
}

unsafe extern "C" fn get_proc(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: `ctx` points at the `&dyn Fn` alive for the duration of
    // `mpv_render_context_create`, and `name` is a NUL-terminated string.
    let f = unsafe { &*(ctx as *const &dyn Fn(&CStr) -> *const c_void) };
    f(unsafe { CStr::from_ptr(name) }) as *mut c_void
}

impl EmbeddedMpv {
    /// Must be called with the GL context current (eframe's creation hook).
    /// `get_proc_address` is the GL loader from `eframe::CreationContext`.
    pub fn new(
        lib: Arc<MpvLib>,
        opts: &[(String, String)],
        repaint: egui::Context,
        get_proc_address: &dyn Fn(&CStr) -> *const c_void,
    ) -> Result<Self, String> {
        // SAFETY: plain constructor call.
        let handle = unsafe { (lib.create)() };
        if handle.is_null() {
            return Err("mpv_create başarısız".into());
        }
        let destroy = |lib: &MpvLib| {
            // SAFETY: `handle` is a valid, not-yet-destroyed mpv handle.
            unsafe { (lib.terminate_destroy)(handle) }
        };
        let set = |k: &str, v: &str| -> Result<(), String> {
            let (k, v) = (MpvLib::cstring(k)?, MpvLib::cstring(v)?);
            // SAFETY: valid handle, NUL-terminated strings.
            lib.check(unsafe { (lib.set_option_string)(handle, k.as_ptr(), v.as_ptr()) })
        };
        let configured = EMBED_OPTIONS
            .iter()
            .map(|(k, v)| (*k, *v))
            .chain(opts.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .try_for_each(|(k, v)| set(k, v));
        if let Err(e) = configured {
            destroy(&lib);
            return Err(e);
        }
        // SAFETY: valid handle.
        if let Err(e) = lib.check(unsafe { (lib.initialize)(handle) }) {
            destroy(&lib);
            return Err(e);
        }

        let mut api = *b"opengl\0";
        let loader: &dyn Fn(&CStr) -> *const c_void = get_proc_address;
        let mut init = MpvOpenglInitParams {
            get_proc_address: Some(get_proc),
            get_proc_address_ctx: &loader as *const &dyn Fn(&CStr) -> *const c_void as *mut c_void,
        };
        let mut params = [
            MpvRenderParam {
                type_: MPV_RENDER_PARAM_API_TYPE,
                data: api.as_mut_ptr() as *mut c_void,
            },
            MpvRenderParam {
                type_: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: &mut init as *mut _ as *mut c_void,
            },
            MpvRenderParam {
                type_: 0,
                data: ptr::null_mut(),
            },
        ];
        let mut render: *mut MpvRenderContext = ptr::null_mut();
        // SAFETY: params is a type-0 terminated array whose pointees outlive
        // the call; the GL context is current (caller contract).
        let rc = unsafe { (lib.render_context_create)(&mut render, handle, params.as_mut_ptr()) };
        if let Err(e) = lib.check(rc) {
            destroy(&lib);
            return Err(e);
        }
        let repaint = Box::into_raw(Box::new(repaint));
        // SAFETY: valid render context; `repaint` outlives it (see Drop).
        unsafe {
            (lib.render_context_set_update_callback)(
                render,
                Some(on_update),
                repaint as *mut c_void,
            )
        };
        Ok(EmbeddedMpv {
            lib,
            handle,
            render,
            repaint,
            first_frame_logged: AtomicBool::new(false),
        })
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let owned: Vec<_> = args
            .iter()
            .map(|a| MpvLib::cstring(a))
            .collect::<Result<_, _>>()?;
        let mut argv: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        argv.push(ptr::null());
        // SAFETY: argv is NULL-terminated and the CStrings outlive the call.
        self.lib
            .check(unsafe { (self.lib.command)(self.handle, argv.as_mut_ptr()) })
    }

    /// Renders the current frame into `fbo` (call from a GL paint callback).
    pub fn paint(&self, gl: &glow::Context, fbo: Option<i32>, w: i32, h: i32) {
        // SAFETY: render context is valid until Drop; called on the GL thread.
        let flags = unsafe { (self.lib.render_context_update)(self.render) };
        let fbo = fbo.unwrap_or_else(|| {
            // SAFETY: GL context is current inside a paint callback.
            unsafe { gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING) }
        });
        let mut target = MpvOpenglFbo {
            fbo: fbo as c_int,
            w,
            h,
            internal_format: 0,
        };
        let mut flip: c_int = 1;
        let mut params = [
            MpvRenderParam {
                type_: MPV_RENDER_PARAM_OPENGL_FBO,
                data: &mut target as *mut _ as *mut c_void,
            },
            MpvRenderParam {
                type_: MPV_RENDER_PARAM_FLIP_Y,
                data: &mut flip as *mut _ as *mut c_void,
            },
            MpvRenderParam {
                type_: 0,
                data: ptr::null_mut(),
            },
        ];
        // SAFETY: valid context; params terminated and alive for the call.
        let rc = unsafe { (self.lib.render_context_render)(self.render, params.as_mut_ptr()) };
        if rc >= 0
            && flags & MPV_RENDER_UPDATE_FRAME != 0
            && !self.first_frame_logged.swap(true, Ordering::Relaxed)
            && std::env::var_os("CHEVREN_DEBUG").is_some()
        {
            eprintln!("gui: first frame {w}x{h}");
        }
    }
}

impl Drop for EmbeddedMpv {
    fn drop(&mut self) {
        // SAFETY: render context first (stops callbacks), then the client
        // handle, then the callback context both were holding.
        unsafe {
            (self.lib.render_context_free)(self.render);
            (self.lib.terminate_destroy)(self.handle);
            drop(Box::from_raw(self.repaint));
        }
    }
}
