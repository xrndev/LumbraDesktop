//! Ver juntos a distancia: manda el último que toca algo, y los demás le siguen.
use crate::app::{App, model};
use crate::shelf::Card;
use crate::*;
use lumbra_core::Error;
use lumbra_core::sync::Client;
use lumbra_core::together::{self, News, Shared, Show};
use slint::{ComponentHandle, SharedString};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Diferencia que se corrige al recibir un cambio, y la que se corrige sin que nadie toque nada.
const NEAR: f64 = 1.2;
const DRIFT: f64 = 3.0;

struct Live {
    room: together::Room, code: String, people: Vec<String>, name: String,
    stamp: u64, version: u64, shared: Option<Shared>, at: Instant,
    /// Cambios propios de camino: lo que llegue mientras tanto ya es viejo.
    sending: u32,
    /// Se está abriendo un vídeo: sus avisos de pausa no son de nadie. Con `true`, lo ha empezado este aparato.
    settling: Option<bool>,
    fixed: Instant,
    /// Último vídeo que se ha seguido: si alguien se sale de él, no se le vuelve a abrir.
    followed: String,
}
#[derive(Default)]
pub struct Together { live: RefCell<Option<Live>>, epoch: std::cell::Cell<u64>, /** Vídeo que abrir cuando esté lista su ficha. */ wish: RefCell<Option<String>> }

fn clock(s: f64) -> String { let s = s.max(0.0) as u64; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }

