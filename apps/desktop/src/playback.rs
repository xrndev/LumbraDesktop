//! Reproducción: pistas, subtítulos, progreso y siguiente episodio.
use crate::app::{App, model};
use crate::flags::mark;
use crate::settings::{self, Skip};
use crate::sources::{Habit, Wanted, file_key};
use crate::*;
use lumbra_core::addon::{Found, Meta, Subtitle};
use lumbra_core::lang::{self, Lang};
use lumbra_core::skip::{self, Kind, Segment};
use lumbra_core::store::Progress;
use lumbra_core::{Error, voice};
use lumbra_mpv::{Event, Player};
use slint::{ComponentHandle, SharedString};
use std::rc::Rc;
use std::time::Instant;

pub struct Playing {
    pub wanted: Wanted, pub group: Option<String>,
    /// Archivo y lenguajes que decía su nombre; nada si se abrió a mano.
    source: Option<(String, Vec<Lang>)>,
    /// Variante de las pistas que solo dicen "español".
    spanish: Option<Lang>,
    position: f64, duration: f64, saved: Instant,
    /// Subtítulos externos que aún no se han cargado en mpv.
    pub external: Vec<(Lang, Subtitle)>,
    /// Los ya cargados en el reproductor, que se pierden al reabrir el vídeo.
    loaded: Vec<(Lang, Subtitle)>,
    /// Ya se eligieron audio y subtítulos.
    chosen: bool, audio_ok: bool,
    /// Para volver a abrirlo al analizar la voz.
    url: String, headers: Vec<String>,
    segments: Vec<Segment>,
    /// Momento en que apareció el aviso del siguiente episodio.
    next_at: Option<f64>,
    /// El usuario prefiere quedarse en este.
    stay: bool,
    /// Se ha llegado a los créditos.
    finished: bool,
    /// Inicio de los tramos ya saltados solos: si se vuelve atrás, no se insiste.
    jumped: Vec<f64>,
    listening: bool,
    /// Lo último que se dijo a los controles de fuera: cuándo, segundo y si estaba en pausa.
    told: Option<(Instant, f64, bool)>,
    /// Segundo en el que se abrió, por si falla antes de empezar.
    from: f64,
    /// Último salto pedido: el final puede llegar antes que la nueva posición.
    goal: Option<(Instant, f64)>,
    /// Ya se ha vuelto a abrir la misma fuente tras un corte.
    again: bool,
    /// Ya se ha buscado el episodio siguiente.
    ahead: bool,
    /// Cómo es la fuente, para buscar otra igual si va bien. Se vacía al apuntarla.
    habit: Option<Habit>,
}
/// Segundos cargando sin avanzar antes de dar la fuente por perdida.
const STUCK: u64 = 35;
/// Segundos que dura el aviso del siguiente episodio.
const COUNTDOWN: f64 = 10.0;

pub struct MpvTrack {
    pub lang: Option<Lang>, pub id: String, pub kind: String, code: String, title: String, codec: String, pub selected: bool,
    /// Es el segundo subtítulo, no el principal.
    pub second: bool,
    /// De dónde ha salido, si no va dentro del vídeo.
    pub file: String,
}
impl MpvTrack {
    /// Solo traduce carteles.
    pub fn forced(&self) -> bool { let t = self.title.to_lowercase(); t.contains("forc") || t.contains("forz") }
}

fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Idiomas elegidos a mano para una obra: valen para el resto de sus episodios.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Choice {
    #[serde(default)] audio: Option<Lang>,
    /// Nada si no se ha tocado; vacío si se han quitado.
    #[serde(default)] subtitles: Option<Vec<Lang>>,
    /// Desfase de los subtítulos y versión para la que vale: en otra no coincidiría.
    #[serde(default)] delay: Option<(String, f64)>,
    /// Ajuste automático de un fichero de subtítulos.
    #[serde(default)] pub fine: Option<crate::captions::Fine>,
    #[serde(default)] look: Option<settings::Look>,
    /// La clase de fuente que ha ido bien.
    #[serde(default)] habit: Option<Habit>,
}
impl Playing {
    pub fn source_key(&self) -> Option<String> { self.source.as_ref().map(|s| s.0.clone()) }
    pub fn externals(&self) -> impl Iterator<Item = &(Lang, Subtitle)> { self.external.iter().chain(&self.loaded) }
    /// Dirección, cabeceras y duración, para escucharlo aparte.
    pub fn sound(&self) -> (String, Vec<String>, f64) { (self.url.clone(), self.headers.clone(), self.duration) }
    pub fn position(&self) -> f64 { if self.position > 0.0 { self.position } else { self.from } }
    /// Hacia dónde va si acaba de saltar, también si es hacia atrás.
    pub fn aim(&self) -> f64 { self.goal.filter(|g| g.0.elapsed().as_secs() < 2).map_or(self.position(), |g| g.1) }
    fn reached(&self) -> f64 { self.goal.filter(|g| g.0.elapsed().as_secs() < 4).map_or(self.position, |g| g.1.max(self.position)) }
    /// Dirección, cabeceras, título, nombre del archivo y segundo.
    pub fn for_tv(&self) -> (String, Vec<(String, String)>, String, String, f64) {
        let name = self.source.as_ref().map(|s| s.0.split('|').next().unwrap_or("").to_string()).filter(|n| n.contains('.')).unwrap_or_else(|| self.url.clone());
        (self.url.clone(), self.headers.iter().filter_map(|h| h.split_once(": ")).map(|(k, v)| (k.into(), v.into())).collect(), self.wanted.title.clone(), name, self.position)
    }
}

