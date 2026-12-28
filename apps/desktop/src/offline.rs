//! Descargas para ver sin conexión: una cola que se pausa, continúa y sobrevive a cerrar la aplicación.
use crate::app::{App, Open, data_dir, model};
use crate::settings;
use crate::sources::{Wanted, file_key};
use crate::*;
use lumbra_core::addon::Found;
use lumbra_core::store::Offline;
use lumbra_core::{Error, download};
use futures_util::future::{AbortHandle, Aborted, abortable};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

#[derive(Default)]
struct Progress { done: AtomicU64, total: AtomicU64 }
struct Active { id: i64, progress: Arc<Progress>, handle: AbortHandle, last: u64, speed: f64 }
#[derive(Default)]
pub struct Queue { active: RefCell<Option<Active>>, paused: RefCell<HashSet<i64>>, failed: RefCell<HashMap<i64, String>>, clock: Timer }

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

impl App {
    /// Fichero ya descargado de un vídeo, si sigue en su sitio.
    pub fn local_file(&self, video: &str) -> Option<String> {
        let profile = self.st.borrow().profile;
        self.store.offline(Some(profile)).ok()?.into_iter().find(|o| o.ready && o.video == video && Path::new(&o.path).is_file()).map(|o| o.path)
    }
    /// Apunta una descarga con la dirección ya resuelta.
    pub fn save_offline(self: &Rc<Self>, url: &str, mut wanted: Wanted, found: &Found) {
        let t = self.ui.global::<Str>();
        if !(url.starts_with("http://") || url.starts_with("https://")) || url.split('?').next().is_some_and(|u| u.ends_with(".m3u8")) { self.say(t.get_not_downloadable()); return }
        let profile = self.st.borrow().profile;
        let video = wanted.video().to_string();
        let old = self.store.offline(Some(profile)).unwrap_or_default().into_iter().find(|o| o.video == video);
        if old.as_ref().is_some_and(|o| o.ready) { self.say(t.get_already_downloaded()); return }
        let path = folder(self).join(file_title(&wanted.title, &file_key(found), url)).to_string_lossy().into_owned();
        if let Some(o) = &old {
            self.stop_active(o.id);
            // Lo bajado de otra fuente no sirve para esta.
            if o.path != path { let _ = erase(o); }
            self.offline.failed.borrow_mut().remove(&o.id);
            self.offline.paused.borrow_mut().remove(&o.id);
        }
        // Para reproducirla después basta con esto.
        for v in &mut wanted.meta.videos { v.overview = None; v.thumbnail = None }
        let headers = found.stream.behavior_hints.proxy_headers.request.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let r = serde_json::to_string(&wanted).map_err(Error::from).and_then(|w| self.store.add_offline(&Offline { profile, video, title: wanted.title.clone(), poster: wanted.meta.poster.clone(), wanted: w, url: url.into(), headers, path, ..Default::default() }));
        match r { Ok(()) => self.say(t.get_download_added()), Err(e) => self.say(e.to_string().into()) }
        self.next_download();
    }
    fn stop_active(&self, id: i64) { if self.offline.active.borrow().as_ref().is_some_and(|a| a.id == id) && let Some(a) = self.offline.active.take() { a.handle.abort() } }

