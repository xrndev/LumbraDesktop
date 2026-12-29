//! Lo que completa la ficha: episodios en el idioma del usuario, marcar como visto, tráiler y parecidos.
use crate::app::{App, Open, model};
use crate::browse::Browsing;
use crate::shelf::Card;
use crate::*;
use lumbra_core::addon::Meta;
use lumbra_core::platforms::{self, Details as Found};
use lumbra_core::store::{Progress, Vote};
use lumbra_core::{Error, people, time, tmdb};
use slint::ComponentHandle;
use std::rc::Rc;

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
pub fn aired(released: Option<&str>, today: &str) -> bool { released.and_then(|r| r.get(..10)).is_none_or(|d| d <= today) }

impl App {
    /// Pide lo que falta de la ficha abierta. `overview`: la sinopsis actual no está en el idioma del usuario.
    pub fn complete_detail(self: &Rc<Self>, epoch: u64, names: Vec<String>, overview: bool) {
        let (id, series, language) = { let st = self.st.borrow(); let Some(o) = &st.open else { return }; (o.meta.id.clone(), o.meta.kind == "series", st.settings.language.clone()) };
        if !id.starts_with("tt") || !matches!(self.st.borrow().open.as_ref().map(|o| o.meta.kind.as_str()), Some("series" | "movie")) { return }
        self.find_saga(epoch);
        let (http, store) = (self.http.clone(), self.store.clone());
        self.task(async move {
            let (country, language) = crate::settings::region(&language);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            platforms::saved_details(&http, &store, &id, &names, series, &country, language).await.map_err(|e| note!("ficha: {e}")).ok()
        }, move |a, d: Option<Found>| {
            a.load_cast(epoch, d.as_ref().map(|d| d.cast.clone()).unwrap_or_default());
            let Some(d) = d else { return };
            {
                let st = &mut *a.st.borrow_mut();
                if st.detail_epoch != epoch { return }
                let Some(o) = &mut st.open else { return };
                translate(&mut o.meta, &d, overview);
                if d.rating.is_some() { o.meta.imdb_rating = d.rating.clone() }
                o.similar = d.similar.into_iter().filter(|s| !st.kids || s.kids).collect();
            }
            if a.page() == Page::Details { a.show_detail() }
        });
    }

