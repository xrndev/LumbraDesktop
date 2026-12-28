//! Lo que se pide al aparato: pantalla encendida, giro, brillo, ventana flotante y avisos.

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level { Brightness, Volume }

/// Lo que solo existe en Android; lo pone su arranque.
pub trait Device: Send + Sync {
    fn keep_on(&self, on: bool);
    fn screen(&self, to: Screen);
    /// Ventana flotante. `auto`: aparece sola al salir de la aplicación. `now`: aparece ya.
    fn float(&self, auto: bool, now: bool, size: (i32, i32));
    /// De 0 a 1.
    fn level(&self, what: Level) -> f32;
    fn set_level(&self, what: Level, to: f32);
    /// Aviso de la descarga en marcha: título, detalle y tanto por ciento. Mientras está, Android no corta la aplicación.
    fn download(&self, now: Option<(&str, &str, i32)>);
}
pub static DEVICE: std::sync::OnceLock<Box<dyn Device>> = std::sync::OnceLock::new();
fn with(f: impl FnOnce(&dyn Device)) { if let Some(d) = DEVICE.get() { f(&**d) } }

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
#[cfg(not(windows))]
pub fn set(on: bool) { with(|d| d.keep_on(on)) }

// En una tele no hay nada que girar ni barras que esconder.
pub fn screen(to: Screen) { if touch() { with(|d| d.screen(to)) } }
pub fn float(auto: bool, now: bool, size: (i32, i32)) { if touch() { with(|d| d.float(auto, now, size)) } }
pub fn level(what: Level) -> f32 { DEVICE.get().map_or(0.5, |d| d.level(what)) }
pub fn set_level(what: Level, to: f32) { with(|d| d.set_level(what, to)) }
pub fn download(now: Option<(&str, &str, i32)>) { with(|d| d.download(now)) }

/// El aparato se maneja con el dedo. Las teles usan las pantallas de mando.
pub static TOUCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn touch() -> bool {
    // Para ver las pantallas de móvil en el ordenador durante las pruebas.
    cfg!(feature = "guion") && std::env::var_os("LUMBRA_MOVIL").is_some() || TOUCH.load(std::sync::atomic::Ordering::Relaxed)
}
