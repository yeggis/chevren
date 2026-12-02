//! Embedded libmpv instance rendering into the egui GL context.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use eframe::egui;
use eframe::glow::{self, HasContext};

use super::mpv_ffi::*;
use super::props::{OBSERVED, ObservedAs, PropCache, PropValue};
use super::session::{LoadGate, PlayRequest, PlayerCommand};

/// Options every embedded instance gets (a caller's `opts` are applied after).
const EMBED_OPTIONS: &[(&str, &str)] = &[
    ("vo", "libmpv"),
    ("config", "no"),
    ("osc", "no"),
    ("input-default-bindings", "no"),
    ("input-vo-keyboard", "no"),
    ("hwdec", "auto-safe"),
    // libmpv does not enable the youtube-dl hook on its own (the CLI does).
    ("ytdl", "yes"),
];

/// Commands that make mpv's yt-dlp options carry exactly the given session:
/// clear, then (signed in) append one `key=value` item. `append` takes one
/// item, so a comma in a path stays intact.
fn youtube_session_commands(opt: Option<&str>) -> Vec<Vec<String>> {
    let mut v = vec![vec![
        "change-list".to_string(),
        "ytdl-raw-options".into(),
        "clr".into(),
        String::new(),
    ]];
    if let Some(o) = opt {
        v.push(vec![
            "change-list".into(),
            "ytdl-raw-options".into(),
            "append".into(),
            o.into(),
        ]);
    }
    v
}

pub struct EmbeddedMpv {
    lib: Arc<MpvLib>,
    handle: *mut MpvHandle,
    /// Null once freed by `free_render` (idempotent, GL thread only).
    render: AtomicPtr<MpvRenderContext>,
    /// Heap home of the GL loader handed to mpv; emptied right after
    /// `mpv_render_context_create` and freed after the render context.
    _loader: Box<LoaderCell>,
    /// Owned by us, handed to mpv as the update-callback context; freed only
    /// after the render context is gone.
    repaint: *mut egui::Context,
    first_frame_logged: AtomicBool,
    /// Tells a pending `loadfile` when its file is loaded.
    gate: Arc<LoadGate>,
    /// Reads mpv events; stopped and joined before the handle is destroyed.
    events_stop: Arc<AtomicBool>,
    events_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Observed properties, kept current by the event thread.
    props: Arc<PropCache>,
}

/// Holds the (lifetime-erased) GL loader only while `mpv_render_context_create`
/// runs; afterwards it is cleared so a late mpv call gets a null pointer.
type GlLoader = &'static dyn Fn(&CStr) -> *const c_void;
struct LoaderCell(Mutex<Option<GlLoader>>);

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
    // SAFETY: `ctx` is the boxed `LoaderCell`, alive until after the render
    // context is freed; `name` is a NUL-terminated string.
    let cell = unsafe { &*(ctx as *const LoaderCell) };
    // The lock is held across the call: clearing the loader (once `new`
    // returns) waits for a lookup in flight instead of freeing it under it.
    let guard = cell.0.lock().unwrap_or_else(|e| e.into_inner());
    match *guard {
        // SAFETY: see above for `name`.
        Some(f) => f(unsafe { CStr::from_ptr(name) }) as *mut c_void,
        None => ptr::null_mut(),
    }
}

