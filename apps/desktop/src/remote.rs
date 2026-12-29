//! Mandar en otro aparato de casa y pasar de uno a otro lo que se ve. Obedecen el ordenador y la tele; manda cualquiera.
use crate::app::{App, model};
use crate::shelf::Card;
use crate::*;
use lumbra_core::link::{self, Ask, Peer, Press, State};
use lumbra_core::together::Show;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// Más no caben en el almacén de claves de Windows.
const MAX: usize = 8;
/// Quién puede mandar aquí y en quién se manda desde aquí.
const HERE: &str = "mandos";
const THERE: &str = "aparatos";
const BEAT: Duration = Duration::from_secs(4);

#[derive(Default)]
pub struct Remote {
    // Este aparato obedece.
    allowed: Arc<Mutex<Vec<Peer>>>, state: RefCell<Option<watch::Sender<State>>>, listening: RefCell<Option<tokio::sync::oneshot::Sender<()>>>, clock: Timer,
    // Este aparato manda.
    peers: RefCell<Vec<Peer>>, talk: RefCell<Option<mpsc::UnboundedSender<Ask>>>, epoch: Cell<u64>, theirs: RefCell<State>, at: Cell<usize>,
}

fn load(name: &str) -> Vec<Peer> { settings::secret(name).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default() }
fn save(name: &str, v: &[Peer]) {
    let text = if v.is_empty() { String::new() } else { serde_json::to_string(v).unwrap_or_default() };
    if let Err(e) = settings::set_secret(name, &text) { note!("aparatos: {e}") }
}
fn remember(list: &mut Vec<Peer>, p: Peer) { list.push(p); if list.len() > MAX { list.remove(0); } }
fn clock(s: f32) -> String { let s = s.max(0.0) as u64; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }
fn press(p: Press) -> SharedString {
    match p { Press::Up => Key::UpArrow, Press::Down => Key::DownArrow, Press::Left => Key::LeftArrow, Press::Right => Key::RightArrow, Press::Ok => Key::Return, Press::Back => Key::Escape, Press::Home => Key::Home }.into()
}
fn read_press(s: &str) -> Option<Press> {
    Some(match s { "up" => Press::Up, "down" => Press::Down, "left" => Press::Left, "right" => Press::Right, "ok" => Press::Ok, "back" => Press::Back, "home" => Press::Home, _ => return None })
}

