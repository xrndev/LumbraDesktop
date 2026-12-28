//! Lo que completa la ficha: episodios en el idioma del usuario, marcar como visto, tráiler y parecidos.
use crate::app::{App, Open, model};
use crate::browse::Browsing;
use crate::shelf::Card;
use crate::*;
use lumbra_core::addon::Meta;
use lumbra_core::platforms::{self, Details as Found};
use lumbra_core::store::Progress;
use lumbra_core::{time, tmdb};
use slint::ComponentHandle;
use std::rc::Rc;

/// Semana y media: las series en emisión van sumando episodios.
const AGE: i64 = 7 * 86_400;

/// Abre una página en el navegador del usuario. Solo direcciones fijadas en el código.
#[cfg(target_os = "android")]
pub fn open_page(url: &str) -> bool { webbrowser::open(url).is_ok() }
#[cfg(not(target_os = "android"))]
pub fn open_page(url: &str) -> bool {
    #[cfg(windows)]
    let (program, args) = ("rundll32", ["url.dll,FileProtocolHandler", url]);
    #[cfg(target_os = "macos")]
    let (program, args) = ("open", ["-u", url]);
    #[cfg(not(any(windows, target_os = "macos")))]
    let (program, args) = ("xdg-open", [url]);
    std::process::Command::new(program).args(args).spawn().is_ok()
}

/// "Episodio 3" no dice nada: es mejor el título original.
fn generic(title: &str) -> bool {
    let mut w = title.split_whitespace();
    let word = w.next().unwrap_or("").to_lowercase();
    title.is_empty() || matches!(word.as_str(), "episodio" | "episode" | "épisode" | "episódio" | "folge" | "capítulo") && w.next().is_some_and(|n| n.trim_end_matches('.').parse::<u32>().is_ok()) && w.next().is_none()
}
fn translate(m: &mut Meta, d: &Found, overview: bool) {
    if overview && !d.overview.is_empty() { m.description = Some(d.overview.clone()) }
    for v in &mut m.videos {
        let Some(e) = d.episodes.iter().find(|e| Some(e.0) == v.season && Some(e.1) == v.episode) else { continue };
        if !generic(&e.2) || v.title.as_deref().unwrap_or("").is_empty() && !e.2.is_empty() { v.title = Some(e.2.clone()) }
        if !e.3.is_empty() { v.overview = Some(e.3.clone()) }
    }
}
fn aired(released: Option<&str>, today: &str) -> bool { released.and_then(|r| r.get(..10)).is_none_or(|d| d <= today) }

impl App {
    /// Pide lo que falta de la ficha abierta. `overview`: la sinopsis actual no está en el idioma del usuario.
    pub fn complete_detail(self: &Rc<Self>, epoch: u64, names: Vec<String>, overview: bool) {
        let (id, series, language) = { let st = self.st.borrow(); let Some(o) = &st.open else { return }; (o.meta.id.clone(), o.meta.kind == "series", st.settings.language.clone()) };
        if !id.starts_with("tt") || !matches!(self.st.borrow().open.as_ref().map(|o| o.meta.kind.as_str()), Some("series" | "movie")) { return }
        let (http, store) = (self.http.clone(), self.store.clone());
        self.task(async move {
            let (country, language) = crate::settings::region(&language);
            let key = format!("details:{country}:{language}:{id}");
            let saved = store.cached(&key).ok().flatten();
            if let Some((b, age)) = &saved && *age < AGE && let Ok(d) = serde_json::from_str(b) { return Some(d) }
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            match platforms::details(&http, &id, &names, series, &country, language).await {
                Ok(d) => { if let Ok(b) = serde_json::to_string(&d) { let _ = store.save_cache(&key, &b); } Some(d) }
                // Lo guardado, aunque sea viejo, es mejor que nada.
                Err(e) => { eprintln!("ficha: {e}"); saved.and_then(|(b, _)| serde_json::from_str(&b).ok()) }
            }
        }, move |a, d: Option<Found>| {
            let Some(d) = d else { return };
            {
                let st = &mut *a.st.borrow_mut();
                if st.detail_epoch != epoch { return }
                let Some(o) = &mut st.open else { return };
                translate(&mut o.meta, &d, overview);
                o.similar = d.similar.into_iter().filter(|s| !st.kids || s.kids).collect();
            }
            if a.page() == Page::Details { a.show_detail() }
        });
    }

