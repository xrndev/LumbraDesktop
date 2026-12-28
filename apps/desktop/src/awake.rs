//! Lo que se pide al aparato: pantalla encendida mientras se ve un vídeo, giro y salida.

/// Hay que llamarla siempre desde el hilo de la interfaz: Windows lo apunta por hilo.
#[cfg(windows)]
pub fn set(on: bool) {
    #[link(name = "kernel32")]
    unsafe extern "system" { fn SetThreadExecutionState(flags: u32) -> u32; }
    const CONTINUOUS: u32 = 0x8000_0000;
    const SYSTEM: u32 = 1;
    const DISPLAY: u32 = 2;
    // SAFETY: función del sistema sin punteros.
    unsafe { SetThreadExecutionState(if on { CONTINUOUS | SYSTEM | DISPLAY } else { CONTINUOUS }); }
}

#[cfg(target_os = "android")]
pub static HOOK: std::sync::OnceLock<Box<dyn Fn(bool) + Send + Sync>> = std::sync::OnceLock::new();
#[cfg(target_os = "android")]
pub fn set(on: bool) { if let Some(f) = HOOK.get() { f(on) } }

#[cfg(not(any(windows, target_os = "android")))]
pub fn set(_: bool) {}

/// Cómo se quiere la pantalla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// Navegando: como la sujete el usuario y con las barras del sistema.
    Free,
    /// Viendo un vídeo a pantalla completa, tumbado o en vertical.
    Video { wide: bool },
    /// Salir de la aplicación dejándola abierta por detrás.
    Leave,
}
#[cfg(target_os = "android")]
pub static SCREEN: std::sync::OnceLock<Box<dyn Fn(Screen) + Send + Sync>> = std::sync::OnceLock::new();
#[cfg(target_os = "android")]
pub fn screen(to: Screen) { if let Some(f) = SCREEN.get() { f(to) } }
#[cfg(not(target_os = "android"))]
pub fn screen(_: Screen) {}

/// El aparato se maneja con el dedo. Las teles usan las pantallas de mando.
#[cfg(target_os = "android")]
pub static TOUCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "android")]
pub fn touch() -> bool { TOUCH.load(std::sync::atomic::Ordering::Relaxed) }
// Para ver las pantallas de móvil en el ordenador durante las pruebas.
#[cfg(not(target_os = "android"))]
pub fn touch() -> bool { cfg!(feature = "guion") && std::env::var_os("LUMBRA_MOVIL").is_some() }