impl App {
    // ---- Obedecer ----
    /// Solo escucha si hay algún mando emparejado.
    pub fn start_remote(self: &Rc<Self>) {
        *self.remote.peers.borrow_mut() = load(THERE);
        if self.touch() { return }
        let v = load(HERE);
        let any = !v.is_empty();
        if let Ok(mut a) = self.remote.allowed.lock() { *a = v }
        if any { self.serve_remote() }
    }
    fn serve_remote(self: &Rc<Self>) {
        if self.remote.listening.borrow().is_some() { return }
        let (stop, mut stopped) = tokio::sync::oneshot::channel();
        *self.remote.listening.borrow_mut() = Some(stop);
        let (tell, state) = watch::channel(self.remote_state());
        *self.remote.state.borrow_mut() = Some(tell);
        let allowed = self.remote.allowed.clone();
        self.task(async move {
            let door = link::listen().await?;
            // Al soltarse se cortan también las conexiones abiertas.
            let mut open = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    _ = &mut stopped => return Ok(()),
                    Some(_) = open.join_next(), if !open.is_empty() => {}
                    s = door.accept(), if open.len() < 16 => match s {
                        Ok((s, _)) => { let peers = allowed.lock().map(|a| a.clone()).unwrap_or_default(); open.spawn(attend(s, peers, state.clone())); }
                        Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
                    },
                }
            }
        }, |a, r: lumbra_core::Result<()>| if let Err(e) = r { note!("mando: {e}"); a.remote.listening.take(); });
        self.remote.clock.start(TimerMode::Repeated, Duration::from_secs(1), || crate::app::with(|a| a.tell_remote()));
    }
    fn tell_remote(&self) {
        // Nadie escuchando: una copia es la que espera a los que lleguen.
        let held = self.remote.state.borrow();
        let Some(tell) = held.as_ref().filter(|t| t.receiver_count() > 1) else { return };
        let now = self.remote_state();
        tell.send_if_modified(|old| { let new = *old != now; if new { *old = now } new });
    }
    fn remote_state(&self) -> State {
        let (g, u) = (self.ui.global::<Playback>(), self.ui.global::<Ui>());
        let st = self.st.borrow();
        let mut s = State { typing: u.get_typing(), closed: st.kids || st.locked, volume: g.get_volume(), ..Default::default() };
        if self.page() == Page::Player && let Some(p) = &st.playing {
            let m = &p.wanted.meta;
            s.title = p.wanted.title.clone();
            s.show = (!m.id.is_empty()).then(|| Show { id: m.id.clone(), kind: m.kind.clone(), name: m.name.clone(), poster: m.poster.clone(), video: p.wanted.video().into() });
            (s.paused, s.position, s.duration, s.next) = (g.get_paused(), p.aim() as f32, g.get_duration(), g.get_has_next());
        }
        s
    }
    /// Una orden de un mando emparejado.
    fn heed(self: &Rc<Self>, ask: Ask) {
        let g = self.ui.global::<Playback>();
        let playing = self.page() == Page::Player;
        let w = self.ui.window();
        let key = |t: SharedString| { w.dispatch_event(WindowEvent::KeyPressed { text: t.clone() }); w.dispatch_event(WindowEvent::KeyReleased { text: t }) };
        match ask {
            Ask::Here => {}
            Ask::Press(Press::Home) => { if playing { self.close_player() } self.go(Page::Home) }
            Ask::Press(p) => key(press(p)),
            Ask::Text(t) => {
                let t: String = t.chars().filter(|c| !c.is_control()).take(200).collect();
                // Con un campo abierto se escribe en él; si no, se busca.
                if self.ui.global::<Ui>().get_typing() && self.page() != Page::Search { for c in t.chars() { key(c.to_string().into()) } }
                else { if playing { self.close_player() } self.go(Page::Search); if self.page() == Page::Search { self.heard(&t) } }
            }
            Ask::Pause(p) if playing => if g.get_paused() != p { g.invoke_toggle() },
            Ask::By(s) if playing && s.is_finite() => g.invoke_seek_by(s),
            Ask::To(s) if playing && s.is_finite() => g.invoke_seek_to(s.max(0.0)),
            Ask::Next if playing && g.get_has_next() => self.play_next(),
            Ask::Volume(v) if v.is_finite() => self.set_volume(v.clamp(0.0, 100.0)),
            Ask::Open { show, at } => self.open_show(show, Some(at)),
            _ => {}
        }
        // Lo que cambia enseguida se cuenta ya, sin esperar al reloj.
        Timer::single_shot(Duration::from_millis(120), || crate::app::with(|a| a.tell_remote()));
    }
    /// Enseña el código para que otro aparato mande en este.
    pub fn offer_remote(self: &Rc<Self>) {
        let peer = match Peer::new(&crate::device::name()) { Ok(p) => p, Err(e) => { self.say(e.to_string().into()); return } };
        let given = peer.clone();
        self.ui.global::<Pair>().set_linking(true);
        self.offer(async move { Ok(serde_json::json!({ "link": given }).to_string().into_bytes()) }, move |a| {
            let list = { let Ok(mut l) = a.remote.allowed.lock() else { return }; remember(&mut l, peer); l.clone() };
            save(HERE, &list);
            a.serve_remote();
            a.say(a.ui.global::<Str>().get_remote_ready());
            if a.page() == Page::Settings { a.show_settings() }
        });
    }
    pub fn remotes(&self) -> usize { self.remote.allowed.lock().map_or(0, |a| a.len()) }
    pub fn forget_remotes(&self) {
        if let Ok(mut a) = self.remote.allowed.lock() { a.clear() }
        self.remote.listening.take();
        self.remote.state.take();
        self.remote.clock.stop();
        save(HERE, &[]);
    }

    // ---- Mandar ----
    pub fn devices(&self) -> Vec<String> { self.remote.peers.borrow().iter().map(|p| p.name.clone()).collect() }
    pub fn learn_device(self: &Rc<Self>, p: Peer) {
        let at = { let mut l = self.remote.peers.borrow_mut(); l.retain(|x| x.name != p.name); remember(&mut l, p); save(THERE, &l); l.len() - 1 };
        self.connect_device(at, None);
    }
    pub fn forget_device(self: &Rc<Self>, i: usize) {
        { let mut l = self.remote.peers.borrow_mut(); if i >= l.len() { return } l.remove(i); save(THERE, &l); }
        self.hang_up();
        if self.remote.peers.borrow().is_empty() { self.ui.global::<Mando>().set_open(false) } else { self.connect_device(0, None) }
    }
    pub fn open_remote(self: &Rc<Self>) {
        if self.remote.peers.borrow().is_empty() { self.open_take(); self.ui.global::<Pair>().set_linking(true); return }
        let at = self.remote.at.get().min(self.remote.peers.borrow().len() - 1);
        self.connect_device(at, None);
    }
    pub fn hang_up(&self) {
        self.remote.epoch.set(self.remote.epoch.get() + 1);
        self.remote.talk.take();
    }
    /// `first`: lo que se le pide nada más encontrarlo.
    pub fn connect_device(self: &Rc<Self>, i: usize, first: Option<Ask>) {
        let Some(peer) = self.remote.peers.borrow().get(i).cloned() else { return };
        self.hang_up();
        self.remote.at.set(i);
        let epoch = self.remote.epoch.get();
        let g = self.ui.global::<Mando>();
        g.set_devices(model(self.devices().iter().map(|n| n.as_str().into()).collect()));
        g.set_at(i as i32);
        g.set_step(0);
        g.set_open(true);
        self.show_remote(State::default());
        self.task(async move { link::connect(&peer).await }, move |a, r| {
            if a.remote.epoch.get() != epoch { return }
            let g = a.ui.global::<Mando>();
            let (ip, (mut from, mut to)) = match r { Ok(v) => v, Err(e) => { note!("mando: {e}"); g.set_step(2); return } };
            { let mut l = a.remote.peers.borrow_mut(); if let Some(p) = l.get_mut(i) && p.ip != ip { p.ip = ip; save(THERE, &l) } }
            g.set_step(1);
            let (talk, mut asks) = mpsc::unbounded_channel::<Ask>();
            if let Some(f) = first { let _ = talk.send(f); }
            *a.remote.talk.borrow_mut() = Some(talk);
            a.task(async move {
                loop {
                    let next = match tokio::time::timeout(BEAT, asks.recv()).await { Ok(Some(q)) => q, Ok(None) => return, Err(_) => Ask::Here };
                    if to.send(&next).await.is_err() { return }
                }
            }, |_, ()| {});
            a.task(async move {
                while let Ok(s) = from.next::<State>().await {
                    let _ = slint::invoke_from_event_loop(move || crate::app::with(|a| if a.remote.epoch.get() == epoch { a.show_remote(s) }));
                }
            }, move |a, ()| if a.remote.epoch.get() == epoch { a.hang_up(); a.ui.global::<Mando>().set_step(2) });
        });
    }
    fn show_remote(&self, s: State) {
        let g = self.ui.global::<Mando>();
        g.set_title(s.title.as_str().into());
        g.set_paused(s.paused);
        g.set_typing(s.typing);
        g.set_volume(s.volume);
        g.set_next(s.next);
        g.set_progress(if s.duration > 0.0 { (s.position / s.duration).clamp(0.0, 1.0) } else { 0.0 });
        g.set_time(if s.duration > 0.0 { format!("{} / {}", clock(s.position), clock(s.duration)) } else { String::new() }.into());
        g.set_can_bring(s.show.is_some() && !self.st.borrow().kids);
        *self.remote.theirs.borrow_mut() = s;
    }
    fn tell_device(&self, a: Ask) { if let Some(t) = &*self.remote.talk.borrow() { let _ = t.send(a); } }
    pub fn remote_press(&self, id: &str) {
        let now = self.remote.theirs.borrow().clone();
        self.tell_device(match id {
            "toggle" => Ask::Pause(!now.paused), "next" => Ask::Next, "rewind" => Ask::By(-10.0), "forward" => Ask::By(10.0),
            "louder" => Ask::Volume(now.volume + 5.0), "quieter" => Ask::Volume(now.volume - 5.0),
            id => match read_press(id) { Some(p) => Ask::Press(p), None => return },
        });
        // Sin esperar la respuesta: dos toques seguidos cuentan los dos.
        if id == "toggle" { let mut s = now; s.paused = !s.paused; self.show_remote(s) }
        else if id == "louder" || id == "quieter" { let mut s = now; s.volume = (s.volume + if id == "louder" { 5.0 } else { -5.0 }).clamp(0.0, 100.0); self.show_remote(s) }
    }
    pub fn remote_seek(&self, part: f32) { let d = self.remote.theirs.borrow().duration; if d > 0.0 { self.tell_device(Ask::To(part * d)) } }
    pub fn remote_text(&self, t: &str) { if !t.trim().is_empty() { self.tell_device(Ask::Text(t.into())) } }
    /// Sigue aquí lo que se ve allí, y allí queda en pausa.
    pub fn bring(self: &Rc<Self>) {
        let s = self.remote.theirs.borrow().clone();
        let Some(show) = s.show else { return };
        self.tell_device(Ask::Pause(true));
        self.ui.global::<Mando>().set_open(false);
        // Que salga la pausa antes de colgar.
        Timer::single_shot(Duration::from_millis(400), || crate::app::with(|a| if !a.ui.global::<Mando>().get_open() { a.hang_up() }));
        self.open_show(show, Some(s.position.into()));
    }
    /// Sigue allí lo que se ve aquí.
    pub fn send_device(self: &Rc<Self>, i: usize) {
        let show = self.st.borrow().playing.as_ref().map(|p| {
            let m = &p.wanted.meta;
            (Show { id: m.id.clone(), kind: m.kind.clone(), name: m.name.clone(), poster: m.poster.clone(), video: p.wanted.video().into() }, p.position())
        }).filter(|s| !s.0.id.is_empty());
        let Some((show, at)) = show else { self.say(self.ui.global::<Str>().get_not_supported()); return };
        self.ui.global::<Cast>().set_open(false);
        self.back();
        self.connect_device(i, Some(Ask::Open { show, at }));
    }
    /// Abre una obra y empieza un vídeo suyo en ese segundo.
    pub fn open_show(self: &Rc<Self>, show: Show, at: Option<f64>) {
        { let st = self.st.borrow(); if st.locked || st.kids { return } }
        if self.page() == Page::Player { self.close_player() }
        self.go(Page::Home);
        self.open_item(Card { id: show.id, kind: show.kind, name: show.name, poster: show.poster, ..Default::default() });
        self.together.wish(show.video, at.filter(|a| a.is_finite()));
    }
}

/// Una conexión: lo que pide va al hilo de la interfaz y el estado sale cada vez que cambia.
async fn attend(s: tokio::net::TcpStream, peers: Vec<Peer>, mut state: watch::Receiver<State>) {
    let Ok((_, (mut from, mut to))) = link::greet(s, &peers).await else { return };
    let read = async {
        while let Ok(q) = from.next::<Ask>().await {
            if q != Ask::Here { let _ = slint::invoke_from_event_loop(move || crate::app::with(|a| a.heed(q))); }
        }
    };
    let write = async {
        loop {
            let now = state.borrow_and_update().clone();
            if to.send(&now).await.is_err() { return }
            if let Ok(Err(_)) = tokio::time::timeout(BEAT, state.changed()).await { return }
        }
    };
    tokio::select! { () = read => {}, () = write => {} }
}
/// Lo que trae el código de otro aparato, si es para mandar en él.
pub fn peer_in(all: &serde_json::Value) -> Option<Peer> { serde_json::from_value(all.get("link")?.clone()).ok() }
