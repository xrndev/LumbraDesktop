//! Dibuja en Android con FemtoVG, como en Windows, en lugar de con Skia, que no se publica para procesadores de 32 bits.
//! `scripts/android.sh` lo mete en su copia de i-slint-backend-android-activity. Ofrece lo que aquella usa de `SkiaRenderer`.
use crate::ndk;
use i_slint_core::api::{PhysicalSize, PlatformError};
use i_slint_renderer_femtovg::opengl::OpenGLInterface;
use i_slint_renderer_femtovg::{FemtoVGOpenGLRenderer, FemtoVGOpenGLRendererExt, FemtoVGRendererExt};
use std::ffi::{CStr, c_char, c_void};
use std::num::NonZeroU32;

type Handle = *mut c_void;
type Failure = Box<dyn std::error::Error + Send + Sync>;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetDisplay(native: Handle) -> Handle;
    fn eglInitialize(display: Handle, major: *mut i32, minor: *mut i32) -> u32;
    fn eglChooseConfig(display: Handle, attributes: *const i32, configs: *mut Handle, size: i32, count: *mut i32) -> u32;
    fn eglCreateWindowSurface(display: Handle, config: Handle, window: Handle, attributes: *const i32) -> Handle;
    fn eglCreateContext(display: Handle, config: Handle, share: Handle, attributes: *const i32) -> Handle;
    fn eglMakeCurrent(display: Handle, draw: Handle, read: Handle, context: Handle) -> u32;
    fn eglGetCurrentContext() -> Handle;
    fn eglSwapBuffers(display: Handle, surface: Handle) -> u32;
    fn eglDestroySurface(display: Handle, surface: Handle) -> u32;
    fn eglDestroyContext(display: Handle, context: Handle) -> u32;
    fn eglGetProcAddress(name: *const c_char) -> *const c_void;
    fn eglGetError() -> i32;
}

struct Egl { display: Handle, surface: Handle, context: Handle, _window: ndk::native_window::NativeWindow }

fn failed(what: &str) -> String { format!("{what}: EGL 0x{:x}", unsafe { eglGetError() }) }

impl Egl {
    fn new(window: ndk::native_window::NativeWindow) -> Result<Self, String> {
        const NONE: i32 = 0x3038;
        // Rojo, verde, azul y transparencia de 8 bits, y plantilla, que FemtoVG necesita para rellenar formas. GLES 2 o más.
        let wanted = [0x3024, 8, 0x3023, 8, 0x3022, 8, 0x3021, 8, 0x3026, 8, 0x3040, 4, 0x3033, 4, NONE];
        let null = std::ptr::null_mut();
        unsafe {
            let display = eglGetDisplay(null);
            if display.is_null() || eglInitialize(display, null.cast(), null.cast()) == 0 { return Err(failed("pantalla")) }
            let (mut config, mut count) = (null, 0);
            if eglChooseConfig(display, wanted.as_ptr(), &mut config, 1, &mut count) == 0 || count == 0 { return Err(failed("formato")) }
            let surface = eglCreateWindowSurface(display, config, window.ptr().as_ptr().cast(), std::ptr::null());
            if surface.is_null() { return Err(failed("superficie")) }
            // La versión 3 si la hay; los aparatos más viejos solo tienen la 2.
            let context = [3, 2].into_iter().map(|v| eglCreateContext(display, config, null, [0x3098, v, NONE].as_ptr())).find(|c| !c.is_null());
            let Some(context) = context else { let e = failed("contexto"); eglDestroySurface(display, surface); return Err(e) };
            Ok(Self { display, surface, context, _window: window })
        }
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        let null = std::ptr::null_mut();
        unsafe {
            eglMakeCurrent(self.display, null, null, null);
            eglDestroySurface(self.display, self.surface);
            eglDestroyContext(self.display, self.context);
        }
    }
}

unsafe impl OpenGLInterface for Egl {
    fn ensure_current(&self) -> Result<(), Failure> {
        unsafe {
            if eglGetCurrentContext() == self.context || eglMakeCurrent(self.display, self.surface, self.surface, self.context) != 0 { return Ok(()) }
        }
        Err(failed("activar").into())
    }
    fn swap_buffers(&self) -> Result<(), Failure> {
        if unsafe { eglSwapBuffers(self.display, self.surface) } != 0 { Ok(()) } else { Err(failed("mostrar").into()) }
    }
    fn resize(&self, _: NonZeroU32, _: NonZeroU32) -> Result<(), Failure> { Ok(()) }
    fn get_proc_address(&self, name: &CStr) -> *const c_void { unsafe { eglGetProcAddress(name.as_ptr()) } }
}

pub struct Renderer(FemtoVGOpenGLRenderer);

impl Renderer {
    pub fn new() -> Self { Self(FemtoVGOpenGLRenderer::new_suspended()) }
    pub fn inner(&self) -> &FemtoVGOpenGLRenderer { &self.0 }
    pub fn open(&self, window: ndk::native_window::NativeWindow) -> Result<(), PlatformError> {
        let egl = Egl::new(window)?;
        egl.ensure_current()?;
        self.0.set_opengl_context(egl)
    }
    pub fn suspend(&self) -> Result<(), PlatformError> { self.0.clear_graphics_context() }
    pub fn free_gpu_resources(&self) {}
    pub fn render_transformed(&self, angle: f32, translation: (f32, f32), size: PhysicalSize) -> Result<(), PlatformError> {
        self.0.render_transformed(angle, translation, size).map(|_| ())
    }
}