impl App {
    /// La clase de fuente con la que le ha ido bien a este perfil en esa serie.
    pub fn habit(&self, meta: &str) -> Option<Habit> { self.store.setting::<Choice>(self.st.borrow().profile, &format!("tracks:{meta}")).ok().flatten()?.habit }
    /// Versión de lo que se ve: los episodios de un mismo grupo llevan el mismo desfase.
    fn version(&self) -> Option<String> { let st = self.st.borrow(); let p = st.playing.as_ref()?; Some(p.group.clone().or_else(|| p.source_key()).unwrap_or_else(|| p.wanted.video().into())) }
    fn look(&self) -> settings::Look { self.choice().look.unwrap_or_else(|| self.st.borrow().settings.look()) }
    pub fn choice(&self) -> Choice {
        let st = self.st.borrow();
        st.playing.as_ref().filter(|p| !p.wanted.meta.id.is_empty()).and_then(|p| self.store.setting(st.profile, &format!("tracks:{}", p.wanted.meta.id)).ok().flatten()).unwrap_or_default()
    }
    pub fn remember(&self, change: impl FnOnce(&mut Choice)) {
        let mut c = self.choice();
        change(&mut c);
        let st = self.st.borrow();
        if let Some(p) = st.playing.as_ref().filter(|p| !p.wanted.meta.id.is_empty()) { let _ = self.store.set_setting(st.profile, &format!("tracks:{}", p.wanted.meta.id), &c); }
    }
    /// Subtítulos elegidos por el usuario.
    pub fn choose_by_hand(self: &Rc<Self>, id: &str) {
        if id == "translate" { self.translate_subtitles(); return }
        let l = match id.strip_prefix('x').and_then(|i| i.parse::<usize>().ok()) {
            Some(i) => self.st.borrow().playing.as_ref().and_then(|p| p.external.get(i).map(|e| e.0)),
            None => self.tracks().iter().find(|t| t.kind == "sub" && t.id == id).and_then(|t| t.lang),
        };
        if id == "no" { self.remember(|c| c.subtitles = Some(vec![])) } else if let Some(l) = l { self.remember(|c| c.subtitles = Some(vec![l])) }
        // Los externos que lleguen después no cambian lo elegido.
        if let Some(p) = &mut self.st.borrow_mut().playing { p.chosen = true }
        self.pick_subtitle(id);
    }

    /// Saca de la lista el primer subtítulo externo de ese idioma, para cargarlo.
    pub fn take_external(&self, want: impl Fn(Lang) -> bool) -> Option<(Lang, Subtitle)> {
        let mut st = self.st.borrow_mut();
        let p = st.playing.as_mut()?;
        let s = p.external.remove(p.external.iter().position(|e| want(e.0))?);
        p.loaded.push(s.clone());
        Some(s)
    }
    /// Lo que llegue después ya no cambia los subtítulos.
    pub fn stop_choosing(&self) { if let Some(p) = &mut self.st.borrow_mut().playing { p.chosen = true } }

    /// Retraso puesto a mano para esta versión.
    pub fn own_delay(&self) -> f64 { self.choice().delay.filter(|d| self.version().as_ref() == Some(&d.0)).map_or(0.0, |d| d.1) }

    // ---- Tele ----
    /// Vídeo en marcha, para saber si sigue siendo el mismo.
    pub fn watching(&self) -> Option<String> { self.st.borrow().playing.as_ref().map(|p| p.url.clone()) }
    pub fn set_clock(self: &Rc<Self>, t: f64) {
        let g = self.ui.global::<Playback>();
        g.set_position(t as f32);
        g.set_position_text(clock(t).into());
        let due = { let mut st = self.st.borrow_mut(); let Some(p) = &mut st.playing else { return }; p.position = t; p.saved.elapsed().as_secs() >= 10 };
        if due { self.save_position() }
        self.count_time();
    }
    pub fn finish_playing(&self) { if let Some(p) = &mut self.st.borrow_mut().playing { p.finished = true } }
    /// Vuelve a abrir aquí lo que estaba en la tele.
    pub fn reopen(self: &Rc<Self>, at: f64) {
        let Some(url) = self.watching() else { return };
        if let Some(p) = &mut self.st.borrow_mut().playing { p.chosen = false }
        let _ = self.player.set("start", &format!("{at:.0}"));
        let _ = self.player.set("secondary-sid", "no");
        let _ = self.player.set("pause", "no");
        self.buffering(true);
        if let Err(e) = self.player.load(&url) { self.say(e.to_string().into()) }
    }

    /// Sin ventana no hay dónde dibujar: se para y queda pendiente de abrirse, en pausa, en el mismo punto.
    #[cfg(target_os = "android")]
    pub fn suspend(&self) {
        if self.page() != Page::Player || self.casting() || self.waiting.borrow().is_some() { return }
        let Some(url) = self.watching() else { return };
        self.save_position();
        let at = { let mut st = self.st.borrow_mut(); let Some(p) = &mut st.playing else { return }; p.chosen = false; let back = std::mem::take(&mut p.loaded); p.external.splice(0..0, back); p.position };
        let _ = self.player.set("pause", "yes");
        let _ = self.player.stop();
        let _ = self.player.set("start", &format!("{at:.0}"));
        *self.waiting.borrow_mut() = Some(url);
    }

    // ---- Controles de fuera: auriculares, avisos y ventana flotante del móvil ----
    /// `force`: ha cambiado algo; si no, solo se avisa cuando el reloj de fuera ya no coincide.
    fn tell(&self, force: bool) {
        if !crate::device::touch() || self.casting() { return }
        let g = self.ui.global::<Playback>();
        let st = &mut *self.st.borrow_mut();
        let Some(p) = &mut st.playing else { return };
        let paused = g.get_paused();
        let speed = self.player.get("speed").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let off = p.told.is_none_or(|(at, pos, was)| (pos + if was { 0.0 } else { at.elapsed().as_secs_f64() * speed } - p.position).abs() > 2.0);
        if !force && !off { return }
        p.told = Some((Instant::now(), p.position, paused));
        crate::device::playing(Some(crate::device::Now { title: p.wanted.title.clone(), paused, position: p.position, duration: p.duration, speed, next: p.wanted.next().is_some() }));
    }
    pub fn obey(self: &Rc<Self>, o: crate::device::Order) {
        use crate::device::Order::*;
        if self.page() != Page::Player { return }
        let g = self.ui.global::<Playback>();
        match o {
            Play | Pause => if g.get_paused() == (o == Play) { if self.casting() { self.tv_toggle() } else { let _ = self.player.set("pause", if o == Play { "no" } else { "yes" }); } },
            Next => if g.get_has_next() { self.play_next() },
            Forward => g.invoke_seek_by(10.0),
            Back => g.invoke_seek_by(-10.0),
            Seek(s) => g.invoke_seek_to(s as f32),
        }
    }

    // ---- Ventana flotante ----
    /// En el móvil la pone Android: `now`, ya; si no, queda preparada para cuando se salga con el vídeo en marcha.
    pub fn float_window(&self, now: bool) {
        let size = |k: &str| self.player.get(k).and_then(|v| v.parse().ok()).unwrap_or(0);
        let playing = self.page() == Page::Player && !self.casting() && !self.ui.global::<Playback>().get_paused();
        crate::device::float(playing, now, (size("dwidth"), size("dheight")));
    }
    pub fn float(&self) {
        let u = self.ui.global::<Ui>();
        let on = !u.get_floating();
        let w = self.ui.window();
        if on {
            if self.fullscreen.replace(false) { w.set_fullscreen(false) }
            self.before_float.set(Some(w.size().to_logical(w.scale_factor())));
            u.set_floating(true);
            w.set_size(slint::LogicalSize::new(480.0, 270.0));
        } else {
            u.set_floating(false);
            if let Some(s) = self.before_float.take() { w.set_size(s) }
        }
    }

