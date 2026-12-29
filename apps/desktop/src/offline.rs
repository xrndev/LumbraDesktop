//! Descargas para ver sin conexión: una cola que se pausa, continúa y sobrevive a cerrar la aplicación.
use crate::app::{App, Open, data_dir, model};
use crate::settings;
use crate::sources::{Wanted, file_key};
use crate::*;
use lumbra_core::addon::Found;
use lumbra_core::store::Offline;
use lumbra_core::{Error, download};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
pub struct Queue { clock: Timer,
    /// Las que faltaban la última vez que se miró, para avisar al terminar.
    left: RefCell<HashSet<i64>>,
    #[cfg(not(target_os = "android"))]
    running: std::cell::Cell<bool> }
/// Descargar solo con wifi y borrar lo ya visto: son de este aparato.
pub const WIFI: &str = "solo-wifi";
pub const CLEAN: &str = "borrar-vistas";

const TICK: Duration = Duration::from_millis(1000);

fn folder(app: &App) -> PathBuf {
    // Una copia traída de otro sistema puede traer una ruta que aquí no existe.
    if let Some(p) = app.store.setting::<String>(1, "download-dir").ok().flatten().map(PathBuf::from).filter(|p| p.is_absolute()) { return p }
    // Las pruebas no escriben en las carpetas del usuario.
    if std::env::var_os("LUMBRA_DATA").is_some() { return data_dir().join("descargas") }
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map_or_else(data_dir, |h| PathBuf::from(h).join(if cfg!(target_os = "macos") { "Movies" } else { "Videos" })).join("Lumbra")
}
/// Nombre válido en cualquier sistema. La marca distingue una fuente de otra: sus trozos no se mezclan.
fn file_title(title: &str, source: &str, url: &str) -> String {
    use sha2::Digest;
    let clean: String = title.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(110).collect::<String>();
    let path = url.split(['?', '#']).next().unwrap_or("");
    let ext = [path, source.split('|').next().unwrap_or("")].into_iter().filter_map(|p| p.rsplit_once('.').map(|e| e.1.to_lowercase())).find(|e| ["mkv", "mp4", "avi", "m4v", "webm", "ts", "mov"].contains(&e.as_str()));
    format!("{} [{}].{}", clean.trim_matches(['.', ' ']), &download::hex(&sha2::Sha256::digest(source.as_bytes()))[..6], ext.as_deref().unwrap_or("mkv"))
}
pub fn size(bytes: u64) -> String { if bytes >= 1 << 30 { format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64) } else { format!("{} MB", bytes >> 20) } }
fn erase(o: &Offline) -> std::io::Result<()> {
    let _ = std::fs::remove_file(download::partial(Path::new(&o.path)));
    match std::fs::remove_file(&o.path) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e), _ => Ok(()) }
}

fn reason(code: &str, t: &Str) -> String { match code { "enlace" => t.get_link_expired().into(), "formato" => t.get_not_downloadable().into(), e => e.into() } }

impl App {
    /// Fichero ya descargado de un vídeo, si sigue en su sitio.
    pub fn local_file(&self, video: &str) -> Option<String> {
        let profile = self.st.borrow().profile;
        self.store.offline(Some(profile)).ok()?.into_iter().find(|o| o.ready && o.video == video && Path::new(&o.path).is_file()).map(|o| o.path)
    }
    /// Apunta una descarga con la dirección ya resuelta.
    /// `quiet`: es una más de una temporada. Devuelve si queda apuntada.
    pub fn save_offline(self: &Rc<Self>, url: &str, mut wanted: Wanted, found: &Found, quiet: bool) -> bool {
        let t = self.ui.global::<Str>();
        if !(url.starts_with("http://") || url.starts_with("https://")) || url.split('?').next().is_some_and(|u| u.ends_with(".m3u8")) { if !quiet { self.say(t.get_not_downloadable()) } return false }
        let profile = self.st.borrow().profile;
        let video = wanted.video().to_string();
        let old = self.store.offline(Some(profile)).unwrap_or_default().into_iter().find(|o| o.video == video);
        if old.as_ref().is_some_and(|o| o.ready) { if !quiet { self.say(t.get_already_downloaded()) } return true }
        let path = folder(self).join(file_title(&wanted.title, &file_key(found), url)).to_string_lossy().into_owned();
        if let Some(o) = &old {
            // Lo bajado de otra fuente no sirve para esta.
            if o.path != path { let _ = erase(o); }
        }
        // Para reproducirla después basta con esto.
        for v in &mut wanted.meta.videos { v.overview = None; v.thumbnail = None }
        let headers = found.stream.behavior_hints.proxy_headers.request.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let r = serde_json::to_string(&wanted).map_err(Error::from).and_then(|w| self.store.add_offline(&Offline { profile, video, title: wanted.title.clone(), poster: wanted.meta.poster.clone(), wanted: w, url: url.into(), headers, path, ..Default::default() }));
        let ok = r.is_ok();
        match r { Ok(()) => if !quiet { self.say(t.get_download_added()) }, Err(e) => self.say(e.to_string().into()) }
        self.next_download();
        ok
    }

