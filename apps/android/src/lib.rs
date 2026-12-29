//! Arranque de Lumbra en Android. Todo lo demás es la misma aplicación que en el escritorio.
#![cfg(target_os = "android")]
use slint::android::{AndroidApp, android_activity::WindowManagerFlags};
use jni::objects::{JByteArray, JClass, JObject, JObjectArray, JString};
use jni::{EnvUnowned, jni_sig, jni_str};
use lumbra_desktop::device::{self, Device, Level, Now, Order, Screen};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use slint::android::android_activity::ndk::configuration::{Touchscreen, UiModeType};
use std::ffi::{c_int, c_void};

/// Da a FFmpeg acceso a la máquina Java, que necesita para usar el decodificador del aparato.
fn give_java(app: &AndroidApp) -> Result<(), libloading::Error> {
    // SAFETY: firma de `av_jni_set_java_vm` en libavcodec/jni.h; el puntero vive tanto como el proceso.
    unsafe {
        let lib = libloading::Library::new("libavcodec.so")?;
        let set = lib.get::<unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int>(b"av_jni_set_java_vm\0")?;
        set(app.vm_as_ptr(), std::ptr::null_mut());
        // Debe seguir cargada mientras funcione la aplicación.
        std::mem::forget(lib);
    }
    Ok(())
}