    /// Vídeo o enlace pasado por la línea de órdenes.
    pub fn open_external(self: &Rc<Self>, target: &str) {
        let web = target.starts_with("http://") || target.starts_with("https://");
        let path = std::path::Path::new(target);
        if !web && !path.is_file() { return }
        let name = path.file_stem().map_or(target.into(), |s| s.to_string_lossy().into_owned());
        let wanted = Wanted { meta: Meta { id: String::new(), name: name.clone(), ..Default::default() }, index: None, title: name };
        self.begin(target, wanted, None);
    }

    /// Reproduce una dirección que viene de un addon, un plugin o un servicio debrid.
    pub fn play(self: &Rc<Self>, url: &str, wanted: Wanted, found: Option<Found>) {
        // Solo red: un addon no debe poder abrir ficheros locales ni otros protocolos de mpv.
        if !(url.starts_with("http://") || url.starts_with("https://")) { self.say(self.ui.global::<Str>().get_not_supported()); return }
        let external = self.st.borrow().settings.external_player.clone();
        if !external.is_empty() {
            if std::process::Command::new(&external).arg(url).spawn().is_err() { self.say(self.ui.global::<Str>().get_play_error()) }
            return;
        }
        self.begin(url, wanted, found);
    }

    /// `url` puede ser un fichero de este equipo: solo desde la línea de órdenes o las descargas.
    pub fn begin(self: &Rc<Self>, url: &str, wanted: Wanted, found: Option<Found>) {
        if self.time_up() { return }
        self.save_position();
        self.leave_tv(false);
        // La velocidad se mantiene de un episodio a otro, no entre obras.
        let same = self.st.borrow().playing.as_ref().is_some_and(|p| p.wanted.meta.id == wanted.meta.id);
        if !same && !std::mem::take(&mut self.st.borrow_mut().keep_speed) { let _ = self.player.set("speed", "1"); }
        let g = self.ui.global::<Playback>();
        g.set_title(wanted.title.as_str().into());
        self.buffering(true);
        g.set_position(0.0);
        g.set_duration(0.0);
        g.set_position_text("0:00".into());
        g.set_duration_text("0:00".into());
        g.set_has_next(wanted.next().is_some());
        g.set_skip("".into());
        g.set_next_in(-1);
        g.set_next_title(wanted.next().map(|i| &wanted.meta.videos[i]).map(|v| format!("{}×{:02}  {}", v.season.unwrap_or(1), v.episode.unwrap_or(1), v.title.as_deref().unwrap_or(""))).unwrap_or_default().into());
        g.set_can_switch(!wanted.meta.id.is_empty());
        g.set_sources(model(vec![]));
        g.set_audio(model(vec![]));
        g.set_subtitles(model(vec![]));
        self.ui.global::<Ui>().set_toast("".into());

        let profile = self.st.borrow().profile;
        let kept = self.st.borrow_mut().resume_at.take().filter(|p| p.0 == wanted.video() && p.1 > 5.0).map(|p| p.1 + 2.0);
        let resume = kept.or_else(|| self.store.progress(profile, wanted.video()).ok().flatten().filter(|p| !p.watched && p.position > 30.0).map(|p| p.position));
        let p = &self.player;
        let _ = p.command(&["change-list", "http-header-fields", "clr", ""]);
        let headers: Vec<String> = found.iter().flat_map(|f| &f.stream.behavior_hints.proxy_headers.request)
            .filter(|(k, v)| !k.contains(['\r', '\n']) && !v.contains(['\r', '\n'])).map(|(k, v)| format!("{k}: {v}")).collect();
        for h in &headers { let _ = p.command(&["change-list", "http-header-fields", "append", h]); }
        let _ = p.set("start", &resume.map_or("none".into(), |s| format!("{:.0}", s - 4.0)));
        let _ = p.set("aid", "auto");
        let _ = p.set("sid", "no");
        let _ = p.set("secondary-sid", "no");
        let _ = p.set("sub-speed", "1");
        self.fine_on.take();
        let _ = p.set("pause", "no");
        let (kind, id, video) = (wanted.meta.kind.clone(), wanted.meta.id.clone(), wanted.video().to_string());
        let own: Vec<Subtitle> = found.iter().flat_map(|f| f.stream.subtitles.clone()).collect();
        self.st.borrow_mut().playing = Some(Playing {
            source: found.as_ref().map(|f| (file_key(f), f.release.languages.audio.clone())), spanish: None,
            wanted, habit: found.as_ref().map(Habit::of), group: found.and_then(|f| f.stream.behavior_hints.binge_group), position: 0.0, duration: 0.0, saved: Instant::now(), external: vec![], loaded: vec![], chosen: false, audio_ok: false,
            url: url.into(), headers, segments: vec![], next_at: None, stay: false, finished: false, jumped: vec![], listening: false, told: None, from: resume.map_or(0.0, |s| s - 2.0), goal: None, again: false, ahead: false,
        });
        let _ = self.player.set("sub-delay", &self.own_delay().to_string());
        self.apply_look(&self.look());
        self.room_begins();
        self.add_subtitles(own);
        *self.waiting.borrow_mut() = Some(url.into());
        { let st = &mut *self.st.borrow_mut(); for s in [&mut st.home, &mut st.search, &mut st.library, &mut st.browse] { s.release() } }
        self.show(Page::Player);
        crate::device::set(true);
        crate::device::screen(crate::device::Screen::Video { wide: true });
        self.eye.reset();
        self.show_fit();
        self.fitting.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(400), || if let Some(a) = crate::app::app() { a.refit() });
        if self.video_ready.get() { self.load_waiting() } else { self.ui.window().request_redraw() }

