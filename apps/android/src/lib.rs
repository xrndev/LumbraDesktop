//! Arranque de Lumbra en Android. Todo lo demás es la misma aplicación que en el escritorio.
#![cfg(target_os = "android")]
use slint::android::{AndroidApp, android_activity::WindowManagerFlags};
use jni::{jni_sig, jni_str};
use lumbra_desktop::awake::Screen;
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

/// Gira la pantalla, esconde las barras del sistema o deja la aplicación por detrás. Va por el hilo principal de Java.
fn set_screen(app: &AndroidApp, to: Screen) {
    let inner = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        // SAFETY: la máquina Java y la actividad siguen vivas mientras lo esté `AndroidApp`.
        let vm = unsafe { jni::JavaVM::from_raw(inner.vm_as_ptr().cast()) };
        let done = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            let raw = inner.activity_as_ptr().cast();
            // SAFETY: referencia global de la actividad, prestada durante la llamada; no se libera aquí.
            let activity = unsafe { env.as_cast_raw::<jni::refs::Global<jni::objects::JObject>>(&raw)? };
            let activity = activity.as_ref();
            if to == Screen::Leave {
                env.call_method(activity, jni_str!("moveTaskToBack"), jni_sig!("(Z)Z"), &[true.into()])?;
                return Ok(());
            }
            // SCREEN_ORIENTATION_USER, SENSOR_LANDSCAPE y SENSOR_PORTRAIT.
            let turn: i32 = match to { Screen::Video { wide: true } => 6, Screen::Video { wide: false } => 7, _ => 2 };
            env.call_method(activity, jni_str!("setRequestedOrientation"), jni_sig!("(I)V"), &[turn.into()])?;
            // LAYOUT_STABLE | LAYOUT_HIDE_NAVIGATION | LAYOUT_FULLSCREEN, y para el vídeo HIDE_NAVIGATION | FULLSCREEN | IMMERSIVE_STICKY.
            let bars: i32 = 0x700 | if matches!(to, Screen::Video { .. }) { 0x1006 } else { 0 };
            let window = env.call_method(activity, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"), &[])?.l()?;
            let view = env.call_method(&window, jni_str!("getDecorView"), jni_sig!("()Landroid/view/View;"), &[])?.l()?;
            env.call_method(&view, jni_str!("setSystemUiVisibility"), jni_sig!("(I)V"), &[bars.into()])?;
            Ok(())
        });
        if let Err(e) = done { eprintln!("pantalla: {e}") }
    }));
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
    let window = app.clone();
    let _ = lumbra_desktop::awake::HOOK.set(Box::new(move |on| {
        let (keep, none) = (WindowManagerFlags::KEEP_SCREEN_ON, WindowManagerFlags::empty());
        if on { window.set_window_flags(keep, none) } else { window.set_window_flags(none, keep) }
    }));
    let config = app.config();
    let touch = config.touchscreen() == Touchscreen::Finger && config.ui_mode_type() != UiModeType::Television;
    lumbra_desktop::awake::TOUCH.store(touch, std::sync::atomic::Ordering::Relaxed);
    if touch {
        let window = app.clone();
        let _ = lumbra_desktop::awake::SCREEN.set(Box::new(move |to| set_screen(&window, to)));
        set_screen(&app, Screen::Free);
    }
    if let Err(e) = slint::android::init(app) { eprintln!("sin pantalla: {e}"); return }
    // Para pruebas: un vídeo dejado en la carpeta privada se abre al empezar.
    let test = std::env::var("LUMBRA_DATA").ok().filter(|_| cfg!(feature = "prueba")).map(|d| format!("{d}/prueba.mkv")).filter(|p| std::path::Path::new(p).is_file());
    // O la dirección escrita en `prueba.txt`.
    let test = test.or_else(|| std::env::var("LUMBRA_DATA").ok().filter(|_| cfg!(feature = "prueba")).and_then(|d| std::fs::read_to_string(format!("{d}/prueba.txt")).ok()).map(|s| s.trim().to_string()));
    if let Err(e) = lumbra_desktop::run(test) { eprintln!("{e}") }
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