    /// Pone la cola en marcha si hay algo pendiente. En Android la lleva un servicio, que sigue aunque se cierre Lumbra.
    pub fn next_download(self: &Rc<Self>) {
        let left: HashSet<i64> = self.store.offline(None).unwrap_or_default().iter().filter(|o| o.pending()).map(|o| o.id).collect();
        if !left.is_empty() {
            self.offline.left.borrow_mut().extend(left);
            #[cfg(target_os = "android")]
            crate::device::download();
            #[cfg(not(target_os = "android"))]
            if !self.offline.running.replace(true) {
                let (store, client) = (self.store.clone(), self.http.clone());
                self.task(async move { download::work(&store, &client, || true, |_| {}).await }, |a, r| {
                    a.offline.running.set(false);
                    // Puede haber entrado otra justo al terminar.
                    match r { Ok(()) => a.next_download(), Err(e) => note!("descargas: {e}") }
                });
            }
            self.offline.clock.start(TimerMode::Repeated, TICK, || crate::app::with(|a| a.tick_download()));
        }
        self.show_downloads();
    }
    /// Avisa de las que han terminado y refresca la pantalla.
    fn tick_download(self: &Rc<Self>) {
        let all = self.store.offline(None).unwrap_or_default();
        let t = self.ui.global::<Str>();
        let mut left = self.offline.left.borrow_mut();
        left.retain(|id| {
            let Some(o) = all.iter().find(|o| o.id == *id) else { return false };
            if o.ready { self.say(format!("{}: {}", t.get_download_done(), o.title).into()) }
            else if let Some(e) = &o.error { self.say(format!("{}: {}", o.title, reason(e, &t)).into()) }
            o.pending()
        });
        if left.is_empty() { self.offline.clock.stop() }
        drop(left);
        if self.page() == Page::Downloads { self.show_downloads() }
    }
    pub fn show_downloads(&self) {
        let t = self.ui.global::<Str>();
        let profile = self.st.borrow().profile;
        let rows = self.store.offline(Some(profile)).unwrap_or_default().into_iter().map(|o| {
            let on = o.active() && o.speed >= 0;
            let detail = if o.ready { if Path::new(&o.path).is_file() { format!("{} · {}", t.get_download_ready(), size(o.size)) } else { t.get_file_missing().into() } }
                else if let Some(e) = &o.error { reason(e, &t) }
                else if o.paused { t.get_paused().into() }
                else if on {
                    let left = if o.speed > 1000 && o.total > o.done { format!(" · {} min", ((o.total - o.done) as f64 / o.speed as f64 / 60.0).ceil()) } else { String::new() };
                    format!("{} / {} · {:.1} MB/s{left}", size(o.done), if o.total > 0 { size(o.total) } else { "?".into() }, o.speed as f64 / 1e6)
                }
                else if o.active() { t.get_wait_wifi().into() } else { t.get_queued().into() };
            DownloadRow { title: o.title.into(), detail: detail.into(), progress: if o.ready { 1.0 } else if o.total > 0 { (o.done as f64 / o.total as f64) as f32 } else { 0.0 }, state: if o.ready { 1 } else { i32::from(on) * 2 } }
        }).collect();
        self.ui.global::<Downloads>().set_rows(model(rows));
    }
    /// Quita de en medio una descarga terminada, con su archivo.
    pub fn discard(&self, o: &Offline) { if erase(o).is_ok() { let _ = self.store.remove_offline(o.id); } }
    fn offline_at(&self, i: i32) -> Option<Offline> { let p = self.st.borrow().profile; self.store.offline(Some(p)).ok()?.into_iter().nth(i.max(0) as usize) }
    /// Reproduce la terminada; pausa o continúa la que no.
    pub fn pick_download(self: &Rc<Self>, i: i32) {
        let Some(o) = self.offline_at(i) else { return };
        if o.ready {
            let wanted = serde_json::from_str::<Wanted>(&o.wanted).ok().filter(|w| w.index.is_none_or(|i| i < w.meta.videos.len()));
            let (true, Some(w)) = (Path::new(&o.path).is_file(), wanted) else { self.say(self.ui.global::<Str>().get_file_missing()); return };
            // Para seguir con el episodio siguiente hace falta la obra.
            let season = w.episode().map_or(1, |e| e.0);
            { let st = &mut *self.st.borrow_mut(); st.detail_epoch += 1; st.open = Some(Open { meta: w.meta.clone(), season, ..Default::default() }) }
            self.begin(&o.path, w, None);
            return;
        }
        // Si falló o estaba en pausa, sigue; si no, se pausa.
        let _ = self.store.pause_offline(o.id, o.pending());
        self.next_download();
    }
    pub fn remove_download(self: &Rc<Self>, i: i32) {
        let Some(o) = self.offline_at(i) else { return };
        // Quien la esté descargando lo ve en la base de datos y borra lo que quede.
        if !o.ready { let _ = self.store.remove_offline(o.id); }
        match erase(&o) { Ok(()) => { let _ = self.store.remove_offline(o.id); } Err(e) => self.say(e.to_string().into()) }
        self.next_download();
    }
    /// Antes de quitar un perfil: sus vídeos no pueden quedarse ocupando sitio sin dueño.
    pub fn erase_downloads(self: &Rc<Self>, profile: i64) {
        for o in self.store.offline(Some(profile)).unwrap_or_default() { let _ = self.store.remove_offline(o.id); let _ = erase(&o); }
    }
    pub fn device_flag(&self, key: &str) -> bool { self.store.setting(1, key).ok().flatten().unwrap_or(false) }
    pub fn turn_flag(&self, key: &str) { let _ = self.store.set_setting(1, key, &!self.device_flag(key)); }
    /// Borra lo descargado que el perfil ya ha visto, si así lo ha pedido.
    pub fn clean_downloads(&self) {
        if !self.device_flag(CLEAN) { return }
        let profile = self.st.borrow().profile;
        for o in self.store.offline(Some(profile)).unwrap_or_default() {
            let seen = o.ready && self.store.progress(profile, &o.video).ok().flatten().is_some_and(|p| p.watched);
            if seen { self.discard(&o) }
        }
    }

    pub fn download_folder(&self) -> String { folder(self).to_string_lossy().into_owned() }
    pub fn pick_folder(self: &Rc<Self>) {
        self.task(async { tokio::task::spawn_blocking(crate::files::folder).await.ok().flatten() }, |a, p| if let Some(p) = p {
            let _ = a.store.set_setting(1, "download-dir", &p.to_string_lossy().into_owned());
            a.show_settings();
        });
    }
    /// Página de donaciones; el botón solo existe si se ha fijado una al compilar.
    pub fn donate(&self) { if let Some(u) = settings::DONATE { crate::extra::open_page(u); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        let a = file_title("Serie: ¿Qué? · 1×02 / Fin.", "x.1080p.mkv|5", "https://a/b?c=.mp4");
        assert!(a.starts_with("Serie ¿Qué · 1×02 Fin [") && a.ends_with("].mkv"), "{a}");
        assert_ne!(a, file_title("Serie: ¿Qué? · 1×02 / Fin.", "x.720p.mkv|5", "https://a/b"));
        assert!(file_title("..", "n", "https://a/v.MP4?t=1").ends_with(".mp4"));
        assert_eq!([size(5 << 20), size(3 << 29)], ["5 MB", "1.5 GB"]);
    }
}