    /// Botones de la segunda fila de la ficha.
    pub fn show_extras(&self) {
        let t = self.ui.global::<Str>();
        let st = self.st.borrow();
        let Some(o) = &st.open else { return };
        let row = |id: &str, name: slint::SharedString, active| Action { id: id.into(), name, active };
        let mut v = Vec::new();
        if !o.meta.trailers.is_empty() && !st.kids { v.push(row("trailer", t.get_trailer(), false)) }
        if !o.similar.is_empty() { v.push(row("similar", t.get_similar(), false)) }
        v.push(row("download", t.get_download_action(), false));
        if o.shown.len() > 1 { v.push(row("season", t.get_download_season(), false)) }
        let (items, seen) = self.markable(o, st.profile);
        if !items.is_empty() { v.push(row("watched", match (o.shown.is_empty(), seen) { (true, false) => t.get_mark_watched(), (true, true) => t.get_is_watched(), (_, false) => t.get_mark_season(), (_, true) => t.get_season_watched() }, seen)) }
        self.ui.global::<Details>().set_actions(model(v));
    }
    /// La película, o los episodios ya emitidos de la temporada; y si están todos vistos.
    fn markable(&self, o: &Open, profile: i64) -> (Vec<Progress>, bool) {
        let today = time::iso(time::now());
        let items: Vec<Progress> = if o.meta.videos.is_empty() || o.meta.kind == "movie" { vec![entry(&o.meta, &o.meta.id)] }
            else { o.shown.iter().map(|i| &o.meta.videos[*i]).filter(|v| aired(v.released.as_deref(), &today[..10])).map(|v| entry(&o.meta, &v.id)).collect() };
        let seen = items.iter().all(|p| self.store.progress(profile, &p.video).ok().flatten().is_some_and(|p| p.watched));
        (items, seen)
    }
    pub fn mark(self: &Rc<Self>, episode: Option<i32>) {
        let r = {
            let st = self.st.borrow();
            let Some(o) = &st.open else { return };
            let (items, seen) = match episode {
                None => self.markable(o, st.profile),
                Some(i) => {
                    let Some(v) = o.shown.get(i as usize).map(|i| &o.meta.videos[*i]) else { return };
                    (vec![entry(&o.meta, &v.id)], self.store.progress(st.profile, &v.id).ok().flatten().is_some_and(|p| p.watched))
                }
            };
            self.store.mark_watched(st.profile, &items, !seen)
        };
        if let Err(e) = r { self.say(e.to_string().into()) }
        self.show_detail();
        self.sync_trakt(false);
    }
    pub fn detail_action(self: &Rc<Self>, id: &str) {
        match id {
            "watched" => self.mark(None),
            "download" => self.download_default(),
            "season" => {
                let today = time::iso(time::now());
                let all = self.st.borrow().open.as_ref().map(|o| o.shown.iter().copied().filter(|i| aired(o.meta.videos[*i].released.as_deref(), &today[..10])).collect()).unwrap_or_default();
                self.download_season(all);
            }
            "trailer" => {
                let video = self.st.borrow().open.as_ref().and_then(|o| o.meta.trailers.first().cloned());
                if let Some(v) = video && !open_page(&format!("https://www.youtube.com/watch?v={v}")) { self.say(self.ui.global::<Str>().get_play_error()) }
            }
            "similar" => {
                let b = {
                    let st = &mut *self.st.borrow_mut();
                    let Some(o) = st.open.take() else { return };
                    let cards = o.similar.iter().map(|s| Card { id: s.id.clone(), kind: s.kind.clone(), name: s.name.clone(), year: s.year.clone(), poster: s.poster.clone(), background: s.background.clone(), description: s.overview.clone(), local: true, ..Default::default() }).collect();
                    let title = format!("{} · {}", self.ui.global::<Str>().get_similar(), o.meta.name);
                    // Al volver tiene que aparecer esta ficha, no la última abierta desde los parecidos.
                    let image = self.ui.global::<Details>().get_item().image;
                    st.trail.push((o, image, std::mem::take(&mut st.browsing)));
                    st.detail_epoch += 1;
                    Browsing::fixed(title, cards)
                };
                self.start_browse(b);
                self.show(Page::Browse);
            }
            _ => {}
        }
    }
    /// Vuelve de los parecidos a la ficha de la que se salió.
    pub fn restore_detail(self: &Rc<Self>) {
        let Some((o, image, browsing)) = self.st.borrow_mut().trail.pop() else { return };
        self.st.borrow_mut().open = Some(o);
        let d = self.ui.global::<Details>();
        d.set_loading(false);
        d.set_item(Detail { image, ..Default::default() });
        self.start_browse(browsing);
    }
}
fn entry(m: &Meta, video: &str) -> Progress {
    Progress { video: video.into(), meta: m.id.clone(), kind: m.kind.clone(), name: m.name.clone(), poster: m.poster.clone(), position: 0.0, duration: 0.0, watched: true }
}
/// Nombres por los que buscar la obra: el traducido y el original.
pub fn names(meta: &Meta, card: &str, local: Option<&tmdb::Localized>) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for n in [local.map(|l| l.title.as_str()), Some(card), Some(meta.name.as_str())].into_iter().flatten() { if !n.is_empty() && !v.iter().any(|x| x == n) { v.push(n.into()) } }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumbra_core::addon::Video;
    #[test]
    fn spanish_titles() {
        let v = |n, t: &str| Video { season: Some(1), episode: Some(n), title: Some(t.into()), overview: Some("english".into()), ..Default::default() };
        let mut m = Meta { videos: vec![v(1, "Pilot"), v(2, "Two"), v(3, "Three")], description: Some("x".into()), ..Default::default() };
        let e = |n, t: &str, o: &str| (1, n, t.to_string(), o.to_string());
        translate(&mut m, &Found { overview: "hola".into(), episodes: vec![e(1, "Piloto", "sinopsis"), e(2, "Episodio 2", "")], ..Default::default() }, false);
        assert_eq!(m.videos.iter().map(|v| v.title.as_deref().unwrap()).collect::<Vec<_>>(), ["Piloto", "Two", "Three"]);
        assert_eq!((m.videos[0].overview.as_deref(), m.videos[1].overview.as_deref(), m.description.as_deref()), (Some("sinopsis"), Some("english"), Some("x")));
        assert!(!generic("Episodio 2: El regreso") && generic("Folge 12") && generic(""));
        assert!(aired(None, "2026-01-02") && aired(Some("2026-01-02T00:00"), "2026-01-02") && !aired(Some("2026-01-03"), "2026-01-02"));
    }
}
