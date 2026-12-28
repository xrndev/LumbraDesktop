//! Subconjunto de la API C de libmpv (client.h, render.h, render_gl.h), cargado en tiempo de ejecución.
use std::ffi::{c_char, c_double, c_int, c_void};

pub type Handle = *mut c_void;
pub type RenderCtx = *mut c_void;

pub const FORMAT_FLAG: c_int = 3;
pub const FORMAT_DOUBLE: c_int = 5;

pub const EVENT_SHUTDOWN: c_int = 1;
pub const EVENT_END_FILE: c_int = 7;
pub const EVENT_FILE_LOADED: c_int = 8;
pub const EVENT_PROPERTY_CHANGE: c_int = 22;

pub const RENDER_API_TYPE: c_int = 1;
pub const RENDER_OPENGL_INIT: c_int = 2;
pub const RENDER_OPENGL_FBO: c_int = 3;
pub const RENDER_FLIP_Y: c_int = 4;
pub const RENDER_BLOCK_FOR_TARGET: c_int = 12;
pub const RENDER_SW_SIZE: c_int = 17;
pub const RENDER_SW_FORMAT: c_int = 18;
pub const RENDER_SW_STRIDE: c_int = 19;
pub const RENDER_SW_POINTER: c_int = 20;

#[repr(C)]
pub struct Event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}
#[repr(C)]
pub struct EventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}
#[repr(C)]
pub struct EventEndFile {
    pub reason: c_int,
    pub error: c_int,
}
#[repr(C)]
pub struct RenderParam {
    pub kind: c_int,
    pub data: *mut c_void,
}
#[repr(C)]
pub struct OpenGlInit {
    pub get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    pub ctx: *mut c_void,
}
#[repr(C)]
pub struct OpenGlFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

macro_rules! api {
    ($($field:ident = $sym:literal : fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        pub struct Api {
            $(pub $field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            _lib: libloading::Library,
        }
        impl Api {
            /// # Safety
            /// `path` debe ser una libmpv con API de cliente 2.x.
            pub unsafe fn load(path: &std::path::Path) -> Result<Self, libloading::Error> {
                unsafe {
                    let lib = libloading::Library::new(path)?;
                    Ok(Self { $($field: *lib.get($sym)?,)* _lib: lib })
                }
            }
        }
    };
}

api! {
    create = b"mpv_create\0": fn() -> Handle;
    initialize = b"mpv_initialize\0": fn(Handle) -> c_int;
    terminate_destroy = b"mpv_terminate_destroy\0": fn(Handle);
    error_string = b"mpv_error_string\0": fn(c_int) -> *const c_char;
    free = b"mpv_free\0": fn(*mut c_void);
    command = b"mpv_command\0": fn(Handle, *const *const c_char) -> c_int;
    command_async = b"mpv_command_async\0": fn(Handle, u64, *const *const c_char) -> c_int;
    set_option_string = b"mpv_set_option_string\0": fn(Handle, *const c_char, *const c_char) -> c_int;
    set_property_string = b"mpv_set_property_string\0": fn(Handle, *const c_char, *const c_char) -> c_int;
    get_property_string = b"mpv_get_property_string\0": fn(Handle, *const c_char) -> *mut c_char;
    observe_property = b"mpv_observe_property\0": fn(Handle, u64, *const c_char, c_int) -> c_int;
    wait_event = b"mpv_wait_event\0": fn(Handle, c_double) -> *mut Event;
    wakeup = b"mpv_wakeup\0": fn(Handle);
    render_create = b"mpv_render_context_create\0": fn(*mut RenderCtx, Handle, *mut RenderParam) -> c_int;
    render_set_update = b"mpv_render_context_set_update_callback\0": fn(RenderCtx, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void);
    render_update = b"mpv_render_context_update\0": fn(RenderCtx) -> u64;
    render = b"mpv_render_context_render\0": fn(RenderCtx, *mut RenderParam) -> c_int;
    render_report_swap = b"mpv_render_context_report_swap\0": fn(RenderCtx);
    render_free = b"mpv_render_context_free\0": fn(RenderCtx);
}