    fn load_cast(self: &Rc<Self>, epoch: u64, known: Vec<(String, String)>) {
        let (id, series) = { let st = self.st.borrow(); let Some(o) = st.open.as_ref().filter(|_| st.detail_epoch == epoch) else { return }; (o.meta.id.clone(), o.meta.kind == "series") };
        // Mientras llegan las fotos ya se ven los nombres.
        if !known.is_empty() { self.put_cast(epoch, known.iter().map(|(name, role)| people::Actor { name: name.clone(), role: role.clone(), photo: None }).collect()) }
        let (http, store) = (self.http.clone(), self.store.clone());
        self.task(async move { people::cast(&http, &store, &id, series, &known).await }, move |a, r| match r { Ok(v) => a.put_cast(epoch, v), Err(e) => note!("reparto: {e}") });
    }
    fn put_cast(self: &Rc<Self>, epoch: u64, cast: Vec<people::Actor>) {
        { let st = &mut *self.st.borrow_mut(); if st.detail_epoch != epoch { return } let Some(o) = &mut st.open else { return }; o.cast = cast }
        self.show_cast();
    }
    fn show_cast(self: &Rc<Self>) {
        let (cast, epoch) = { let st = self.st.borrow(); (st.open.as_ref().map(|o| o.cast.clone()).unwrap_or_default(), st.detail_epoch) };
        let faces = Rc::new(slint::VecModel::from_iter(cast.iter().map(|c| Face { name: c.name.as_str().into(), role: c.role.as_str().into(), letter: c.name.chars().next().unwrap_or(' ').to_uppercase().to_string().into(), ..Default::default() })));
        let d = self.ui.global::<Details>();
        d.set_cast(faces.into());
        let size = (72.0 * self.ui.window().scale_factor().clamp(1.0, 2.5)) as u32;
        for (i, url) in cast.into_iter().enumerate().filter_map(|(i, c)| Some((i, c.photo?))) {
            let images = self.images();
            self.task(async move { images.load(&url, size, size).await }, move |a, r| {
                use slint::Model;
                if a.st.borrow().detail_epoch != epoch { return }
                let m = a.ui.global::<Details>().get_cast();
                if let Ok(b) = r && let Some(mut f) = m.row_data(i) { f.image = slint::Image::from_rgb8(b); m.set_row_data(i, f) }
            });
        }
    }
    /// Otras obras de un actor, en una cuadrícula de la que se vuelve a la ficha.
    pub fn open_person(self: &Rc<Self>, i: usize) {
        let (name, epoch, language) = { let st = self.st.borrow(); let Some(c) = st.open.as_ref().filter(|_| !st.kids).and_then(|o| o.cast.get(i)) else { return }; (c.name.clone(), st.detail_epoch, crate::settings::region(&st.settings.language).1) };
        let (http, store) = (self.http.clone(), self.store.clone());
        self.say(name.as_str().into());
        self.task(async move {
            let key = format!("persona:{language}:{}", name.trim().chars().map(lumbra_core::lang::fold).collect::<String>());
            if let Some((b, age)) = store.cached(&key)? && age < 14 * 86_400 && let Ok(Some(p)) = serde_json::from_str::<Option<people::Person>>(&b) { return Ok(Some(p)) }
            let p = people::find(&http, &name, language).await?;
            store.save_cache(&key, &serde_json::to_string(&p)?)?;
            Ok::<_, Error>(p)
        }, move |a, r| {
            if a.page() != Page::Details || a.st.borrow().detail_epoch != epoch { return }
            match r {
                Ok(Some(p)) if !p.works.is_empty() => a.leave_detail(p.name, p.works.iter().map(|w| a.rated(crate::app::from_meta(&w.meta()))).collect()),
                r => { if let Err(e) = r { note!("personas: {e}") } a.say(a.ui.global::<Str>().get_nothing()) }
            }
        });
    }
    /// Cuadrícula abierta desde la ficha: al volver tiene que aparecer esta, no la última abierta desde allí.
    fn leave_detail(self: &Rc<Self>, title: String, cards: Vec<Card>) {
        {
            let st = &mut *self.st.borrow_mut();
            let Some(o) = st.open.take() else { return };
            let image = self.ui.global::<Details>().get_item().image;
            st.trail.push((o, image, std::mem::take(&mut st.browsing)));
            st.detail_epoch += 1;
        }
        self.start_browse(Browsing::fixed(title, cards));
        self.show(Page::Browse);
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
        if o.saga.parts.len() > 1 { v.push(row("saga", o.saga.name.as_str().into(), false)) }
        let vote = self.store.vote(st.profile, &o.meta.id);
        if o.meta.id.starts_with("tt") { v.push(row("like", t.get_like(), vote == Some(true))); v.push(row("dislike", t.get_dislike(), vote == Some(false))) }
        v.push(row("download", t.get_download_action(), false));
        if o.shown.len() > 1 { v.push(row("season", t.get_download_season(), false)) }
        if o.meta.kind == "series" && !o.meta.videos.is_empty() { v.push(row("auto", t.get_auto_download(), self.is_auto(&o.meta.id, st.profile))) }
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
    /// Votar lo mismo otra vez lo quita.
    pub fn set_vote(self: &Rc<Self>, id: &str, kind: &str, name: &str, like: bool) {
        let profile = self.st.borrow().profile;
        let vote = (self.store.vote(profile, id) != Some(like)).then(|| Vote { kind: kind.into(), name: name.into(), like });
        let on = vote.is_some();
        if let Err(e) = self.store.set_vote(profile, id, vote).and_then(|()| self.store.forget_cache(&format!("foryou:{profile}:"))) { self.say(e.to_string().into()); return }
        if on { self.say(self.ui.global::<Str>().get_liked()) }
    }
    pub fn detail_action(self: &Rc<Self>, id: &str) {
        match id {
            "watched" => self.mark(None),
            "download" => self.download_default(),
            "auto" => self.toggle_auto(),
            "like" | "dislike" => {
                let item = self.st.borrow().open.as_ref().map(|o| (o.meta.id.clone(), o.meta.kind.clone(), o.meta.name.clone()));
                if let Some((id_, kind, name)) = item { self.set_vote(&id_, &kind, &name, id == "like"); self.show_extras() }
            }
            "season" => {
                let today = time::iso(time::now());
                let all = self.st.borrow().open.as_ref().map(|o| o.shown.iter().copied().filter(|i| aired(o.meta.videos[*i].released.as_deref(), &today[..10])).collect()).unwrap_or_default();
                self.download_season(all);
            }
            "trailer" => {
                let video = self.st.borrow().open.as_ref().and_then(|o| o.meta.trailers.first().cloned());
                if let Some(v) = video && !open_page(&format!("https://www.youtube.com/watch?v={v}")) { self.say(self.ui.global::<Str>().get_play_error()) }
            }
            "saga" => {
                let found = self.st.borrow().open.as_ref().map(|o| (o.saga.name.clone(), crate::sagas::cards(&o.saga)));
                if let Some((title, cards)) = found { self.leave_detail(title, cards.into_iter().map(|c| self.rated(c)).collect()) }
            }
            "similar" => {
                let found = self.st.borrow().open.as_ref().map(|o| (format!("{} · {}", self.ui.global::<Str>().get_similar(), o.meta.name), o.similar.iter().map(|s| Card { local: true, ..crate::app::from_meta(&s.meta()) }).collect()));
                if let Some((title, cards)) = found { self.leave_detail(title, cards) }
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
        self.show_cast();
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
