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

/// Lo que se está viendo, para los controles de fuera de la aplicación.
#[derive(Debug, Clone)]
pub struct Now { pub title: String, pub paused: bool, pub position: f64, pub duration: f64, pub speed: f64, pub next: bool }
/// Lo que se pide desde ellos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Order { Play, Pause, Next, Forward, Back, Seek(f64) }
/// Desde cualquier hilo.
pub fn order(o: Order) { let _ = slint::invoke_from_event_loop(move || crate::app::with(|a| a.obey(o))); }

/// Lo que solo existe en Android; lo pone su arranque.
pub trait Device: Send + Sync {
    fn keep_on(&self, on: bool);
    fn screen(&self, to: Screen);
    /// Ventana flotante. `auto`: aparece sola al salir de la aplicación. `now`: aparece ya.
    fn float(&self, auto: bool, now: bool, size: (i32, i32));
    /// De 0 a 1.
    fn level(&self, what: Level) -> f32;
    fn set_level(&self, what: Level, to: f32);
    /// Arranca el servicio de descargas, que sigue aunque se cierre la aplicación.
    fn download(&self);
    fn playing(&self, now: Option<Now>);
    /// Avisos de episodios nuevos con la aplicación cerrada. `ask`: pedir permiso si falta.
    fn notices(&self, on: bool, ask: bool);
    /// Voces más altas y golpes más bajos en el sonido del reproductor.
    fn night(&self, on: bool);
    /// Sesión de sonido con la que debe abrirse el reproductor para que el modo noche le llegue.
    fn session(&self) -> i32;
    /// Vuelve a pintar el widget con lo escrito en su carpeta.
    fn widget(&self);
    /// Instala una versión nueva ya comprobada.
    fn install(&self, path: &str);
    /// Abre la cámara para leer el código de otro equipo. `help`: qué se le dice al usuario.
    fn scan(&self, help: &str);
    fn share(&self, text: &str);
    /// Deja elegir un fichero; una copia llega a `picked`.
    fn pick(&self);
    /// Fotogramas por segundo que conviene a la pantalla; cero, los de siempre.
    fn rate(&self, fps: f32);
    /// Nombre del aparato, para reconocerlo desde otro.
    fn name(&self) -> String;
    /// Hay con qué dictar.
    fn can_listen(&self) -> bool;
    /// Escucha una búsqueda. `language`: como "es-ES".
    fn listen(&self, language: &str);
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
#[cfg(target_os = "android")]
pub fn set(on: bool) { with(|d| d.keep_on(on)) }
/// En Linux y macOS lo hace un programa del sistema, que termina solo si Lumbra se cierra.
#[cfg(not(any(windows, target_os = "android")))]
pub fn set(on: bool) {
    static HELPER: std::sync::Mutex<Option<std::process::Child>> = std::sync::Mutex::new(None);
    let mut held = HELPER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if on == held.is_some() { return }
    if let Some(mut c) = held.take() { let _ = c.kill(); let _ = c.wait(); return }
    let id = std::process::id().to_string();
    let args: Vec<&str> = if cfg!(target_os = "macos") { vec!["caffeinate", "-d", "-w", &id] } else { vec!["systemd-inhibit", "--what=idle", "--who=Lumbra", "--why=Lumbra", "tail", "-f", "/dev/null", "--pid", &id] };
    *held = std::process::Command::new(args[0]).args(&args[1..]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().ok();
}

// En una tele no hay nada que girar ni barras que esconder.
pub fn screen(to: Screen) { if touch() { with(|d| d.screen(to)) } }
pub fn float(auto: bool, now: bool, size: (i32, i32)) { if touch() { with(|d| d.float(auto, now, size)) } }
pub fn level(what: Level) -> f32 { DEVICE.get().map_or(0.5, |d| d.level(what)) }
pub fn set_level(what: Level, to: f32) { with(|d| d.set_level(what, to)) }
#[cfg(target_os = "android")]
pub fn download() { with(|d| d.download()) }
#[cfg(target_os = "android")]
pub fn notices(on: bool, ask: bool) { with(|d| d.notices(on, ask)) }
#[cfg(target_os = "android")]
pub fn install(path: &str) { with(|d| d.install(path)) }
pub fn night(on: bool) { with(|d| d.night(on)) }
pub fn session() -> Option<i32> { DEVICE.get().map(|d| d.session()).filter(|s| *s > 0) }
pub fn widget() { with(|d| d.widget()) }
/// Lo pulsado en el widget, hasta que la aplicación pueda abrirlo.
static WANTED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// Desde cualquier hilo, también antes de que empiece la aplicación.
pub fn open(line: &str) {
    if let Ok(mut w) = WANTED.lock() { *w = Some(line.into()) }
    let _ = slint::invoke_from_event_loop(|| crate::app::with(|a| a.open_wanted()));
}
pub fn wanted() -> Option<String> { WANTED.lock().ok()?.take() }
pub fn scan(help: &str) { with(|d| d.scan(help)) }
#[cfg(target_os = "android")]
pub fn pick() { with(|d| d.pick()) }
#[cfg(not(windows))]
pub fn rate(fps: f32) { with(|d| d.rate(fps)) }
/// La copia de lo elegido con `pick`. Desde cualquier hilo.
pub fn picked(path: &str) { let path = std::path::PathBuf::from(path); let _ = slint::invoke_from_event_loop(move || crate::app::with(|a| a.import_file(path, true))); }
/// Fuera de Android, el del equipo.
pub fn name() -> String {
    DEVICE.get().map(|d| d.name()).or_else(|| std::env::var("COMPUTERNAME").ok()).or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Lumbra".into())
}
pub fn share(text: &str) { with(|d| d.share(text)) }
pub fn can_listen() -> bool { DEVICE.get().is_some_and(|d| d.can_listen()) }
pub fn listen(language: &str) { with(|d| d.listen(language)) }
/// Lo que ha entendido el micrófono. Desde cualquier hilo.
pub fn heard(text: &str) { let text = text.to_string(); let _ = slint::invoke_from_event_loop(move || crate::app::with(|a| a.heard(&text))); }
/// Lo que ha leído la cámara. Verdadero si es un código de Lumbra. Desde cualquier hilo.
pub fn scanned(text: &str) -> bool {
    if lumbra_core::transfer::from_qr(text).is_none() { return false }
    let text = text.to_string();
    let _ = slint::invoke_from_event_loop(move || crate::app::with(|a| a.scanned(&text)));
    true
}
pub fn playing(now: Option<Now>) { with(|d| d.playing(now)) }

/// El aparato se maneja con el dedo. Las teles usan las pantallas de mando.
pub static TOUCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn touch() -> bool {
    // Para ver las pantallas de móvil en el ordenador durante las pruebas.
    cfg!(feature = "guion") && std::env::var_os("LUMBRA_MOVIL").is_some() || TOUCH.load(std::sync::atomic::Ordering::Relaxed)
}