    /// Empieza la siguiente si no hay ninguna en marcha.
    pub fn next_download(self: &Rc<Self>) {
        if self.offline.active.borrow().is_none() {
            let next = self.store.offline(None).unwrap_or_default().into_iter().find(|o| !o.ready && !self.offline.paused.borrow().contains(&o.id) && !self.offline.failed.borrow().contains_key(&o.id));
            if let Some(o) = next {
                let (client, progress, id, path) = (self.http.clone(), Arc::<Progress>::default(), o.id, PathBuf::from(&o.path));
                let seen = progress.clone();
                let (work, handle) = abortable(async move {
                    if let Some(d) = path.parent() { tokio::fs::create_dir_all(d).await.map_err(|e| Error::Storage(e.to_string()))? }
                    download::video(&client, &o.url, &o.headers, &path, move |d, t| { seen.done.store(d, Relaxed); seen.total.store(t, Relaxed) }).await
                });
                *self.offline.active.borrow_mut() = Some(Active { id, progress, handle, last: 0, speed: 0.0 });
                self.task(work, move |a, r| {
                    // Pausada o quitada: ya no es la activa.
                    let Ok(r) = r.map_err(|_: Aborted| ()) else { return };
                    let title = a.store.offline(None).unwrap_or_default().into_iter().find(|o| o.id == id).map(|o| o.title).unwrap_or_default();
                    a.offline.active.take();
                    let t = a.ui.global::<Str>();
                    match r {
                        Ok(n) => { let _ = a.store.finish_offline(id, n); a.say(format!("{}: {title}", t.get_download_done()).into()) }
                        Err(e) => {
                            // Los enlaces caducan: hay que volver a elegir la fuente.
                            let text = match e { Error::Status(401 | 403 | 404 | 410) => t.get_link_expired().to_string(), Error::NoVideo => t.get_not_downloadable().to_string(), e => e.to_string() };
                            a.offline.failed.borrow_mut().insert(id, text.clone());
                            a.say(format!("{title}: {text}").into());
                        }
                    }
                    a.next_download();
                });
                self.offline.clock.start(TimerMode::Repeated, TICK, || crate::app::with(|a| a.tick_download()));
            } else { self.offline.clock.stop(); crate::device::download(None) }
        }
        self.show_downloads();
    }
    fn tick_download(&self) {
        {
            let mut active = self.offline.active.borrow_mut();
            let Some(a) = &mut *active else { return };
            let done = a.progress.done.load(Relaxed);
            let now = if a.last == 0 { 0.0 } else { done.saturating_sub(a.last) as f64 / TICK.as_secs_f64() };
            a.speed = if a.speed == 0.0 { now } else { a.speed * 0.7 + now * 0.3 };
            a.last = done;
        }
        self.notify_download();
        if self.page() == Page::Downloads { self.show_downloads() }
    }
    fn notify_download(&self) {
        let (id, done, total, speed) = match &*self.offline.active.borrow() { Some(a) => (a.id, a.progress.done.load(Relaxed), a.progress.total.load(Relaxed), a.speed), None => return };
        let title = self.store.offline(None).unwrap_or_default().into_iter().find(|o| o.id == id).map(|o| o.title).unwrap_or_default();
        let detail = format!("{} / {} · {:.1} MB/s", size(done), if total > 0 { size(total) } else { "?".into() }, speed / 1e6);
        crate::device::download(Some((&title, &detail, if total > 0 { (done * 100 / total) as i32 } else { -1 })));
    }
    pub fn show_downloads(&self) {
        let t = self.ui.global::<Str>();
        let profile = self.st.borrow().profile;
        let active = self.offline.active.borrow();
        let rows = self.store.offline(Some(profile)).unwrap_or_default().into_iter().map(|o| {
            let on = active.as_ref().filter(|a| a.id == o.id);
            let (done, total) = on.map_or((0, 0), |a| (a.progress.done.load(Relaxed), a.progress.total.load(Relaxed)));
            let detail = if o.ready { if Path::new(&o.path).is_file() { format!("{} · {}", t.get_download_ready(), size(o.size)) } else { t.get_file_missing().into() } }
                else if let Some(a) = on {
                    let left = if a.speed > 1000.0 && total > done { format!(" · {} min", ((total - done) as f64 / a.speed / 60.0).ceil()) } else { String::new() };
                    format!("{} / {} · {:.1} MB/s{left}", size(done), if total > 0 { size(total) } else { "?".into() }, a.speed / 1e6)
                }
                else if let Some(e) = self.offline.failed.borrow().get(&o.id) { e.clone() }
                else if self.offline.paused.borrow().contains(&o.id) { t.get_paused().into() } else { t.get_queued().into() };
            DownloadRow { title: o.title.into(), detail: detail.into(), progress: if o.ready { 1.0 } else if total > 0 { (done as f64 / total as f64) as f32 } else { 0.0 }, state: if o.ready { 1 } else { i32::from(on.is_some()) * 2 } }
        }).collect();
        self.ui.global::<Downloads>().set_rows(model(rows));
    }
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
        let running = self.offline.active.borrow().as_ref().is_some_and(|a| a.id == o.id);
        if running { self.stop_active(o.id); self.offline.paused.borrow_mut().insert(o.id); }
        else if self.offline.failed.borrow_mut().remove(&o.id).is_none() && !self.offline.paused.borrow_mut().remove(&o.id) { self.offline.paused.borrow_mut().insert(o.id); }
        self.next_download();
    }
    pub fn remove_download(self: &Rc<Self>, i: i32) {
        let Some(o) = self.offline_at(i) else { return };
        self.stop_active(o.id);
        match erase(&o) { Ok(()) => { let _ = self.store.remove_offline(o.id); } Err(e) => self.say(e.to_string().into()) }
        self.next_download();
    }
    /// Antes de quitar un perfil: sus vídeos no pueden quedarse ocupando sitio sin dueño.
    pub fn erase_downloads(self: &Rc<Self>, profile: i64) {
        for o in self.store.offline(Some(profile)).unwrap_or_default() { self.stop_active(o.id); let _ = erase(&o); }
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