/// The commands of one load. `start` is set as a plain property before
/// `loadfile` (the per-file option slot of `loadfile` needs mpv 0.38; older
/// distro libmpv rejects it) and is set back to `none` when the load has none,
/// so a later load never inherits an earlier resume point.
fn load_commands(media: &str, options: &[(String, String)]) -> Vec<Vec<String>> {
    let mut cmds: Vec<Vec<String>> = options
        .iter()
        .filter(|(k, _)| k != "start")
        .map(|(k, v)| vec!["set".into(), k.clone(), v.clone()])
        .collect();
    let start = options
        .iter()
        .find(|(k, _)| k == "start")
        .map_or("none", |(_, v)| v.as_str());
    cmds.push(vec!["set".into(), "start".into(), start.into()]);
    cmds.push(vec!["loadfile".into(), media.into(), "replace".into()]);
    cmds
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
        // SAFETY: the erased reference is only reachable through `loader`,
        // which is emptied right after `mpv_render_context_create` returns,
        // i.e. before the borrowed closure can dangle.
        let erased: GlLoader = unsafe { std::mem::transmute(get_proc_address) };
        let loader = Box::new(LoaderCell(Mutex::new(Some(erased))));
        let mut init = MpvOpenglInitParams {
            get_proc_address: Some(get_proc),
            get_proc_address_ctx: &*loader as *const LoaderCell as *mut c_void,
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
        *loader.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Err(e) = lib.check(rc) {
            destroy(&lib);
            return Err(e);
        }
        let repaint_ctx = repaint;
        let repaint = Box::into_raw(Box::new(repaint_ctx.clone()));
        // SAFETY: valid render context; `repaint` outlives it (see Drop).
        unsafe {
            (lib.render_context_set_update_callback)(
                render,
                Some(on_update),
                repaint as *mut c_void,
            )
        };
        let props = Arc::new(PropCache::default());
        for (name, kind) in OBSERVED {
            let format = match kind {
                ObservedAs::Num => MPV_FORMAT_DOUBLE,
                ObservedAs::Flag => MPV_FORMAT_FLAG,
            };
            if let Ok(n) = MpvLib::cstring(name) {
                // SAFETY: valid handle and NUL-terminated name; the call only
                // registers the observer (no wait on the core).
                unsafe { (lib.observe_property)(handle, 0, n.as_ptr(), format) };
            }
        }
        let gate = Arc::new(LoadGate::default());
        let events_stop = Arc::new(AtomicBool::new(false));
        let events_thread = {
            let (lib, gate, stop) = (lib.clone(), gate.clone(), events_stop.clone());
            let (props, ctx) = (props.clone(), repaint_ctx.clone());
            let raw = handle as usize;
            std::thread::Builder::new()
                .name("chevren-mpv-events".into())
                .spawn(move || read_events(&lib, raw as *mut MpvHandle, &gate, &stop, &props, &ctx))
                .ok()
        };
        Ok(EmbeddedMpv {
            gate,
            events_stop,
            events_thread: Mutex::new(events_thread),
            props,
            lib,
            handle,
            render: AtomicPtr::new(render),
            _loader: loader,
            repaint,
            first_frame_logged: AtomicBool::new(false),
        })
    }

    /// Queues one mpv command and returns at once; mpv runs it on its own
    /// thread. Never waits for the core (see `mpv_ffi::MpvLib::command_async`),
    /// so a failure only shows later, as an event (logged under CHEVREN_DEBUG).
    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let owned: Vec<_> = args
            .iter()
            .map(|a| MpvLib::cstring(a))
            .collect::<Result<_, _>>()?;
        let mut argv: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        argv.push(ptr::null());
        // SAFETY: argv is NULL-terminated; mpv copies the arguments before
        // the call returns, so the CStrings only need to outlive it.
        self.lib
            .check(unsafe { (self.lib.command_async)(self.handle, 1, argv.as_mut_ptr()) })
    }

    /// Runs one request of the session: `loadfile` with the subtitle look
    /// (`start` goes with the file, the rest are plain properties), or `stop`.
    ///
    /// For a load, returns its playhead generation: pass it to
    /// `Session::set_playhead` while this file plays.
    pub fn handle(&self, cmd: PlayerCommand) -> Option<u64> {
        match cmd {
            PlayerCommand::Load(req) => {
                let generation = req.generation;
                match self.load(req) {
                    Ok(()) => return Some(generation),
                    Err(e) => eprintln!("chevren: video yüklenemedi: {e}"),
                }
            }
            PlayerCommand::Stop => {
                self.gate.disarm();
                if let Err(e) = self.command(&["stop"]) {
                    eprintln!("chevren: video durdurulamadı: {e}");
                }
            }
        }
        None
    }

    fn load(&self, req: PlayRequest) -> Result<(), String> {
        let PlayRequest {
            media,
            options,
            loaded,
            failed,
            ..
        } = req;
        // Armed before the command: the file's events must find the waiter.
        self.gate.arm_flagged(loaded, failed);
        let mut res = Ok(());
        // The session may have changed since the last load: replace it.
        let session = crate::source::auth::current().mpv_raw_option();
        for argv in youtube_session_commands(session.as_deref()) {
            let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
            if let Err(e) = self.command(&argv) {
                eprintln!("chevren: YouTube oturumu uygulanamadı: {e}");
            }
        }
        for argv in load_commands(&media, &options) {
            let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
            let is_load = argv[0] == "loadfile";
            let r = self.command(&argv);
            // A style option mpv refuses must not block the video.
            if is_load {
                res = r;
            }
        }
        if res.is_err() {
            self.gate.disarm();
        }
        res
    }

    /// A numeric property as last observed; `None` while mpv has no value.
    pub fn property_f64(&self, name: &str) -> Option<f64> {
        self.props.f64(name)
    }

    /// A yes/no property as last observed; `None` while mpv has no value.
    pub fn property_flag(&self, name: &str) -> Option<bool> {
        self.props.flag(name)
    }

    /// The video's place in the window (mpv's `osd-dimensions`).
    pub fn dims(&self) -> Option<crate::player::mpv::Dims> {
        let n = |k: &str| self.property_f64(&format!("osd-dimensions/{k}"));
        let v = serde_json::json!({ "h": n("h")?, "mt": n("mt")?, "mb": n("mb")? });
        crate::player::mpv::Dims::from_osd_dimensions(&v)
    }

    /// Playback position in whole seconds; `None` while nothing is loaded.
    pub fn time_pos(&self) -> Option<u64> {
        self.property_f64("time-pos")
            .filter(|v| *v >= 0.0)
            .map(|v| v as u64)
    }

    /// Frees the render context (idempotent). mpv releases GL objects here, so
    /// call it on the GL thread with the context current (eframe `on_exit`).
    /// After this, `paint` is a no-op.
    ///
    /// # Safety
    /// GL thread only, GL context current, and no `paint` running concurrently.
    pub unsafe fn free_render(&self) {
        let render = self.render.swap(ptr::null_mut(), Ordering::AcqRel);
        if !render.is_null() {
            // SAFETY: non-null, freed exactly once thanks to the swap.
            unsafe { (self.lib.render_context_free)(render) };
        }
    }

    /// Renders the current frame into `fbo` (call from a GL paint callback).
    ///
    /// # Safety
    /// Must be called on the GL thread with the GL context current, never
    /// concurrently with itself or `free_render`.
    pub unsafe fn paint(&self, gl: &glow::Context, fbo: Option<i32>, w: i32, h: i32) {
        let render = self.render.load(Ordering::Acquire);
        if render.is_null() || w <= 0 || h <= 0 {
            return;
        }
        // SAFETY: `render` is live (checked above, GL-thread-only contract).
        let flags = unsafe { (self.lib.render_context_update)(render) };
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
        let rc = unsafe { (self.lib.render_context_render)(render, params.as_mut_ptr()) };
        if rc >= 0
            && flags & MPV_RENDER_UPDATE_FRAME != 0
            && !self.first_frame_logged.swap(true, Ordering::Relaxed)
            && std::env::var_os("CHEVREN_DEBUG").is_some()
        {
            eprintln!("gui: first frame {w}x{h}");
        }
    }
}

