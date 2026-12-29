//! Envoltorio seguro y mínimo de libmpv: control del reproductor y dibujo por OpenGL.
mod ffi;

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

#[derive(Debug)]
pub enum Error {
    Library(String),
    Mpv(String),
    InvalidText,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Library(e) => write!(f, "no se pudo cargar libmpv: {e}"),
            Self::Mpv(e) => write!(f, "mpv: {e}"),
            Self::InvalidText => write!(f, "texto con un byte nulo"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    FileLoaded,
    /// `Some` si terminó por un error de reproducción.
    EndFile { finished: bool, error: Option<String> },
    Position(f64),
    Duration(f64),
    Paused(bool),
    Buffering(bool),
    TracksChanged,
}

/// Rutas donde se busca libmpv, en orden.
pub fn library_candidates() -> Vec<PathBuf> {
    // Ubuntu 22.04 aún trae la primera versión, que vale igual.
    let names: &[&str] = if cfg!(windows) { &["libmpv-2.dll"] } else if cfg!(target_os = "macos") { &["libmpv.2.dylib"] } else if cfg!(target_os = "android") { &["libmpv.so"] } else { &["libmpv.so.2", "libmpv.so.1"] };
    let mut out = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        out.extend(names.iter().map(|n| dir.join(n)));
    }
    #[cfg(debug_assertions)]
    {
        out.extend(names.iter().map(|n| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libmpv").join(n)));
    }
    if !cfg!(windows) {
        out.extend(names.iter().map(PathBuf::from));
    }
    out
}

struct Core {
    api: ffi::Api,
    handle: ffi::Handle,
    quit: AtomicBool,
}
// SAFETY: la API de cliente de mpv es segura entre hilos; solo `wait_event` exige un único hilo.
unsafe impl Send for Core {}
unsafe impl Sync for Core {}

impl Core {
    fn check(&self, code: c_int) -> Result<()> {
        if code >= 0 { Ok(()) } else { Err(Error::Mpv(self.message(code))) }
    }
    fn message(&self, code: c_int) -> String {
        unsafe { CStr::from_ptr((self.api.error_string)(code)) }.to_string_lossy().into_owned()
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        unsafe { (self.api.terminate_destroy)(self.handle) }
    }
}

fn c(s: &str) -> Result<CString> {
    CString::new(s).map_err(|_| Error::InvalidText)
}

pub struct Player {
    core: Arc<Core>,
    events: Option<JoinHandle<()>>,
}

impl Player {
    /// `on_event` se llama desde un hilo propio.
    pub fn new(options: &[(&str, &str)], on_event: impl FnMut(Event) + Send + 'static) -> Result<Self> {
        let mut last = "no se ha encontrado la biblioteca".to_string();
        let api = library_candidates()
            .into_iter()
            .filter(|p| p.exists() || p.parent() == Some(Path::new("")))
            .find_map(|p| unsafe { ffi::Api::load(&p) }.map_err(|e| last = e.to_string()).ok())
            .ok_or(Error::Library(last))?;
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err(Error::Mpv("mpv_create devolvió nulo".into()));
        }
        let core = Arc::new(Core { api, handle, quit: AtomicBool::new(false) });
        for (k, v) in [("vo", "libmpv"), ("terminal", "no"), ("config", "no"), ("ytdl", "no"), ("osc", "no"), ("input-default-bindings", "no")]
            .iter()
            .chain(options)
        {
            let (k, v) = (c(k)?, c(v)?);
            core.check(unsafe { (core.api.set_option_string)(handle, k.as_ptr(), v.as_ptr()) })?;
        }
        core.check(unsafe { (core.api.initialize)(handle) })?;
        for (name, format) in [
            (c"time-pos", ffi::FORMAT_DOUBLE),
            (c"duration", ffi::FORMAT_DOUBLE),
            (c"pause", ffi::FORMAT_FLAG),
            (c"paused-for-cache", ffi::FORMAT_FLAG),
            (c"track-list", 0),
        ] {
            core.check(unsafe { (core.api.observe_property)(handle, 0, name.as_ptr(), format) })?;
        }
        let shared = core.clone();
        let events = std::thread::Builder::new()
            .name("mpv-eventos".into())
            .spawn(move || event_loop(&shared, on_event))
            .map_err(|e| Error::Library(e.to_string()))?;
        Ok(Self { core, events: Some(events) })
    }

    pub fn command(&self, args: &[&str]) -> Result<()> {
        let owned = args.iter().map(|a| c(a)).collect::<Result<Vec<_>>>()?;
        let mut raw: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
        raw.push(ptr::null());
        self.core.check(unsafe { (self.core.api.command)(self.core.handle, raw.as_ptr()) })
    }
    /// Como `command`, sin esperar a que termine. Para órdenes que usan la red.
    pub fn command_async(&self, args: &[&str]) -> Result<()> {
        let owned = args.iter().map(|a| c(a)).collect::<Result<Vec<_>>>()?;
        let mut raw: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
        raw.push(ptr::null());
        self.core.check(unsafe { (self.core.api.command_async)(self.core.handle, 0, raw.as_ptr()) })
    }
    pub fn load(&self, url: &str) -> Result<()> {
        self.command(&["loadfile", url, "replace"])
    }
    pub fn stop(&self) -> Result<()> {
        self.command(&["stop"])
    }
    pub fn seek_by(&self, seconds: f64) -> Result<()> {
        self.command(&["seek", &seconds.to_string(), "relative"])
    }
    pub fn seek_to(&self, seconds: f64) -> Result<()> {
        self.command(&["seek", &seconds.to_string(), "absolute"])
    }
    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        let (n, v) = (c(name)?, c(value)?);
        self.core.check(unsafe { (self.core.api.set_property_string)(self.core.handle, n.as_ptr(), v.as_ptr()) })
    }
    pub fn get(&self, name: &str) -> Option<String> {
        let n = c(name).ok()?;
        unsafe {
            let raw = (self.core.api.get_property_string)(self.core.handle, n.as_ptr());
            if raw.is_null() {
                return None;
            }
            let value = CStr::from_ptr(raw).to_string_lossy().into_owned();
            (self.core.api.free)(raw.cast());
            Some(value)
        }
    }