impl App {
    pub fn show_room(&self) {
        let g = self.ui.global::<Room>();
        let live = self.together.live.borrow();
        g.set_inside(live.is_some());
        g.set_code(live.as_ref().map(|l| l.code.as_str()).unwrap_or_default().into());
        g.set_people(model(live.iter().flat_map(|l| &l.people).map(|p| p.as_str().into()).collect()));
    }
    pub fn open_room(&self) {
        if self.st.borrow().kids { self.say(self.ui.global::<Str>().get_not_allowed()); return }
        self.show_room();
        self.ui.global::<Room>().set_open(true);
    }
    /// Con un código entra en esa sala; sin él, crea una.
    pub fn enter_room(self: &Rc<Self>, code: Option<&str>) {
        let g = self.ui.global::<Room>();
        let Some(server) = cloud::server() else { return };
        if g.get_busy() || self.st.borrow().kids { return }
        let create = code.is_none();
        let code = match code.map(|c| Ok(c.to_string())).unwrap_or_else(together::code) { Ok(c) => c, Err(e) => { self.say(e.to_string().into()); return } };
        g.set_busy(true);
        let me = self.st.borrow().profile;
        let name = self.store.profiles().unwrap_or_default().into_iter().find(|p| p.id == me).map(|p| p.name).filter(|n| !n.is_empty()).unwrap_or_else(|| self.ui.global::<Str>().get_main_profile().to_string());
        let (client, typed, own) = (Client::new(self.http.clone(), &server), code.clone(), name.clone());
        self.task(async move { together::Room::enter(client, &typed, &name, create).await }, move |a, r| {
            let g = a.ui.global::<Room>();
            g.set_busy(false);
            match r {
                Ok((room, news)) => {
                    let _ = a.player.set("speed", "1");
                    let code = code.to_uppercase();
                    *a.together.live.borrow_mut() = Some(Live { room, code, people: vec![], name: own, stamp: 0, version: 0, shared: None, at: Instant::now(), sending: 0, settling: None, fixed: Instant::now(), followed: String::new() });
                    a.together.epoch.set(a.together.epoch.get() + 1);
                    // Quien la crea enseña el código; quien entra ya no necesita el panel.
                    if !create { g.set_open(false); a.say(a.ui.global::<Str>().get_room_in()) }
                    a.room_news(news);
                    if create { a.room_moved(None) }
                    a.listen_room();
                }
                Err(e) => a.say(a.room_error(&e)),
            }
        });
    }
    fn room_error(&self, e: &Error) -> SharedString {
        let t = self.ui.global::<Str>();
        match e { Error::Service(c) if c == "sala" => t.get_room_missing(), Error::Service(c) if c == "lleno" => t.get_room_full(), Error::Service(c) if c == "espera" => t.get_account_wait(), e => { note!("sala: {e}"); t.get_offline() } }
    }
    pub fn leave_room(self: &Rc<Self>) {
        let Some(l) = self.together.live.take() else { return };
        self.together.epoch.set(self.together.epoch.get() + 1);
        self.together.wish.take();
        self.show_room();
        self.task(async move { l.room.leave().await }, |_, r| if let Err(e) = r { note!("sala: {e}") });
    }
    fn listen_room(self: &Rc<Self>) {
        let epoch = self.together.epoch.get();
        let Some((room, stamp)) = self.together.live.borrow().as_ref().map(|l| (l.room.clone(), l.stamp)) else { return };
        self.task(async move {
            let r = room.wait(stamp).await;
            // Sin conexión no se insiste sin parar.
            if r.is_err() { tokio::time::sleep(Duration::from_secs(3)).await }
            r
        }, move |a, r| {
            if a.together.epoch.get() != epoch { return }
            match r {
                Ok(n) => a.room_news(n),
                Err(Error::Service(c)) if c == "sala" => { a.together.live.take(); a.show_room(); a.say(a.ui.global::<Str>().get_room_closed()); return }
                Err(e) => note!("sala: {e}"),
            }
            a.listen_room();
        });
    }
    fn room_news(self: &Rc<Self>, n: News) {
        let mut told = None;
        let fresh = {
            let mut held = self.together.live.borrow_mut();
            let Some(l) = held.as_mut() else { return };
            l.people = n.people;
            // Con un cambio propio de camino no se avanza el sello: se volverá a preguntar.
            if l.sending > 0 { false } else {
                l.stamp = n.stamp;
                let fresh = n.version > l.version;
                if let Some(s) = n.shared.filter(|_| fresh) {
                    l.version = n.version;
                    l.at = Instant::now().checked_sub(n.age).unwrap_or_else(Instant::now);
                    let old = l.shared.replace(s.clone());
                    if s.by != l.name { told = Some((old, s)) }
                }
                fresh
            }
        };
        self.show_room();
        if let Some((old, s)) = told { self.tell_room(old, &s) }
        if fresh { self.follow_room() }
    }
    fn tell_room(&self, old: Option<Shared>, s: &Shared) {
        let Some(old) = old.filter(|o| o.show.video == s.show.video) else { return };
        let t = self.ui.global::<Str>();
        let text = if old.paused != s.paused { if s.paused { t.get_room_paused() } else { t.get_room_resumed() } } else { t.get_room_moved() };
        self.say(format!("{} · {}", text.replace("{}", &s.by), clock(s.position)).into());
    }
    /// Pone este aparato como diga la sala.
    fn follow_room(self: &Rc<Self>) {
        let (s, at, settling, followed) = { let held = self.together.live.borrow(); let Some(l) = held.as_ref() else { return }; let Some(s) = l.shared.clone() else { return }; (s, l.at, l.settling.is_some(), l.followed.clone()) };
        let mine = self.st.borrow().playing.as_ref().map(|p| p.wanted.video().to_string());
        if mine.as_ref() == Some(&s.show.video) && self.page() == Page::Player {
            if settling || self.casting() { return }
            let _ = self.player.set("pause", if s.paused { "yes" } else { "no" });
            let (here, there) = (f64::from(self.ui.global::<Playback>().get_position()), s.expected(at.elapsed()));
            if (here - there).abs() > NEAR { self.room_seek(there) }
            return;
        }
        if s.show.video.is_empty() || s.show.video == followed { return }
        if let Some(l) = self.together.live.borrow_mut().as_mut() { l.followed = s.show.video.clone() }
        let next = self.st.borrow().playing.as_ref().and_then(|p| Some(p.wanted.meta.videos[p.wanted.next()?].id == s.show.video)).unwrap_or(false);
        if next && self.page() == Page::Player { self.play_next(); return }
        if self.page() == Page::Player { self.close_player() }
        if self.st.borrow().locked { return }
        self.ui.global::<Room>().set_open(false);
        self.go(Page::Home);
        *self.together.wish.borrow_mut() = Some(s.show.video);
        self.open_item(Card { id: s.show.id, kind: s.show.kind, name: s.show.name, poster: s.show.poster, ..Default::default() });
    }
    /// La ficha abierta ya tiene sus episodios: se empieza el que ve la sala.
    pub fn play_wish(self: &Rc<Self>) {
        let Some(video) = self.together.wish.take() else { return };
        let found = self.st.borrow().open.as_ref().and_then(|o| if o.meta.id == video { Some(None) } else { o.meta.videos.iter().position(|v| v.id == video).map(Some) });
        match found { Some(index) => self.watch(index, true), None => self.say(self.ui.global::<Str>().get_nothing()) }
    }
    fn room_seek(&self, to: f64) {
        if let Some(l) = self.together.live.borrow_mut().as_mut() { l.fixed = Instant::now() }
        self.sought(to);
        let _ = self.player.seek_to(to.max(0.0));
    }
    pub fn in_room(&self) -> bool { self.together.live.borrow().is_some() }