/// An `end-file` with this reason (`None`: unknown) means the awaited load
/// failed or was cut. A redirect only swaps the entry for its expansion.
fn ends_load(reason: Option<c_int>) -> bool {
    reason != Some(MPV_END_FILE_REASON_REDIRECT)
}

/// The player ended the file because it could not be played (as opposed to
/// a stop, a quit or the end of the file).
fn is_load_error(reason: Option<c_int>) -> bool {
    reason == Some(MPV_END_FILE_REASON_ERROR)
}

/// Feeds start/loaded/end-of-file events to the load gate and property
/// changes to the cache until `stop`.
fn read_events(
    lib: &MpvLib,
    handle: *mut MpvHandle,
    gate: &LoadGate,
    stop: &AtomicBool,
    props: &PropCache,
    repaint: &egui::Context,
) {
    while !stop.load(Ordering::Acquire) {
        // SAFETY: the handle outlives this thread (Drop joins it first); the
        // returned event is only read before the next call.
        let ev = unsafe { (lib.wait_event)(handle, 0.5) };
        if ev.is_null() {
            continue;
        }
        // SAFETY: non-null event valid until the next wait_event call.
        match unsafe { (*ev).event_id } {
            MPV_EVENT_SHUTDOWN => return,
            MPV_EVENT_START_FILE => gate.on_start_file(),
            MPV_EVENT_FILE_LOADED => gate.on_file_loaded(),
            MPV_EVENT_COMMAND_REPLY => {
                // SAFETY: plain field of the live event.
                let err = unsafe { (*ev).error };
                if err < 0 && std::env::var_os("CHEVREN_DEBUG").is_some() {
                    eprintln!("gui: mpv command: {}", lib.err(err));
                }
            }
            MPV_EVENT_PROPERTY_CHANGE => {
                // SAFETY: for this event `data` is a `mpv_event_property`
                // valid until the next `wait_event`.
                let (name, value) = unsafe { read_property_event(ev) };
                if let Some(name) = name {
                    let changed = props.set(&name, value);
                    // The position moves with every frame; the rest is news.
                    if changed && name != "time-pos" {
                        repaint.request_repaint();
                    }
                }
            }
            MPV_EVENT_END_FILE => {
                // SAFETY: for this event `data` is a `mpv_event_end_file`
                // (valid until the next `wait_event`), `reason` its first field.
                let reason = unsafe {
                    let d = (*ev).data as *const c_int;
                    (!d.is_null()).then(|| *d)
                };
                if is_load_error(reason) {
                    gate.on_end_file_error();
                } else if ends_load(reason) {
                    gate.on_end_file();
                }
            }
            _ => {}
        }
    }
}