    /// Crea el dibujante. Debe llamarse, usarse y soltarse con el contexto OpenGL activo.
    /// `on_frame` se llama desde un hilo de mpv y no debe llamar a mpv.
    pub fn renderer(
        &self,
        get_proc: &dyn Fn(&CStr) -> *const c_void,
        on_frame: impl Fn() + Send + Sync + 'static,
    ) -> Result<Renderer> {
        type Loader<'a> = &'a dyn Fn(&CStr) -> *const c_void;
        unsafe extern "C" fn proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
            unsafe { (*(ctx as *const Loader))(CStr::from_ptr(name)).cast_mut() }
        }
        unsafe extern "C" fn updated(ctx: *mut c_void) {
            unsafe { (*(ctx as *const Callback))() }
        }
        let loader: Loader = get_proc;
        let mut init = ffi::OpenGlInit { get_proc_address: proc_address, ctx: (&raw const loader).cast_mut().cast() };
        let mut params = [
            ffi::RenderParam { kind: ffi::RENDER_API_TYPE, data: c"opengl".as_ptr().cast_mut().cast() },
            ffi::RenderParam { kind: ffi::RENDER_OPENGL_INIT, data: (&raw mut init).cast() },
            ffi::RenderParam { kind: 0, data: ptr::null_mut() },
        ];
        let mut ctx = ptr::null_mut();
        let api = &self.core.api;
        self.core.check(unsafe { (api.render_create)(&mut ctx, self.core.handle, params.as_mut_ptr()) })?;
        let callback: Box<Callback> = Box::new(Box::new(on_frame));
        unsafe { (api.render_set_update)(ctx, Some(updated), (&raw const *callback).cast_mut().cast()) };
        Ok(Renderer { core: self.core.clone(), ctx, _callback: callback })
    }
}

impl Player {
    /// Dibujante sin tarjeta gráfica, para sacar imágenes sueltas.
    pub fn software(&self) -> Result<Software> {
        let mut params = [ffi::RenderParam { kind: ffi::RENDER_API_TYPE, data: c"sw".as_ptr().cast_mut().cast() }, ffi::RenderParam { kind: 0, data: ptr::null_mut() }];
        let mut ctx = ptr::null_mut();
        // SAFETY: los parámetros viven durante la llamada.
        self.core.check(unsafe { (self.core.api.render_create)(&mut ctx, self.core.handle, params.as_mut_ptr()) })?;
        Ok(Software { core: self.core.clone(), ctx })
    }
}
pub struct Software { core: Arc<Core>, ctx: ffi::RenderCtx }
impl Software {
    pub fn has_new_frame(&self) -> bool { unsafe { (self.core.api.render_update)(self.ctx) & 1 != 0 } }
    /// `out`: cuatro bytes por punto, rojo, verde, azul y uno sin usar.
    pub fn draw(&self, width: u32, height: u32, out: &mut [u8]) -> Result<()> {
        assert!(out.len() >= width as usize * height as usize * 4);
        let mut size = [width as c_int, height as c_int];
        let mut stride = width as usize * 4;
        let mut params = [
            ffi::RenderParam { kind: ffi::RENDER_SW_SIZE, data: (&raw mut size).cast() },
            ffi::RenderParam { kind: ffi::RENDER_SW_FORMAT, data: c"rgb0".as_ptr().cast_mut().cast() },
            ffi::RenderParam { kind: ffi::RENDER_SW_STRIDE, data: (&raw mut stride).cast() },
            ffi::RenderParam { kind: ffi::RENDER_SW_POINTER, data: out.as_mut_ptr().cast() },
            ffi::RenderParam { kind: 0, data: ptr::null_mut() },
        ];
        // SAFETY: `out` tiene sitio para `height` filas de `stride` bytes, comprobado arriba.
        self.core.check(unsafe { (self.core.api.render)(self.ctx, params.as_mut_ptr()) })
    }
}
impl Drop for Software { fn drop(&mut self) { unsafe { (self.core.api.render_free)(self.ctx) } } }

