//! Minimal runtime-loaded libmpv bindings (client + render API). libmpv is
//! never linked at build time; it is opened with `libloading` when needed.

use std::ffi::{CStr, CString, c_char, c_int, c_void};

#[cfg(target_os = "linux")]
pub const LIB_CANDIDATES: &[&str] = &["libmpv.so.2", "libmpv.so"];
#[cfg(target_os = "windows")]
pub const LIB_CANDIDATES: &[&str] = &["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"];
#[cfg(target_os = "macos")]
pub const LIB_CANDIDATES: &[&str] = &["libmpv.2.dylib", "libmpv.dylib"];
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub const LIB_CANDIDATES: &[&str] = &["libmpv.so.2", "libmpv.so"];

pub enum MpvHandle {}
pub enum MpvRenderContext {}

pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
/// `MPV_RENDER_UPDATE_FRAME`: a new video frame is ready to be rendered.
pub const MPV_RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
pub struct MpvRenderParam {
    pub type_: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvOpenglInitParams {
    pub get_proc_address: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>,
    pub get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub struct MpvOpenglFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

/// `mpv_event_id` values the session bridge cares about.
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
/// `mpv_end_file_reason` of a file that could not be played.
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;
/// `mpv_end_file_reason` of a redirect: the entry was replaced by others
/// of the same playlist (a link that expands), not a failed load.
pub const MPV_END_FILE_REASON_REDIRECT: c_int = 5;
/// `MPV_EVENT_COMMAND_REPLY`: the result of an async command.
pub const MPV_EVENT_COMMAND_REPLY: c_int = 5;
/// `MPV_EVENT_PROPERTY_CHANGE`: an observed property has a new value.
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;
/// `MPV_FORMAT_FLAG` (a C int, 0 or 1).
pub const MPV_FORMAT_FLAG: c_int = 3;
/// `MPV_FORMAT_DOUBLE`.
pub const MPV_FORMAT_DOUBLE: c_int = 5;

/// `mpv_event_property` (payload of a property change).
#[repr(C)]
pub struct MpvEventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

/// Head of `mpv_event` (the payload pointer is never read).
#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

pub type UpdateCallback = unsafe extern "C" fn(*mut c_void);

/// Resolved libmpv entry points. The `Library` is kept alive so the function
/// pointers stay valid for the lifetime of this struct.
pub struct MpvLib {
    pub create: unsafe extern "C" fn() -> *mut MpvHandle,
    pub initialize: unsafe extern "C" fn(*mut MpvHandle) -> c_int,
    pub set_option_string:
        unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int,
    /// The only way the window gives mpv a command: it never waits for the
    /// core. A synchronous call from the UI thread can deadlock with the
    /// video output, which waits for that same thread to render a frame.
    pub command_async: unsafe extern "C" fn(*mut MpvHandle, u64, *mut *const c_char) -> c_int,
    pub observe_property: unsafe extern "C" fn(*mut MpvHandle, u64, *const c_char, c_int) -> c_int,
    pub terminate_destroy: unsafe extern "C" fn(*mut MpvHandle),
    pub wait_event: unsafe extern "C" fn(*mut MpvHandle, f64) -> *mut MpvEvent,
    pub wakeup: unsafe extern "C" fn(*mut MpvHandle),
    pub render_context_create: unsafe extern "C" fn(
        *mut *mut MpvRenderContext,
        *mut MpvHandle,
        *mut MpvRenderParam,
    ) -> c_int,
    pub render_context_render:
        unsafe extern "C" fn(*mut MpvRenderContext, *mut MpvRenderParam) -> c_int,
    pub render_context_update: unsafe extern "C" fn(*mut MpvRenderContext) -> u64,
    pub render_context_set_update_callback:
        unsafe extern "C" fn(*mut MpvRenderContext, Option<UpdateCallback>, *mut c_void),
    pub render_context_free: unsafe extern "C" fn(*mut MpvRenderContext),
    pub error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    _lib: libloading::Library,
}

impl MpvLib {
    pub fn load() -> Result<MpvLib, String> {
        Self::load_from(LIB_CANDIDATES)
    }

    pub fn load_from(candidates: &[&str]) -> Result<MpvLib, String> {
        let mut errors = Vec::new();
        for name in candidates {
            // SAFETY: opening a shared library runs its initialisers; libmpv's
            // are benign and the name comes from a fixed candidate list.
            match unsafe { libloading::Library::new(name) } {
                Ok(lib) => return Self::resolve(lib).map_err(|e| format!("{name}: {e}")),
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        Err(crate::messages::err_libmpv_missing(&errors.join("; ")))
    }

    fn resolve(lib: libloading::Library) -> Result<MpvLib, String> {
        macro_rules! sym {
            ($name:literal) => {{
                // SAFETY: the declared signature matches the libmpv C API
                // (client.h / render.h) for this symbol; the pointer is only
                // used while `_lib` keeps the library loaded.
                *unsafe { lib.get($name) }
                    .map_err(|e| format!("{}: {e}", String::from_utf8_lossy($name)))?
            }};
        }
        Ok(MpvLib {
            create: sym!(b"mpv_create\0"),
            initialize: sym!(b"mpv_initialize\0"),
            set_option_string: sym!(b"mpv_set_option_string\0"),
            command_async: sym!(b"mpv_command_async\0"),
            observe_property: sym!(b"mpv_observe_property\0"),
            terminate_destroy: sym!(b"mpv_terminate_destroy\0"),
            wait_event: sym!(b"mpv_wait_event\0"),
            wakeup: sym!(b"mpv_wakeup\0"),
            render_context_create: sym!(b"mpv_render_context_create\0"),
            render_context_render: sym!(b"mpv_render_context_render\0"),
            render_context_update: sym!(b"mpv_render_context_update\0"),
            render_context_set_update_callback: sym!(b"mpv_render_context_set_update_callback\0"),
            render_context_free: sym!(b"mpv_render_context_free\0"),
            error_string: sym!(b"mpv_error_string\0"),
            _lib: lib,
        })
    }

    pub fn err(&self, code: c_int) -> String {
        // SAFETY: mpv_error_string returns a static NUL-terminated string.
        let p = unsafe { (self.error_string)(code) };
        if p.is_null() {
            return crate::messages::err_mpv_code(code);
        }
        // SAFETY: non-null, static, NUL-terminated (see above).
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }

    pub fn check(&self, code: c_int) -> Result<(), String> {
        if code < 0 {
            Err(self.err(code))
        } else {
            Ok(())
        }
    }

    pub fn cstring(s: &str) -> Result<CString, String> {
        CString::new(s).map_err(|_| crate::messages::err_mpv_nul().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's thread must never wait for the mpv core (a synchronous
    /// call can deadlock with the video output, which waits for that thread).
    /// The bindings therefore do not even resolve the blocking entry points.
    #[test]
    fn no_blocking_entry_point_is_bound() {
        let src = include_str!("mpv_ffi.rs");
        for blocking in ["command", "get_property", "set_property", "command_string"] {
            let needle = format!("b\"mpv_{blocking}\\0\"");
            assert!(!src.contains(&needle), "{blocking} is bound");
        }
    }

    #[test]
    fn load_reports_missing_library() {
        let err = match MpvLib::load_from(&["libdefinitely-missing.so"]) {
            Ok(_) => panic!("must not load"),
            Err(e) => e,
        };
        assert!(err.contains("libdefinitely-missing.so"), "{err}");
    }
}