    /// Al abrir un vídeo. Si no es el de la sala, es que aquí se ha elegido otro: los demás lo abrirán.
    pub fn room_begins(self: &Rc<Self>) {
        let video = self.st.borrow().playing.as_ref().map(|p| p.wanted.video().to_string());
        let own = {
            let mut held = self.together.live.borrow_mut();
            let (Some(l), Some(video)) = (held.as_mut(), video) else { return };
            let own = l.shared.as_ref().is_none_or(|s| s.show.video != video);
            l.settling = Some(own);
            l.followed = video;
            own
        };
        // En pausa hasta que aquí se vea: así nadie se adelanta.
        if own { self.room_push(Some(true), None) }
    }
    /// Alguien ha movido el vídeo en este aparato.
    pub fn room_moved(self: &Rc<Self>, to: Option<f64>) { if self.together.live.borrow().as_ref().is_some_and(|l| l.settling.is_none()) { self.room_push(None, to) } }
    pub fn room_paused(self: &Rc<Self>, paused: bool) {
        let mine = self.together.live.borrow().as_ref().is_some_and(|l| l.settling.is_none() && l.shared.as_ref().is_none_or(|s| s.paused != paused));
        if mine && self.page() == Page::Player { self.room_push(Some(paused), None) }
    }
    /// Cada vez que avanza el reloj del vídeo.
    pub fn room_tick(self: &Rc<Self>, t: f64) {
        let settled = { let mut held = self.together.live.borrow_mut(); let Some(l) = held.as_mut() else { return }; l.settling.take() };
        match settled {
            Some(true) => { self.room_push(Some(false), None); return }
            Some(false) => { self.follow_room(); return }
            None => {}
        }
        let to = {
            let held = self.together.live.borrow();
            let Some((l, s)) = held.as_ref().and_then(|l| Some((l, l.shared.as_ref()?))) else { return };
            // Tras corregir hay que dejar que cargue.
            if s.paused || l.fixed.elapsed() < Duration::from_secs(8) || l.sending > 0 { return }
            s.expected(l.at.elapsed())
        };
        let g = self.ui.global::<Playback>();
        let video = self.st.borrow().playing.as_ref().map(|p| p.wanted.video().to_string());
        let same = self.together.live.borrow().as_ref().and_then(|l| Some(Some(&l.shared.as_ref()?.show.video) == video.as_ref())).unwrap_or(false);
        if same && !g.get_paused() && !self.casting() && (t - to).abs() > DRIFT && to < f64::from(g.get_duration()) { self.room_seek(to) }
    }
    fn room_push(self: &Rc<Self>, paused: Option<bool>, to: Option<f64>) {
        let g = self.ui.global::<Playback>();
        let Some((show, at)) = self.st.borrow().playing.as_ref().map(|p| {
            let m = &p.wanted.meta;
            (Show { id: m.id.clone(), kind: m.kind.clone(), name: m.name.clone(), poster: m.poster.clone(), video: p.wanted.video().to_string() }, p.aim())
        }).filter(|(s, _)| !s.id.is_empty()) else { return };
        let (room, shared) = {
            let mut held = self.together.live.borrow_mut();
            let Some(l) = held.as_mut() else { return };
            let shared = Shared { show, paused: paused.unwrap_or_else(|| g.get_paused()), position: to.unwrap_or(at).max(0.0), by: l.name.clone() };
            l.shared = Some(shared.clone());
            l.at = Instant::now();
            l.fixed = Instant::now();
            l.sending += 1;
            (l.room.clone(), shared)
        };
        let epoch = self.together.epoch.get();
        self.task(async move { room.send(&shared).await }, move |a, r| {
            if a.together.epoch.get() != epoch { return }
            if let Some(l) = a.together.live.borrow_mut().as_mut() { l.sending = l.sending.saturating_sub(1); if let Ok(n) = &r && l.sending == 0 { l.version = l.version.max(n.version) } }
            if let Err(e) = r { note!("sala: {e}") }
        });
    }
}
