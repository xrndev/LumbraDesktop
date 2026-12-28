//! Contexto OpenGL en el que dibuja mpv.
//! En Android la interfaz usa Skia, que recuerda el estado de OpenGL y falla si otro lo cambia: mpv tiene
//! su propio contexto sobre la misma ventana. En el escritorio comparten el de la interfaz.

#[cfg(not(target_os = "android"))]
#[derive(Default)]
pub struct Canvas(());
#[cfg(not(target_os = "android"))]
impl Canvas {
    pub fn with<R>(&mut self, f: impl FnOnce() -> R) -> Option<R> { Some(f()) }
}

#[cfg(target_os = "android")]
pub use android::Canvas;
#[cfg(target_os = "android")]
mod android {
    use std::ffi::c_void;
    use std::ptr;
    type P = *mut c_void;
    #[link(name = "EGL")]
    unsafe extern "C" {
        fn eglGetCurrentDisplay() -> P;
        fn eglGetCurrentContext() -> P;
        fn eglGetCurrentSurface(which: i32) -> P;
        fn eglQueryContext(display: P, context: P, name: i32, value: *mut i32) -> u32;
        fn eglChooseConfig(display: P, wanted: *const i32, out: *mut P, size: i32, found: *mut i32) -> u32;
        fn eglCreateContext(display: P, config: P, share: P, attributes: *const i32) -> P;
        fn eglMakeCurrent(display: P, draw: P, read: P, context: P) -> u32;
        fn eglDestroyContext(display: P, context: P) -> u32;
    }
    const DRAW: i32 = 0x3059;
    const READ: i32 = 0x305A;
    const CONFIG_ID: i32 = 0x3028;
    const VERSION: i32 = 0x3098;
    const END: i32 = 0x3038;

    #[derive(Default)]
    pub struct Canvas(Option<(P, P)>);
    impl Canvas {
        /// Ejecuta `f` con el contexto de mpv y devuelve el suyo a la interfaz. Hay que llamarlo mientras ella dibuja.
        pub fn with<R>(&mut self, f: impl FnOnce() -> R) -> Option<R> {
            // SAFETY: solo se usan el contexto y la ventana activos en este hilo, que siguen vivos durante la llamada.
            unsafe {
                let (display, ui, draw, read) = (eglGetCurrentDisplay(), eglGetCurrentContext(), eglGetCurrentSurface(DRAW), eglGetCurrentSurface(READ));
                if ui.is_null() { return None }
                if self.0.is_none() {
                    // Mismo formato que la ventana, o no se podría dibujar en ella.
                    let (mut id, mut config, mut found) = (0, ptr::null_mut(), 0);
                    if eglQueryContext(display, ui, CONFIG_ID, &mut id) == 0 || eglChooseConfig(display, [CONFIG_ID, id, END].as_ptr(), &mut config, 1, &mut found) == 0 || found < 1 { return None }
                    let own = eglCreateContext(display, config, ptr::null_mut(), [VERSION, 3, END].as_ptr());
                    if own.is_null() { return None }
                    self.0 = Some((display, own));
                }
                if eglMakeCurrent(display, draw, read, self.0?.1) == 0 { return None }
                let r = f();
                eglMakeCurrent(display, draw, read, ui);
                Some(r)
            }
        }
    }
    impl Drop for Canvas {
        // SAFETY: el contexto es nuestro y no está activo fuera de `with`.
        fn drop(&mut self) { if let Some((display, own)) = self.0 { unsafe { eglDestroyContext(display, own); } } }
    }
}
