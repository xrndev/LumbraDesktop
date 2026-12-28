//! Avisos de episodios nuevos con Lumbra cerrada. En Android los pide su propio servicio.
use lumbra_core::{http, news, store::Store};
use std::path::Path;

/// Activados si no se ha dicho otra cosa: en el móvil sí, en el ordenador no.
pub const FLAG: &str = "avisos";
pub fn enabled(store: &Store) -> bool { store.setting(1, FLAG).ok().flatten().unwrap_or(cfg!(target_os = "android")) }

/// Título y detalle de cada episodio que no se había avisado. Para llamarla sin la aplicación abierta.
pub fn pending(dir: &Path) -> Vec<(String, String)> {
    let get = || -> lumbra_core::Result<Vec<(String, String)>> {
        let store = Store::open(&dir.join("lumbra.db"))?;
        if !enabled(&store) { return Ok(vec![]) }
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| lumbra_core::Error::Storage(e.to_string()))?;
        rt.block_on(news::unseen(&store, &http::client()?))
    };
    get().unwrap_or_else(|e| { eprintln!("avisos: {e}"); vec![] })
}

#[cfg(windows)]
const ID: &str = "app.lumbra";
#[cfg(windows)]
fn quiet(program: &str, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW.
    std::process::Command::new(program).args(args).creation_flags(0x0800_0000).status().is_ok_and(|s| s.success())
}
/// Tarea de Windows del propio usuario que mira cada seis horas.
#[cfg(windows)]
pub fn schedule(on: bool) -> bool {
    if !on { return quiet("schtasks", &["/Delete", "/TN", "Lumbra avisos", "/F"]) }
    let Ok(exe) = std::env::current_exe() else { return false };
    // Sin este registro Windows no enseña los avisos de un programa.
    quiet("reg", &["add", &format!(r"HKCU\Software\Classes\AppUserModelId\{ID}"), "/v", "DisplayName", "/d", "Lumbra", "/f"])
        && quiet("schtasks", &["/Create", "/TN", "Lumbra avisos", "/SC", "HOURLY", "/MO", "6", "/TR", &format!("\"{}\" --avisos", exe.display()), "/F"])
}
#[cfg(windows)]
pub fn show() {
    use tauri_winrt_notification::Toast;
    for (title, detail) in pending(&crate::app::data_dir()) {
        if let Err(e) = Toast::new(ID).title(&title).text1(&detail).show() { eprintln!("aviso: {e}") }
    }
    // Windows recoge el aviso poco después de pedirlo.
    std::thread::sleep(std::time::Duration::from_secs(1));
}
#[cfg(not(windows))]
pub fn schedule(_on: bool) -> bool { false }
#[cfg(not(windows))]
pub fn show() {}