        if id.is_empty() { return }
        let urls: Vec<String> = self.st.borrow().addons.iter().filter(|a| a.enabled && a.manifest.provides("subtitles", &kind, &video)).map(|a| a.url.clone()).collect();
        for u in urls {
            let (client, kind, video, v2) = (self.addon.clone(), kind.clone(), video.clone(), video.clone());
            self.task(async move { client.subtitles(&u, &kind, &video).await }, move |a, r| {
                if a.st.borrow().playing.as_ref().is_some_and(|p| p.wanted.video() == v2) && let Ok(v) = r { a.add_subtitles(v); a.show_tracks(); a.choose_subtitle(); a.choose_second() }
            });
        }
    }

    /// Abre el vídeo pendiente, si no se ha salido antes del reproductor.
    pub fn load_waiting(&self) {
        let Some(url) = self.waiting.take() else { return };
        if let Err(e) = self.player.load(&url) { note!("{e}"); self.say(self.ui.global::<Str>().get_play_error()) }
    }

    /// Guarda los subtítulos externos de idiomas conocidos, como mucho cuatro por idioma.
    fn add_subtitles(&self, list: Vec<Subtitle>) {
        let mut st = self.st.borrow_mut();
        let Some(p) = &mut st.playing else { return };
        for s in list {
            if !s.url.starts_with("http") { continue }
            let Some(l) = lang::track(&s.lang, &s.lang) else { continue };
            if p.external.iter().filter(|e| e.0 == l).count() < 4 { p.external.push((l, s)) }
        }
    }

    pub fn on_player(self: &Rc<Self>, event: Event) {
        let g = self.ui.global::<Playback>();
        match event {
            Event::FileLoaded => { self.buffering(false); self.float_window(false); self.learn_spanish(); self.choose_tracks(); self.show_tweaks(); self.find_segments(); self.tell(true); self.match_rate() }
            Event::TracksChanged => { self.show_tracks(); self.choose_second(); self.apply_fine() }
            Event::Position(t) => {
                g.set_position(t as f32);
                let text = clock(t);
                if g.get_position_text() != text.as_str() { g.set_position_text(text.into()) }
                let due = { let mut st = self.st.borrow_mut(); let Some(p) = &mut st.playing else { return }; p.position = t; p.saved.elapsed().as_secs() >= 10 };
                if due { self.save_position() }
                self.tell(false);
                self.tick(t);
            }
            Event::Duration(d) => {
                g.set_duration(d as f32);
                g.set_duration_text(clock(d).into());
                if let Some(p) = &mut self.st.borrow_mut().playing { p.duration = d }
            }
            Event::Paused(p) => { g.set_paused(p); self.room_paused(p); crate::device::set(!p && self.page() == Page::Player); self.float_window(false); self.tell(true); if p { self.save_position() } }
            Event::Buffering(b) => self.buffering(b),
            Event::EndFile { finished, error } => {
                if self.page() != Page::Player || !(finished || error.is_some()) { return }
                // Un corte de red también llega como final, a mitad del vídeo.
                let cut = self.st.borrow().playing.as_ref().is_some_and(|p| p.source.is_some() && p.duration > 0.0 && p.reached() / p.duration <= 0.9);
                if let Some(e) = &error { note!("reproducción: {e}") } else if cut { note!("reproducción: cortada antes de tiempo") }
                if error.is_some() || cut { self.recover(error.is_none()); return }
                let next = {
                    let mut st = self.st.borrow_mut();
                    let auto = st.settings.auto_next;
                    let Some(p) = &mut st.playing else { return };
                    if p.duration > 0.0 && p.reached() / p.duration > 0.9 { p.position = p.duration; p.finished = true }
                    auto && !p.stay && p.position == p.duration && p.wanted.next().is_some()
                };
                if next { self.play_next() } else { self.back() }
            }
        }
    }

    // ---- Fuentes que fallan ----
    /// Marca si está cargando; si se queda así demasiado, la fuente se da por perdida.
    fn buffering(&self, on: bool) {
        self.ui.global::<Playback>().set_buffering(on);
        if !on { self.stuck.stop(); return }
        self.stuck.start(slint::TimerMode::SingleShot, std::time::Duration::from_secs(STUCK), || crate::app::with(|a| {
            let g = a.ui.global::<Playback>();
            // Con la ventana cerrada por Android no se está cargando nada.
            if a.page() != Page::Player || !g.get_buffering() || a.casting() || a.waiting.borrow().is_some() || a.st.borrow().playing.as_ref().is_none_or(|p| p.source.is_none()) { return }
            if g.get_paused() { a.buffering(true); return }
            note!("reproducción: atascada");
            a.recover(false);
        }));
    }
    /// `same`: antes de cambiar merece la pena volver a abrir la misma.
    fn recover(self: &Rc<Self>, same: bool) {
        let (at, retry, worked) = {
            let mut st = self.st.borrow_mut();
            let Some(p) = &mut st.playing else { return };
            let retry = same && !std::mem::replace(&mut p.again, true);
            (p.position, retry, p.position - p.from > 120.0)
        };
        self.save_position();
        if retry { self.reopen(at); return }
        if self.next_source(worked) { self.buffering(true); return }
        self.say(self.ui.global::<Str>().get_play_error());
        self.back();
    }
    /// Se va a saltar a ese segundo.
    pub fn sought(&self, to: f64) { if let Some(p) = &mut self.st.borrow_mut().playing { p.goal = Some((Instant::now(), to)) } }
    pub fn sought_by(&self, by: f64) { if let Some(p) = &mut self.st.borrow_mut().playing { p.goal = Some((Instant::now(), p.reached() + by)) } }

    // ---- Cabeceras, créditos y episodio siguiente ----
    /// Tramos del archivo; los que le falten se preguntan fuera.
    fn find_segments(self: &Rc<Self>) {
        if self.st.borrow().settings.skip == Skip::Off { return }
        let v: serde_json::Value = self.player.get("chapter-list").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let chapters: Vec<(String, f64)> = v.as_array().into_iter().flatten().map(|c| (c["title"].as_str().unwrap_or("").into(), c["time"].as_f64().unwrap_or(0.0))).collect();
        let duration = self.player.get("duration").and_then(|d| d.parse().ok()).unwrap_or(0.0);
        let own = skip::from_chapters(&chapters, duration);
        let ask = {
            let st = &mut *self.st.borrow_mut();
            let Some(p) = &mut st.playing else { return };
            p.segments = own.clone();
            // Las pruebas de otros vídeos no tienen episodio ni id que consultar.
            p.wanted.episode().filter(|_| ![Kind::Intro, Kind::Recap, Kind::Credits].iter().all(|k| own.iter().any(|s| s.kind == *k))).map(|e| (p.wanted.meta.id.clone(), p.wanted.meta.tmdb_id, e, p.wanted.video().to_string()))
        };
        let Some((id, tmdb, (season, episode), video)) = ask else { return };
        let http = self.http.clone();
        self.task(async move { skip::fetch(&http, &id, tmdb, season, episode, duration).await }, move |a, r| match r {
            Ok(v) => if let Some(p) = &mut a.st.borrow_mut().playing && p.wanted.video() == video { p.segments = skip::complete(own, v) },
            Err(e) => note!("cabeceras: {e}"),
        });
    }
    fn tick(self: &Rc<Self>, t: f64) {
        let g = self.ui.global::<Playback>();
        let s = self.ui.global::<Str>();
        let (mut jump, mut go, mut voice, mut ahead, mut habit) = (None, false, false, false, None);
        {
            let st = &mut *self.st.borrow_mut();
            let (skip, auto) = (st.settings.skip, st.settings.auto_next);
            let Some(p) = &mut st.playing else { return };
            let found = skip::sane(p.segments.clone(), p.duration);
            // En el último segundo ya no merece la pena.
            let now = found.iter().find(|s| s.kind != Kind::Credits && t >= s.start && t < s.end - 1.0);
            let label = now.map_or(SharedString::default(), |n| if n.kind == Kind::Intro { s.get_skip_intro() } else { s.get_skip_recap() });
            if g.get_skip() != label { g.set_skip(label) }
            if let Some(n) = now && skip == Skip::Auto && !p.jumped.contains(&n.start) { p.jumped.push(n.start); jump = Some((n.end, if n.kind == Kind::Intro { s.get_skipped() } else { s.get_skipped_recap() })) }

            // Unos créditos con escena detrás no cierran el episodio.
            let credits = found.iter().find(|s| s.kind == Kind::Credits && p.duration - s.end < 30.0).map(|s| s.start);
            if credits.is_some_and(|c| t >= c) { p.finished = true }
            let from = credits.unwrap_or(p.duration - 20.0);
            let left = if p.duration < 60.0 || p.stay || p.wanted.next().is_none() || t < from { p.next_at = None; -1 } else {
                let at = *p.next_at.get_or_insert(t);
                let left = COUNTDOWN - (t - at);
                go = auto && left <= 0.0;
                if auto { left.ceil().max(1.0) as i32 } else { 0 }
            };
            if g.get_next_in() != left { g.set_next_in(left) }
            if go { p.finished = true }
            // Con tiempo para que contesten los addons, pero sin pedirlo si solo se está echando un vistazo.
            if !p.ahead && !p.stay && p.duration > 60.0 && p.wanted.next().is_some() && (p.duration - t < 240.0 || t > p.duration * 0.85) { p.ahead = true; ahead = true }
            // Dos minutos seguidos sin fallar: la siguiente vez se busca una igual.
            if t - p.from > 120.0 && p.wanted.index.is_some() { habit = p.habit.take() }
            if t > 20.0 && !p.listening && p.spanish.is_none() && p.source.is_some() { p.listening = true; voice = true }
        }
        self.room_tick(t);
        self.count_time();
        // Puede haberse acabado el tiempo.
        if self.page() != Page::Player { return }
        if let Some((end, text)) = jump { let _ = self.player.seek_to(end); self.room_moved(Some(end)); self.say(text) }
        if habit.is_some() { self.remember(|c| c.habit = habit) }
        if ahead && !go { self.prepare_next() }
        if go { self.play_next() } else if voice { self.listen(false) }
    }
    pub fn stay(&self) {
        if let Some(p) = &mut self.st.borrow_mut().playing { p.stay = true }
        self.ui.global::<Playback>().set_next_in(-1);
    }
    pub fn skip_segment(self: &Rc<Self>) {
        let end = {
            let st = self.st.borrow();
            let Some(p) = &st.playing else { return };
            skip::sane(p.segments.clone(), p.duration).into_iter().find(|s| s.kind != Kind::Credits && p.position >= s.start && p.position < s.end).map(|s| s.end)
        };
        if let Some(e) = end { let _ = self.player.seek_to(e); self.room_moved(Some(e)) }
    }

    // ---- Subtítulos al gusto ----
    pub fn show_tweaks(&self) {
        let t = self.ui.global::<Str>();
        let delay = self.player.get("sub-delay").and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
        let look = self.look();
        let night = self.st.borrow().settings.night;
        let (scale, place): (SharedString, SharedString) = (format!("{} %", look.scale).into(), format!("{} %", 100 - look.place).into());
        let speed: SharedString = format!("{:.2}×", self.player.get("speed").and_then(|d| d.parse::<f64>().ok()).unwrap_or(1.0)).into();
        let delay: SharedString = format!("{delay:+.2} s").into();
        let row = |id: &str, label: SharedString, detail: SharedString| Track { id: id.into(), label, detail, selected: false, ..Default::default() };
        let room = cloud::server().is_some().then(|| Track { id: "room".into(), label: t.get_room(), detail: Default::default(), selected: self.in_room(), ..Default::default() });
        self.ui.global::<Playback>().set_tweaks(model(room.into_iter().chain([
            row("faster", t.get_faster(), speed.clone()), row("slower", t.get_slower(), speed),
            Track { id: "night".into(), label: t.get_night(), detail: t.get_night_help(), selected: night, ..Default::default() },
            row("later", t.get_sub_later(), delay.clone()), row("sooner", t.get_sub_sooner(), delay),
            row("sync", t.get_sync(), t.get_sync_help()), row("second", t.get_set_subs2(), self.st.borrow().settings.subtitles2.map_or(t.get_none(), |l| self.lang_name(l))),
            row("bigger", t.get_sub_bigger(), scale.clone()), row("smaller", t.get_sub_smaller(), scale), row("up", t.get_sub_up(), place.clone()), row("down", t.get_sub_down(), place),
            row("font", t.get_sub_font(), self.font_name(&look.font)), row("border", t.get_sub_border(), self.border_name(&look.border)), row("color", t.get_set_sub_color(), self.color_name(&look.color)),
            row("fit", t.get_fit(), self.ui.global::<Playback>().get_fit()),
        ]).collect()));
    }
    pub fn tweak(self: &Rc<Self>, id: &str) {
        match id {
            "sync" => self.sync_subtitles(),
            "second" => {
                // Los que hay para este vídeo, uno detrás de otro.
                let mut all: Vec<Option<Lang>> = self.tracks().iter().filter(|t| t.kind == "sub" && !t.selected).map(|t| t.lang).filter(Option::is_some).collect();
                all.extend(self.st.borrow().playing.iter().flat_map(|p| p.externals().map(|e| Some(e.0))));
                all.sort();
                all.dedup();
                all.insert(0, None);
                { let s = &mut self.st.borrow_mut().settings; s.subtitles2 = settings::cycle(&all, &s.subtitles2, 1) }
                self.save_settings();
                self.choose_second();
            }
            "room" => self.open_room(),
            // Todos tienen que ir a la misma velocidad.
            "faster" | "slower" if self.in_room() => {}
            "faster" | "slower" => {
                let now = self.player.get("speed").and_then(|d| d.parse::<f64>().ok()).unwrap_or(1.0);
                let to = (now + if id == "faster" { 0.25 } else { -0.25 }).clamp(0.5, 3.0);
                let _ = self.player.set("speed", &to.to_string());
                self.say(format!("{to:.2}×").into());
            }
            "fit" => self.set_fit(None),
            "fit-fill" => self.set_fit(Some(crate::fit::Fit::Fill)),
            "fit-auto" => self.set_fit(Some(crate::fit::Fit::Auto)),
            "later" | "sooner" => {
                let _ = self.player.command(&["add", "sub-delay", if id == "later" { "0.1" } else { "-0.1" }]);
                let delay = self.player.get("sub-delay").and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
                // Sobre un ajuste automático se corrige ese mismo.
                let fine = self.fine_on.borrow().clone().map(|f| (f.0, f.1, delay));
                if fine.is_some() { self.fine_on.replace(fine.clone()); self.remember(|c| c.fine = fine) }
                else if let Some(v) = self.version() { self.remember(|c| c.delay = (delay.abs() > 0.01).then_some((v, delay))) }
            }
            "night" => { { let s = &mut self.st.borrow_mut().settings; s.night = !s.night } self.apply_night(); self.save_settings() }
            _ => {
                let mut l = self.look();
                let codes = |all: &[(&str, &str); 4]| all.map(|f| f.0.to_string());
                match id {
                    "bigger" => l.scale = (l.scale + 10).min(250),
                    "smaller" => l.scale = l.scale.saturating_sub(10).max(40),
                    "up" => l.place = l.place.saturating_sub(5).max(50),
                    "down" => l.place = (l.place + 5).min(100),
                    "font" => l.font = settings::cycle(&codes(&settings::FONTS), &l.font, 1),
                    "border" => l.border = settings::cycle(&codes(&settings::BORDERS), &l.border, 1),
                    _ => l.color = settings::cycle(&settings::COLORS.map(String::from), &l.color, 1),
                }
                self.apply_look(&l);
                // La serie recuerda su aspecto, y lo que se empiece después parte del último elegido.
                self.st.borrow_mut().settings.set_look(&l);
                self.remember(|c| c.look = Some(l));
                self.save_settings();
            }
        }
        self.show_tweaks();
    }

    // ---- Variante por la voz ----
    /// Escucha tres trozos de la película aparte y deduce la variante por el vocabulario.
    /// `asked`: lo ha pedido el usuario; si no, solo se hace con el motor instalado y sin avisar de nada.
    fn listen(self: &Rc<Self>, asked: bool) {
        let t = self.ui.global::<Str>();
        let dir = crate::account::voice_dir();
        if !voice::installed(&dir) { if asked { self.say(t.get_voice_need()) } return }
        let tracks = self.tracks();
        let vague = |t: &&MpvTrack| t.kind == "audio" && lang::track(&t.code, &t.title) == Some(Lang::EspanolSinConfirmar);
        let Some(aid) = tracks.iter().filter(vague).find(|t| t.selected).or_else(|| tracks.iter().find(vague)).map(|t| t.id.clone()) else { return };
        let Some((key, url, headers, duration)) = self.st.borrow().playing.as_ref().and_then(|p| Some((p.source.as_ref()?.0.clone(), p.url.clone(), p.headers.clone(), p.duration))) else { return };
        if asked { self.say(t.get_listening()) }
        self.task(async move {
            let work = std::env::temp_dir().join(format!("lumbra-voz-{}", std::process::id()));
            let r = async {
                tokio::fs::create_dir_all(&work).await.map_err(|e| Error::Storage(e.to_string()))?;
                let mut text = String::new();
                for part in [0.2, 0.45, 0.7] {
                    let (wav, url, headers, aid) = (work.join("trozo.wav"), url.clone(), headers.clone(), aid.clone());
                    let path = wav.clone();
                    let start = duration * part;
                    tokio::task::spawn_blocking(move || extract(&url, &headers, &aid, start, &path)).await.map_err(|e| Error::Data(e.to_string()))??;
                    text += &voice::transcribe(&dir, &wav).await?;
                    text.push(' ');
                    // Con pruebas claras no hace falta escuchar más.
                    if voice::classify(&text).is_some() { break }
                }
                Ok::<_, Error>(voice::classify(&text))
            }.await;
            // También si algo ha fallado: no se deja audio en el disco.
            let _ = tokio::fs::remove_dir_all(&work).await;
            r
        }, move |a, r| {
            let t = a.ui.global::<Str>();
            match r {
                Ok(Some(l)) => { a.mark_spanish(&key, l); a.say(format!("{}: {}", t.get_voice_result(), a.lang_name(l)).into()) }
                Ok(None) => if asked { a.say(t.get_voice_unknown()) },
                Err(e) => { note!("voz: {e}"); if asked { a.say(e.to_string().into()) } }
            }
        });
    }
    /// Recuerda la variante de un archivo y la aplica si es el que se está viendo.
    fn mark_spanish(self: &Rc<Self>, key: &str, l: Lang) {
        {
            let st = &mut *self.st.borrow_mut();
            if let Some(p) = &mut st.playing && p.source.as_ref().is_some_and(|s| s.0 == key) { p.spanish = Some(l) }
            st.marked.insert(key.into(), l);
            let _ = self.store.set_setting(1, "marked-spanish", &st.marked);
        }
        self.refresh_spanish();
        if self.page() == Page::Player { self.show_tracks() }
    }

    pub fn play_next(self: &Rc<Self>) {
        let Some(i) = self.st.borrow().playing.as_ref().and_then(|p| p.wanted.next()) else { return };
        self.save_position();
        self.leave_tv(false);
        let next = self.st.borrow().open.as_ref().and_then(|o| o.meta.videos.get(i)).map(|v| v.id.clone());
        if next.is_some_and(|v| self.local_file(&v).is_some()) { self.watch(Some(i), true); self.sync_trakt(false); return }
        if self.play_ahead() { self.sync_trakt(false); return }
        self.st.borrow_mut().keep_speed = true;
        // Vuelve a la pantalla de fuentes sin apilar otra más.
        let _ = self.player.stop();
        self.ui.global::<Ui>().set_page(Page::Sources);
        // Desde una descarga no hay lista de fuentes debajo.
        self.drop_page(Page::Sources);
        self.open_sources(Some(i), true);
        self.st.borrow_mut().playing = None;
        self.sync_trakt(false);
    }

    fn save_position(&self) {
        let mut st = self.st.borrow_mut();
        let profile = st.profile;
        let Some(p) = &mut st.playing else { return };
        p.saved = Instant::now();
        // Sin id es un fichero abierto a mano; y unos segundos no son historial.
        if p.wanted.meta.id.is_empty() || p.position < 5.0 || p.duration <= 0.0 { return }
        let m = &p.wanted.meta;
        let r = self.store.save_progress(profile, &Progress {
            video: p.wanted.video().into(), meta: m.id.clone(), kind: m.kind.clone(), name: m.name.clone(), poster: m.poster.clone(), position: p.position, duration: p.duration, watched: p.finished,
        });
        if let Err(e) = r { note!("progreso: {e}") }
    }
    pub fn close_player(self: &Rc<Self>) {
        self.waiting.take();
        crate::device::set(false);
        self.free_rate();
        self.save_time();
        crate::device::screen(crate::device::Screen::Free);
        crate::device::float(false, false, (16, 9));
        crate::device::playing(None);
        self.stop_thumbs();
        self.stuck.stop();
        self.st.borrow_mut().ahead = None;
        self.fitting.stop();
        self.save_position();
        self.leave_tv(false);
        if self.ui.global::<Ui>().get_floating() { self.float() }
        self.st.borrow_mut().playing = None;
        let _ = self.player.stop();
        self.clean_downloads();
        self.keep_ready();
        self.save_settings();
        self.sync_trakt(false);
        self.write_widget();
    }
    pub fn set_volume(&self, v: f32) {
        let _ = self.player.set("volume", &v.to_string());
        self.ui.global::<Playback>().set_volume(v);
        self.st.borrow_mut().settings.volume = v;
    }

    // ---- Pistas ----
    pub fn tracks(&self) -> Vec<MpvTrack> {
        let v: serde_json::Value = self.player.get("track-list").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let s = |t: &serde_json::Value, k: &str| t[k].as_str().unwrap_or("").to_string();
        let spanish = self.st.borrow().playing.as_ref().and_then(|p| p.spanish);
        // Solo el audio: los subtítulos pueden ser de la otra variante.
        let lang = |t: &serde_json::Value| match lang::track(&s(t, "lang"), &s(t, "title")) { Some(Lang::EspanolSinConfirmar) if t["type"] == "audio" => spanish.or(Some(Lang::EspanolSinConfirmar)), l => l };
        v.as_array().into_iter().flatten().map(|t| MpvTrack { lang: lang(t), id: t["id"].to_string(), kind: s(t, "type"), code: s(t, "lang"), title: s(t, "title"), codec: s(t, "codec"), second: t["selected"] == true && t["main-selection"] == 1, file: s(t, "external-filename"), selected: t["selected"] == true && t["main-selection"] != 1 }).collect()
    }
    fn show_tracks(&self) {
        let g = self.ui.global::<Playback>();
        let word = self.ui.global::<Str>().get_track();
        let tracks = self.tracks();
        let name = |t: &MpvTrack| match t.lang {
            Some(l) => self.lang_name(l),
            None if !t.code.is_empty() && t.code != "und" => t.code.to_uppercase().into(),
            None => format!("{word} {}", t.id).into(),
        };
        let line = |t: &MpvTrack| Track { id: t.id.as_str().into(), label: name(t), detail: [t.title.as_str(), t.codec.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ").into(), selected: t.selected, audio: mark(t.lang), ..Default::default() };
        let mut audio: Vec<Track> = tracks.iter().filter(|t| t.kind == "audio").map(line).collect();
        // Si el archivo no lo dice, el usuario puede aclararlo o corregir lo deducido.
        let vague = tracks.iter().any(|t| t.kind == "audio" && lang::track(&t.code, &t.title) == Some(Lang::EspanolSinConfirmar));
        if vague && let Some(p) = self.st.borrow().playing.as_ref().filter(|p| p.source.is_some()) {
            let t = self.ui.global::<Str>();
            let mut add = |id: &str, label: SharedString| audio.push(Track { id: id.into(), label, detail: t.get_mark_help(), selected: false, ..Default::default() });
            if p.spanish != Some(Lang::Latino) { add("mark:lat", t.get_mark_latino()) }
            if p.spanish != Some(Lang::Castellano) { add("mark:es", t.get_mark_castellano()) }
            audio.push(Track { id: "voice".into(), label: t.get_voice_try(), detail: t.get_voice_try_help(), selected: false, ..Default::default() });
        }
        g.set_audio(model(audio));
        let subs: Vec<&MpvTrack> = tracks.iter().filter(|t| t.kind == "sub").collect();
        let mut rows = vec![Track { id: "no".into(), label: self.ui.global::<Str>().get_none(), detail: "".into(), selected: !subs.iter().any(|t| t.selected), ..Default::default() }];
        rows.extend(subs.into_iter().map(line));
        if let Some(p) = &self.st.borrow().playing {
            let mut order: Vec<usize> = (0..p.external.len()).collect();
            order.sort_by_key(|i| p.external[*i].0);
            rows.extend(order.into_iter().map(|i| Track { id: format!("x{i}").into(), label: self.lang_name(p.external[i].0), detail: "OpenSubtitles".into(), selected: false, audio: mark(Some(p.external[i].0)), ..Default::default() }));
        }
        if let Some(l) = self.can_translate() {
            let t = self.ui.global::<Str>();
            rows.push(Track { id: "translate".into(), label: t.get_translate().replace("{}", &self.lang_name(l)).into(), detail: "DeepL".into(), selected: false, audio: mark(Some(l)), ..Default::default() })
        }
        // Varias pistas del mismo idioma se numeran para poder distinguirlas.
        let mut seen = std::collections::HashMap::<SharedString, u32>::new();
        for r in &mut rows {
            let n = seen.entry(r.label.clone()).or_default();
            *n += 1;
            if *n > 1 { r.label = format!("{} · {n}", r.label).into() }
        }
        g.set_subtitles(model(rows));
    }
    pub fn pick_audio(self: &Rc<Self>, id: &str) {
        let mark = match id { "mark:lat" => Lang::Latino, "mark:es" => Lang::Castellano, "voice" => { self.listen(true); return } _ => {
            let l = self.tracks().iter().find(|t| t.kind == "audio" && t.id == id).and_then(|t| t.lang);
            if let Some(l) = l { self.remember(|c| c.audio = Some(l)) }
            let _ = self.player.set("aid", id);
            return;
        } };
        let key = self.st.borrow().playing.as_ref().and_then(|p| p.source.as_ref()).map(|s| s.0.clone());
        if let Some(k) = key { self.mark_spanish(&k, mark) }
    }
    /// Averigua qué español lleva el archivo abierto y lo recuerda para la lista de fuentes.
    fn learn_spanish(self: &Rc<Self>) {
        let tracks = self.tracks();
        let audio: Vec<(&str, &str)> = tracks.iter().filter(|t| t.kind == "audio").map(|t| (t.code.as_str(), t.title.as_str())).collect();
        {
            let st = &mut *self.st.borrow_mut();
            let Some(p) = &mut st.playing else { return };
            let Some((key, name)) = &p.source else { return };
            p.spanish = st.marked.get(key).copied().or_else(|| lang::deduce_spanish(&audio, name, p.wanted.meta.country.as_deref().unwrap_or("")));
            let langs: Vec<Option<Lang>> = audio.iter().map(|(c, t)| match lang::track(c, t) { Some(Lang::EspanolSinConfirmar) => p.spanish.or(Some(Lang::EspanolSinConfirmar)), l => l }).collect();
            // Con pistas sin idioma no se puede afirmar qué falta.
            if langs.is_empty() || langs.contains(&None) { return }
            let mut found: Vec<Lang> = langs.into_iter().flatten().filter(|l| matches!(l, Lang::Castellano | Lang::Latino | Lang::EspanolSinConfirmar)).collect();
            found.sort();
            found.dedup();
            if st.learned.get(key) == Some(&found) { return }
            // Con miles de archivos se empieza de nuevo: solo es una ayuda.
            if st.learned.len() > 5000 { st.learned.clear() }
            st.learned.insert(key.clone(), found);
            let _ = self.store.set_setting(1, "learned-spanish", &st.learned);
        }
        self.refresh_spanish();
    }

    pub fn pick_subtitle(&self, id: &str) {
        if let Some(i) = id.strip_prefix('x').and_then(|i| i.parse::<usize>().ok()) {
            let s = { let mut st = self.st.borrow_mut(); let Some(p) = &mut st.playing else { return }; if i >= p.external.len() { return } let s = p.external.remove(i); p.loaded.push(s.clone()); s };
            // Se descarga aparte para no congelar la interfaz.
            let _ = self.player.command_async(&["sub-add", &s.1.url, "select", "OpenSubtitles", &s.1.lang]);
            return;
        }
        let _ = self.player.set("sid", id);
    }

    fn choose_tracks(&self) {
        let (mut wanted, sub) = { let st = self.st.borrow(); (st.settings.preferences().languages, st.settings.subtitles) };
        // Lo elegido a mano en esta obra va primero.
        if let Some(l) = self.choice().audio { wanted.insert(0, l) }
        let tracks = self.tracks();
        let audio: Vec<(&MpvTrack, Option<Lang>)> = tracks.iter().filter(|t| t.kind == "audio").map(|t| (t, t.lang)).collect();
        let hit = best(&audio.iter().map(|a| a.1).collect::<Vec<_>>(), &wanted);
        if let Some(i) = hit { let _ = self.player.set("aid", &audio[i].0.id); }
        let heard = hit.and_then(|i| audio[i].1).or_else(|| audio.iter().find(|a| a.0.selected).and_then(|a| a.1));
        // Con el audio ya en el idioma del usuario no hacen falta subtítulos.
        let ok = wanted.is_empty() || hit.is_some() || sub.is_some_and(|s| heard == Some(s));
        if let Some(p) = &mut self.st.borrow_mut().playing { p.audio_ok = ok }
        self.show_tracks();
        self.choose_subtitle();
        self.choose_second();
    }
    /// Activa subtítulos si el audio no está en el idioma del usuario. Se llama otra vez al llegar los externos.
    fn choose_subtitle(&self) {
        let chosen = self.choice().subtitles;
        let (sub, external) = {
            let st = self.st.borrow();
            let Some(p) = &st.playing else { return };
            let by_hand = chosen.is_some();
            let Some(sub) = (match &chosen { Some(l) => l.first().copied(), None => st.settings.subtitles }) else { return };
            // Quien pide dos los quiere los dos, entienda o no el audio.
            if p.audio_ok && !by_hand && st.settings.subtitles2.is_none() || p.chosen || p.duration <= 0.0 && self.ui.global::<Playback>().get_buffering() { return }
            (sub, p.external.iter().map(|e| Some(e.0)).collect::<Vec<_>>())
        };
        let tracks = self.tracks();
        let inside: Vec<&MpvTrack> = tracks.iter().filter(|t| t.kind == "sub" && !t.forced()).collect();
        let langs: Vec<_> = inside.iter().map(|t| lang::track(&t.code, &t.title)).collect();
        let id: Option<SharedString> = best(&langs, &[sub]).map(|i| inside[i].id.as_str().into()).or_else(|| best(&external, &[sub]).map(|i| format!("x{i}").into()));
        if let Some(id) = id {
            if let Some(p) = &mut self.st.borrow_mut().playing { p.chosen = true }
            self.pick_subtitle(&id);
        }
    }
}

/// Guarda un minuto de una pista en un WAV, con otro mpv para no tocar lo que se está viendo.
pub fn extract(url: &str, headers: &[String], aid: &str, start: f64, wav: &std::path::Path) -> Result<(), Error> {
    let fail = |e: lumbra_mpv::Error| Error::Data(e.to_string());
    let (tx, rx) = std::sync::mpsc::channel();
    let (start, path) = (format!("{start:.0}"), wav.to_string_lossy().into_owned());
    let p = Player::new(&[("vid", "no"), ("sid", "no"), ("aid", aid), ("start", &start), ("length", "75"), ("ao", "pcm"), ("ao-pcm-file", &path), ("audio-format", "s16"),
        ("audio-samplerate", "16000"), ("audio-channels", "mono"), ("network-timeout", "20"), ("demuxer-max-bytes", "32MiB")], move |e| if let Event::EndFile { error, .. } = e { let _ = tx.send(error); }).map_err(fail)?;
    for h in headers { p.command(&["change-list", "http-header-fields", "append", h]).map_err(fail)?; }
    p.load(url).map_err(fail)?;
    let end = rx.recv_timeout(std::time::Duration::from_secs(90)).map_err(|_| Error::Timeout)?;
    // Al soltarlo se cierra el fichero.
    drop(p);
    end.map_or(Ok(()), |e| Err(Error::Data(e)))
}

/// Mejor pista para los idiomas pedidos. Un "español" o "portugués" sin variante sirve si no hay nada más preciso;
/// la variante contraria no se elige nunca por su cuenta.
fn best(tracks: &[Option<Lang>], wanted: &[Lang]) -> Option<usize> {
    wanted.iter().find_map(|w| tracks.iter().position(|t| *t == Some(*w))).or_else(|| {
        tracks.iter().position(|t| t.is_some_and(|t| wanted.iter().any(|w| t.may_be(*w))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Lang::*;
    #[test]
    fn spanish_variants_are_not_mixed() {
        let t = [Some(English), Some(Latino), Some(EspanolSinConfirmar), Some(Castellano)];
        assert_eq!(best(&t, &[Castellano]), Some(3));
        assert_eq!(best(&t, &[Latino]), Some(1));
        assert_eq!(best(&t[..3], &[Castellano]), Some(2));
        assert_eq!(best(&t[..2], &[Castellano]), None);
        assert_eq!(best(&t[..2], &[Castellano, Latino]), Some(1));
        assert_eq!(best(&t, &[]), None);
    }
    #[test]
    fn time_text() { assert_eq!([clock(65.0), clock(3725.9), clock(-1.0)], ["1:05", "1:02:05", "0:00"]); }
}