/// Dice a los subtítulos dónde están las letras del aparato: sin esto no se dibujan.
fn give_fonts(dir: &std::path::Path) -> std::io::Result<()> {
    let file = dir.join("letras.conf");
    std::fs::create_dir_all(dir)?;
    std::fs::write(&file, format!(r#"<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
<dir>/system/fonts</dir>
<cachedir>{}</cachedir>
<alias binding="same"><family>sans-serif</family><prefer><family>Roboto</family><family>Noto Sans</family></prefer></alias>
</fontconfig>
"#, dir.join("letras").display()))?;
    // SAFETY: se llama antes de crear ningún hilo.
    unsafe { std::env::set_var("FONTCONFIG_FILE", &file) }
    Ok(())
}

type Java<'a, 'b> = (&'a mut jni::Env<'b>, &'a JClass<'b>, &'a JObject<'b>);

/// Llama a `java/app/lumbra/Movil.java` desde este hilo.
fn java<R: Default>(app: &AndroidApp, f: impl for<'a, 'b> FnOnce(Java<'a, 'b>) -> jni::errors::Result<R>) -> R {
    // SAFETY: la máquina Java y la actividad siguen vivas mientras lo esté `AndroidApp`.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<R> {
        let raw = app.activity_as_ptr().cast();
        // SAFETY: referencia global de la actividad, prestada durante la llamada; aquí solo se copia.
        let activity = unsafe { env.as_cast_raw::<jni::refs::Global<JObject>>(&raw)? };
        let activity = env.new_local_ref(activity.as_ref())?;
        // Un hilo de Rust no encuentra las clases de la aplicación por su nombre: hay que pedirlas a su cargador.
        let loader = env.call_method(&activity, jni_str!("getClassLoader"), jni_sig!("()Ljava/lang/ClassLoader;"), &[])?.l()?;
        let name = JString::new(env, "app.lumbra.Movil")?;
        let class = env.call_method(&loader, jni_str!("loadClass"), jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"), &[(&name).into()])?.l()?;
        let class = env.cast_local::<JClass>(class)?;
        f((env, &class, &activity))
    }).unwrap_or_else(|e| { eprintln!("java: {e}"); R::default() })
}

/// La actividad y la sesión de sonido del reproductor.
struct Phone(AndroidApp, std::sync::OnceLock<i32>);
impl Phone {
    /// Lo mismo, pero en el hilo principal de Java.
    fn later(&self, f: impl for<'a, 'b> FnOnce(Java<'a, 'b>) -> jni::errors::Result<()> + Send + 'static) {
        let app = self.0.clone();
        self.0.run_on_java_main_thread(Box::new(move || java(&app, f)));
    }
}
impl Phone {
    /// Método de `Movil` que recibe la actividad y un texto.
    fn with_text(&self, method: &str, text: &str) {
        let (method, text) = (jni::strings::JNIString::from(method), text.to_string());
        self.later(move |(env, class, activity)| { let t = JString::new(env, &text)?; env.call_static_method(class, &method, jni_sig!("(Landroid/app/Activity;Ljava/lang/String;)V"), &[activity.into(), (&t).into()]).map(drop) });
    }
}
impl Device for Phone {
    fn keep_on(&self, on: bool) {
        let (keep, none) = (WindowManagerFlags::KEEP_SCREEN_ON, WindowManagerFlags::empty());
        if on { self.0.set_window_flags(keep, none) } else { self.0.set_window_flags(none, keep) }
    }
    fn screen(&self, to: Screen) {
        self.later(move |(env, class, activity)| {
            // SCREEN_ORIENTATION_USER, SENSOR_LANDSCAPE y SENSOR_PORTRAIT.
            let (turn, video): (i32, bool) = match to {
                Screen::Leave => return env.call_method(activity, jni_str!("moveTaskToBack"), jni_sig!("(Z)Z"), &[true.into()]).map(drop),
                Screen::Video { wide } => (if wide { 6 } else { 7 }, true),
                Screen::Free => (2, false),
            };
            env.call_static_method(class, jni_str!("pantalla"), jni_sig!("(Landroid/app/Activity;IZ)V"), &[activity.into(), turn.into(), video.into()]).map(drop)
        });
    }
    fn float(&self, auto: bool, now: bool, (w, h): (i32, i32)) {
        self.later(move |(env, class, activity)| env.call_static_method(class, jni_str!("ventana"), jni_sig!("(Landroid/app/Activity;ZZII)V"), &[activity.into(), auto.into(), now.into(), w.into(), h.into()]).map(drop));
    }
    fn level(&self, what: Level) -> f32 {
        java(&self.0, |(env, class, activity)| match what {
            Level::Volume => env.call_static_method(class, jni_str!("volumen"), jni_sig!("(Landroid/content/Context;)F"), &[activity.into()])?.f(),
            Level::Brightness => env.call_static_method(class, jni_str!("brillo"), jni_sig!("(Landroid/app/Activity;)F"), &[activity.into()])?.f(),
        })
    }
    fn set_level(&self, what: Level, to: f32) {
        self.later(move |(env, class, activity)| match what {
            Level::Volume => env.call_static_method(class, jni_str!("ponVolumen"), jni_sig!("(Landroid/content/Context;F)V"), &[activity.into(), to.into()]).map(drop),
            Level::Brightness => env.call_static_method(class, jni_str!("ponBrillo"), jni_sig!("(Landroid/app/Activity;F)V"), &[activity.into(), to.into()]).map(drop),
        });
    }
    fn download(&self) {
        self.later(|(env, class, activity)| env.call_static_method(class, jni_str!("descarga"), jni_sig!("(Landroid/app/Activity;)V"), &[activity.into()]).map(drop));
    }
    fn playing(&self, now: Option<Now>) {
        let call = move |(env, class, activity): Java| {
            let title = match &now { Some(n) => JString::new(env, &n.title)?, None => JString::null() };
            let n = now.unwrap_or(Now { title: String::new(), paused: true, position: 0.0, duration: 0.0, speed: 1.0, next: false });
            env.call_static_method(class, jni_str!("reproduce"), jni_sig!("(Landroid/app/Activity;Ljava/lang/String;ZJJFZ)V"),
                &[activity.into(), (&title).into(), n.paused.into(), ((n.position * 1000.0) as i64).into(), ((n.duration * 1000.0) as i64).into(), (n.speed as f32).into(), n.next.into()]).map(drop)
        };
        self.later(call);
    }
    fn notices(&self, on: bool, ask: bool) {
        self.later(move |(env, class, activity)| env.call_static_method(class, jni_str!("avisos"), jni_sig!("(Landroid/app/Activity;ZZ)V"), &[activity.into(), on.into(), ask.into()]).map(drop));
    }
    fn night(&self, on: bool) {
        let session = self.session();
        self.later(move |(env, class, _)| env.call_static_method(class, jni_str!("noche"), jni_sig!("(IZ)V"), &[session.into(), on.into()]).map(drop));
    }
    fn session(&self) -> i32 {
        *self.1.get_or_init(|| java(&self.0, |(env, class, activity)| env.call_static_method(class, jni_str!("sesion"), jni_sig!("(Landroid/content/Context;)I"), &[activity.into()])?.i()))
    }
    fn widget(&self) { self.later(|(env, class, activity)| env.call_static_method(class, jni_str!("widget"), jni_sig!("(Landroid/app/Activity;)V"), &[activity.into()]).map(drop)); }
    fn install(&self, path: &str) { self.with_text("instala", path) }
    fn scan(&self, help: &str) { self.with_text("escanea", help) }
    fn share(&self, text: &str) { self.with_text("comparte", text) }
    fn can_listen(&self) -> bool { java(&self.0, |(env, class, activity)| env.call_static_method(class, jni_str!("dicta"), jni_sig!("(Landroid/content/Context;)Z"), &[activity.into()])?.z()) }
    fn listen(&self, language: &str) { self.with_text("escucha", language) }
    fn name(&self) -> String {
        java(&self.0, |(env, class, activity)| {
            let s = env.call_static_method(class, jni_str!("nombre"), jni_sig!("(Landroid/content/Context;)Ljava/lang/String;"), &[activity.into()])?.l()?;
            Ok(env.cast_local::<JString>(s)?.to_string())
        })
    }
    fn pick(&self) { self.later(|(env, class, activity)| env.call_static_method(class, jni_str!("elige"), jni_sig!("(Landroid/app/Activity;)V"), &[activity.into()]).map(drop)); }
    fn rate(&self, fps: f32) { self.later(move |(env, class, activity)| env.call_static_method(class, jni_str!("fotogramas"), jni_sig!("(Landroid/app/Activity;F)V"), &[activity.into(), fps.into()]).map(drop)); }
}

// ---- Lo que Java pide a Rust ----
type Outcome<T> = jni::errors::Result<T>;
/// Los números son los de `Mando.java`.
#[unsafe(no_mangle)]
extern "system" fn Java_app_lumbra_Movil_orden<'a>(_env: EnvUnowned<'a>, _class: JClass<'a>, what: i32, value: i64) {
    device::order(match what { 1 => Order::Play, 2 => Order::Pause, 3 => Order::Next, 4 => Order::Forward, 5 => Order::Back, 6 => Order::Seek(value as f64 / 1000.0), _ => return });
}
/// Hay una red sin límite de datos.
static WIFI: AtomicBool = AtomicBool::new(false);
#[unsafe(no_mangle)]
extern "system" fn Java_app_lumbra_Descargas_wifi<'a>(_env: EnvUnowned<'a>, _class: JClass<'a>, on: bool) { WIFI.store(on, Relaxed) }
/// En el proceso del servicio: descarga hasta vaciar la cola.
#[unsafe(no_mangle)]
extern "system" fn Java_app_lumbra_Descargas_trabaja<'a>(mut env: EnvUnowned<'a>, class: JClass<'a>, dir: JString<'a>) {
    env.with_env(|env| -> Outcome<()> {
        let dir = std::path::PathBuf::from(dir.to_string());
        let env = std::cell::RefCell::new(env);
        lumbra_desktop::download_queue(&dir, || WIFI.load(Relaxed), |title, detail, part| {
            let r = env.borrow_mut().with_local_frame(8, |env| -> Outcome<()> {
                let (t, d) = (JString::new(env, title)?, JString::new(env, detail)?);
                env.call_static_method(&class, jni_str!("avisa"), jni_sig!("(Ljava/lang/String;Ljava/lang/String;I)V"), &[(&t).into(), (&d).into(), part.into()]).map(drop)
            });
            if let Err(e) = r { eprintln!("aviso: {e}") }
        });
        Ok(())
    }).resolve::<jni::errors::LogErrorAndDefault>()
}
/// Busca un código de Lumbra en una imagen en grises. `stride`: bytes de cada fila.
#[unsafe(no_mangle)]
extern "system" fn Java_app_lumbra_Escaner_lee<'a>(mut env: EnvUnowned<'a>, _class: JClass<'a>, grey: JByteArray<'a>, width: i32, height: i32, stride: i32) -> bool {
    env.with_env(|env| -> Outcome<bool> {
        let px = env.convert_byte_array(&grey)?;
        let (w, h, stride) = (width.max(0) as usize, height.max(0) as usize, stride.max(0) as usize);
        let mut image = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| px.get(y * stride + x).copied().unwrap_or(255));
        Ok(image.detect_grids().iter().filter_map(|g| g.decode().ok()).any(|(_, text)| device::scanned(&text)))
    }).resolve::<jni::errors::LogErrorAndDefault>()
}
#[unsafe(no_mangle)]
extern "system" fn Java_app_lumbra_Voz_oye<'a>(_env: EnvUnowned<'a>, _class: JClass<'a>, text: JString<'a>) { device::heard(&text.to_string()) }
/// La copia del fichero elegido.
#[unsafe(no_mangle)]
extern "system" fn Java_app_lumbra_Elige_elegido<'a>(_env: EnvUnowned<'a>, _class: JClass<'a>, path: JString<'a>) { device::picked(&path.to_string()) }
/// La obra pulsada en el widget. La aplicación puede no haber empezado todavía.
#[unsafe(no_mangle)]
extern "system" fn Java_app_lumbra_Abre_obra<'a>(mut env: EnvUnowned<'a>, _class: JClass<'a>, line: JString<'a>) {
    // Sin `with_env` el texto no se puede leer si esto es lo primero que se ejecuta.
    env.with_env(|_| -> Outcome<()> { device::open(&line.to_string()); Ok(()) }).resolve::<jni::errors::LogErrorAndDefault>()
}
/// Título y detalle de cada episodio nuevo, seguidos.
#[unsafe(no_mangle)]
extern "system" fn Java_app_lumbra_Avisos_novedades<'a>(mut env: EnvUnowned<'a>, _class: JClass<'a>, dir: JString<'a>) -> JObjectArray<'a, JString<'a>> {
    env.with_env(|env| -> Outcome<_> {
        let all = lumbra_desktop::notices::pending(std::path::Path::new(&dir.to_string()));
        let out = JObjectArray::<JString>::new(env, all.len() * 2, JString::null())?;
        for (i, s) in all.iter().flat_map(|(t, d)| [t, d]).enumerate() { let s = JString::new(env, s)?; out.set_element(env, i, s)?; }
        Ok(out)
    }).resolve::<jni::errors::LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Some(dir) = app.internal_data_path() {
        if let Err(e) = give_fonts(&dir) { eprintln!("sin letras para los subtítulos: {e}") }
        // SAFETY: aún no hay más hilos que lean el entorno.
        unsafe { std::env::set_var("LUMBRA_DATA", dir) }
    }
    #[cfg(feature = "prueba")]
    if let Ok(d) = std::env::var("LUMBRA_DATA") {
        // SAFETY: igual que arriba.
        unsafe { std::env::set_var("LUMBRA_REGISTRO", format!("{d}/mpv.log")) }
    }
    if let Err(e) = give_java(&app) { eprintln!("sin decodificador del aparato: {e}") }
    let config = app.config();
    device::TOUCH.store(config.touchscreen() == Touchscreen::Finger && config.ui_mode_type() != UiModeType::Television, std::sync::atomic::Ordering::Relaxed);
    let _ = device::DEVICE.set(Box::new(Phone(app.clone(), Default::default())));
    device::screen(Screen::Free);
    if let Err(e) = slint::android::init(app) { eprintln!("sin pantalla: {e}"); return }
    // Para pruebas: un vídeo dejado en la carpeta privada se abre al empezar.
    let test = std::env::var("LUMBRA_DATA").ok().filter(|_| cfg!(feature = "prueba")).map(|d| format!("{d}/prueba.mkv")).filter(|p| std::path::Path::new(p).is_file());
    // O la dirección escrita en `prueba.txt`.
    let test = test.or_else(|| std::env::var("LUMBRA_DATA").ok().filter(|_| cfg!(feature = "prueba")).and_then(|d| std::fs::read_to_string(format!("{d}/prueba.txt")).ok()).map(|s| s.trim().to_string()));
    if let Err(e) = lumbra_desktop::run(test) { eprintln!("{e}") }
    // Android puede reabrir la aplicación en el mismo proceso, y la interfaz solo se prepara una vez.
    std::process::exit(0);
}

/// `std::__hash_memory` de libc++: la Skia ya compilada la pide y el NDK aún no la trae.
/// Solo reparte claves en tablas internas de Skia, así que vale cualquier función de dispersión (FNV-1a).
#[cfg_attr(target_pointer_width = "64", unsafe(export_name = "_ZNSt6__ndk113__hash_memoryEPKvm"))]
#[cfg_attr(target_pointer_width = "32", unsafe(export_name = "_ZNSt6__ndk113__hash_memoryEPKvj"))]
unsafe extern "C" fn hash_memory(data: *const u8, len: usize) -> usize {
    if len == 0 { return 0 }
    // SAFETY: Skia pasa un bloque legible de `len` bytes.
    unsafe { std::slice::from_raw_parts(data, len) }.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)) as usize
}
