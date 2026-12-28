//! Arranque de Lumbra en Android. Todo lo demás es la misma aplicación que en el escritorio.
#![cfg(target_os = "android")]
use slint::android::{AndroidApp, android_activity::WindowManagerFlags};
use jni::objects::{JClass, JObject, JString};
use jni::{jni_sig, jni_str};
use lumbra_desktop::device::{self, Device, Level, Screen};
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

struct Phone(AndroidApp);
impl Phone {
    /// Lo mismo, pero en el hilo principal de Java.
    fn later(&self, f: impl for<'a, 'b> FnOnce(Java<'a, 'b>) -> jni::errors::Result<()> + Send + 'static) {
        let app = self.0.clone();
        self.0.run_on_java_main_thread(Box::new(move || java(&app, f)));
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
    fn download(&self, now: Option<(&str, &str, i32)>) {
        let now = now.map(|(t, d, p)| (t.to_string(), d.to_string(), p));
        self.later(move |(env, class, activity)| {
            let (title, detail, part) = match &now {
                Some((t, d, p)) => (JString::new(env, t)?, JString::new(env, d)?, *p),
                None => (JString::null(), JString::null(), 0),
            };
            env.call_static_method(class, jni_str!("descarga"), jni_sig!("(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;I)V"), &[activity.into(), (&title).into(), (&detail).into(), part.into()]).map(drop)
        });
    }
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
    let _ = device::DEVICE.set(Box::new(Phone(app.clone())));
    device::screen(Screen::Free);
    if let Err(e) = slint::android::init(app) { eprintln!("sin pantalla: {e}"); return }
    // Para pruebas: un vídeo dejado en la carpeta privada se abre al empezar.
    let test = std::env::var("LUMBRA_DATA").ok().filter(|_| cfg!(feature = "prueba")).map(|d| format!("{d}/prueba.mkv")).filter(|p| std::path::Path::new(p).is_file());
    // O la dirección escrita en `prueba.txt`.
    let test = test.or_else(|| std::env::var("LUMBRA_DATA").ok().filter(|_| cfg!(feature = "prueba")).and_then(|d| std::fs::read_to_string(format!("{d}/prueba.txt")).ok()).map(|s| s.trim().to_string()));
    if let Err(e) = lumbra_desktop::run(test) { eprintln!("{e}") }
    device::download(None);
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