impl Drop for Player {
    fn drop(&mut self) {
        self.core.quit.store(true, Ordering::Release);
        unsafe { (self.core.api.wakeup)(self.core.handle) };
        if let Some(t) = self.events.take() {
            let _ = t.join();
        }
    }
}

fn event_loop(core: &Core, mut on_event: impl FnMut(Event)) {
    while !core.quit.load(Ordering::Acquire) {
        // SAFETY: este es el único hilo que llama a wait_event; los datos valen hasta la siguiente llamada.
        let event = unsafe { &*(core.api.wait_event)(core.handle, -1.0) };
        let out = match event.event_id {
            ffi::EVENT_SHUTDOWN => return,
            ffi::EVENT_FILE_LOADED => Some(Event::FileLoaded),
            ffi::EVENT_END_FILE => {
                let end = unsafe { &*(event.data as *const ffi::EventEndFile) };
                Some(Event::EndFile { finished: end.reason == 0, error: (end.reason == 4).then(|| core.message(end.error)) })
            }
            ffi::EVENT_PROPERTY_CHANGE => unsafe { property(&*(event.data as *const ffi::EventProperty)) },
            _ => None,
        };
        if let Some(e) = out {
            on_event(e);
        }
    }
}

unsafe fn property(p: &ffi::EventProperty) -> Option<Event> {
    let name = unsafe { CStr::from_ptr(p.name) }.to_bytes();
    if name == b"track-list" {
        return Some(Event::TracksChanged);
    }
    if p.data.is_null() {
        return None;
    }
    match p.format {
        ffi::FORMAT_DOUBLE => {
            let v = unsafe { *(p.data as *const f64) };
            match name {
                b"time-pos" => Some(Event::Position(v)),
                b"duration" => Some(Event::Duration(v)),
                _ => None,
            }
        }
        ffi::FORMAT_FLAG => {
            let v = unsafe { *(p.data as *const c_int) } != 0;
            match name {
                b"pause" => Some(Event::Paused(v)),
                b"paused-for-cache" => Some(Event::Buffering(v)),
                _ => None,
            }
        }
        _ => None,
    }
}

type Callback = Box<dyn Fn() + Send + Sync>;

pub struct Renderer {
    core: Arc<Core>,
    ctx: ffi::RenderCtx,
    _callback: Box<Callback>,
}
impl Renderer {
    /// Devuelve si hay un fotograma nuevo que dibujar.
    pub fn has_new_frame(&self) -> bool {
        unsafe { (self.core.api.render_update)(self.ctx) & 1 != 0 }
    }
    pub fn draw(&self, fbo: i32, width: u32, height: u32) -> Result<()> {
        let mut target = ffi::OpenGlFbo { fbo, w: width as c_int, h: height as c_int, internal_format: 0 };
        let (mut flip, mut block): (c_int, c_int) = (1, 0);
        let mut params = [
            ffi::RenderParam { kind: ffi::RENDER_OPENGL_FBO, data: (&raw mut target).cast() },
            ffi::RenderParam { kind: ffi::RENDER_FLIP_Y, data: (&raw mut flip).cast() },
            ffi::RenderParam { kind: ffi::RENDER_BLOCK_FOR_TARGET, data: (&raw mut block).cast() },
            ffi::RenderParam { kind: 0, data: ptr::null_mut() },
        ];
        self.core.check(unsafe { (self.core.api.render)(self.ctx, params.as_mut_ptr()) })
    }
    pub fn report_swap(&self) {
        unsafe { (self.core.api.render_report_swap)(self.ctx) }
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            (self.core.api.render_set_update)(self.ctx, None, ptr::null_mut());
            (self.core.api.render_free)(self.ctx);
        }
    }
}