/// Name and value of a property-change event (`None` value: no value now).
///
/// # Safety
/// `ev` is a live `MPV_EVENT_PROPERTY_CHANGE` event.
unsafe fn read_property_event(ev: *const MpvEvent) -> (Option<String>, Option<PropValue>) {
    // SAFETY: per the contract `data` is null or a `mpv_event_property`.
    let p = unsafe { (*ev).data as *const MpvEventProperty };
    if p.is_null() {
        return (None, None);
    }
    // SAFETY: non-null property record; `name` is NUL-terminated.
    let (name, format, data) = unsafe { ((*p).name, (*p).format, (*p).data) };
    if name.is_null() {
        return (None, None);
    }
    // SAFETY: see above.
    let name = unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    let value = if data.is_null() {
        None
    } else {
        // SAFETY: `data` points at a value of `format`.
        match format {
            MPV_FORMAT_DOUBLE => Some(PropValue::Num(unsafe { *(data as *const f64) })),
            MPV_FORMAT_FLAG => Some(PropValue::Flag(unsafe { *(data as *const c_int) } != 0)),
            _ => None,
        }
    };
    (Some(name), value)
}

impl Drop for EmbeddedMpv {
    fn drop(&mut self) {
        self.events_stop.store(true, Ordering::Release);
        // SAFETY: valid handle; wakes the event thread so it sees the flag.
        unsafe { (self.lib.wakeup)(self.handle) };
        if let Some(t) = self
            .events_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = t.join();
        }
        // SAFETY: if `free_render` was not called (it should have been, on the
        // GL thread) free here as a fallback; then the client handle, then the
        // callback context both were holding.
        unsafe {
            self.free_render();
            (self.lib.terminate_destroy)(self.handle);
            drop(Box::from_raw(self.repaint));
        }
    }
}

#[cfg(test)]
mod load_tests {
    use super::{
        MPV_END_FILE_REASON_ERROR, MPV_END_FILE_REASON_REDIRECT, ends_load, is_load_error,
        load_commands, youtube_session_commands,
    };

    #[test]
    fn youtube_session_commands_replace() {
        assert_eq!(
            youtube_session_commands(None),
            [vec!["change-list", "ytdl-raw-options", "clr", ""]]
        );
        assert_eq!(
            youtube_session_commands(Some("cookies=/h/c,d.txt")),
            [
                vec!["change-list", "ytdl-raw-options", "clr", ""],
                vec![
                    "change-list",
                    "ytdl-raw-options",
                    "append",
                    "cookies=/h/c,d.txt"
                ],
            ]
        );
    }

    fn opt(k: &str, v: &str) -> (String, String) {
        (k.into(), v.into())
    }

    #[test]
    fn start_is_a_property_set_before_a_plain_loadfile() {
        let cmds = load_commands("u", &[opt("sub-font-size", "40"), opt("start", "95")]);
        assert_eq!(
            cmds,
            [
                vec!["set", "sub-font-size", "40"],
                vec!["set", "start", "95"],
                vec!["loadfile", "u", "replace"],
            ]
        );
    }

    #[test]
    fn a_load_without_start_clears_the_previous_one() {
        let cmds = load_commands("u", &[]);
        assert_eq!(
            cmds,
            [
                vec!["set", "start", "none"],
                vec!["loadfile", "u", "replace"]
            ]
        );
    }

    #[test]
    fn only_an_error_end_counts_as_a_failed_load() {
        assert!(is_load_error(Some(MPV_END_FILE_REASON_ERROR)));
        for r in [Some(0), Some(2), Some(3), Some(5), None] {
            assert!(!is_load_error(r));
        }
    }

    #[test]
    fn only_a_redirect_leaves_the_awaited_load_standing() {
        assert!(!ends_load(Some(MPV_END_FILE_REASON_REDIRECT)));
        // eof (0), stop (2), quit (3), error (4) and unknown end it.
        for r in [0, 2, 3, 4] {
            assert!(ends_load(Some(r)));
        }
        assert!(ends_load(None));
    }
}
