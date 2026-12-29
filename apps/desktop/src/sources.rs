//! Búsqueda, filtrado y elección de fuentes.
use crate::app::{App, model};
use crate::flags::flags;
use crate::settings::{self, cycle};
use crate::*;
use lumbra_core::addon::{Found, Meta, Stream};
use lumbra_core::debrid::{self, Service, Torrent};
use lumbra_core::filter::Preferences;
use lumbra_core::lang::{self, Lang};
use lumbra_core::release::{Audio, Codec, Hdr, Resolution, Source as Origin};
use lumbra_core::{Error, http, plugin, tmdb};
use slint::ComponentHandle;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::Duration;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Wanted { pub meta: Meta, pub index: Option<usize>, pub title: String }
impl Wanted {
    pub fn video(&self) -> &str { self.index.map_or(&self.meta.id, |i| &self.meta.videos[i].id) }
    pub fn episode(&self) -> Option<(u32, u32)> { let v = &self.meta.videos[self.index?]; Some((v.season?, v.episode?)) }
    pub fn next(&self) -> Option<usize> {
        let i = self.index?;
        // No se encadenan episodios especiales.
        (i + 1 < self.meta.videos.len() && self.meta.videos[i + 1].season.unwrap_or(0) > 0).then_some(i + 1)
    }
}

/// Cómo era una fuente que fue bien en una serie.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Habit { group: Option<String>, origin: String, resolution: Resolution, source: Origin, size: Option<u64> }
impl Habit {
    pub fn of(f: &Found) -> Self { Self { group: f.stream.behavior_hints.binge_group.clone(), origin: f.origin.clone(), resolution: f.release.resolution, source: f.release.source, size: f.release.size } }
    /// Cuánto se parece otra fuente. La calidad manda: es lo que ha aguantado la conexión.
    fn likeness(&self, f: &Found) -> u32 {
        let near = self.size.zip(f.release.size).is_some_and(|(a, b)| a > 0 && b * 2 >= a && b <= a * 2);
        u32::from(f.release.resolution == self.resolution) * 4 + u32::from(near) * 2 + u32::from(f.release.source == self.source) + u32::from(f.origin == self.origin)
    }
}
/// `next`: es el episodio siguiente de lo que se estaba viendo, de este grupo.
#[derive(Clone)]
pub struct Auto { next: bool, group: Option<String>, habit: Option<Habit> }
/// Fuente para empezar sin preguntar: lista para verse y con el idioma confirmado.
fn choose(shown: &[Found], languages: &[Lang], auto: &Auto) -> Option<usize> {
    let ready = |f: &Found| f.cached != Some(false);
    let same = || shown.iter().position(|f| ready(f) && auto.group.is_some() && f.stream.behavior_hints.binge_group == auto.group);
    let fits = |f: &Found| ready(f) && (languages.is_empty() || f.release.languages.audio.iter().any(|l| languages.contains(l)));
    // De las que valen, la que más se parece a la que fue bien; a igual parecido, la primera.
    let alike = || {
        let h = auto.habit.as_ref()?;
        shown.iter().enumerate().filter(|(_, f)| fits(f)).max_by_key(|(i, f)| (f.cached == Some(true), h.likeness(f), std::cmp::Reverse(*i))).map(|(i, _)| i)
    };
    same().or_else(alike).or_else(|| shown.iter().position(fits))
        // A mitad de una serie es mejor seguir que pararse a preguntar.
        .or_else(|| auto.next.then(|| shown.iter().position(ready))?)
}

#[derive(Default)]
pub struct SourceState {
    pub epoch: u64, pub wanted: Wanted, all: Vec<Found>, pub shown: Vec<Found>, pending: usize,
    /// Filtros de esta búsqueda; parten de los ajustes y no los modifican.
    filter: Preferences, language: Option<Lang>,
    /// Solo las de este addon o plugin.
    origin: Option<String>,
    /// Servicio propio que tiene cada torrent en caché.
    owner: HashMap<String, &'static str>,
    /// Reproducir sola la mejor fuente.
    auto: Option<Auto>,
    /// Se elige para descargar, no para ver.
    save: bool,
    /// Ya se ha esperado bastante a los addons lentos.
    rush: bool,
    /// La que se está usando y sus idiomas.
    current: Option<(String, Vec<Lang>)>,
    /// Las que han fallado: no se repiten.
    tried: HashSet<String>,
    /// La eligió Lumbra: si falla al prepararla, prueba con otra sin preguntar.
    alone: bool,
}
/// Fuentes seguidas que se prueban antes de rendirse: si fallan tantas, el problema es otro.
const TRIES: usize = 4;
/// Para qué se buscan: la pantalla, una temporada que se descarga o el episodio que viene después.
#[derive(Debug, Clone, Copy, PartialEq)]
enum For { Screen, Season, Ahead }
/// El episodio siguiente, que se prepara mientras se ve este.
#[derive(Default)]
pub struct Ahead { state: SourceState, ready: Option<(String, Found)> }

/// La otra fuente se oye en el mismo idioma. Castellano y latino son distintos.
fn same_voice(now: &[Lang], other: &[Lang], preferred: &[Lang]) -> bool {
    match preferred.iter().find(|l| now.contains(l)) {
        Some(l) => other.contains(l),
        None if now.is_empty() => other.is_empty() || other.iter().any(|l| preferred.contains(l)),
        None => now.iter().any(|l| other.contains(l)),
    }
}

impl SourceState {
    /// Aplica los filtros. Devuelve las que piden un servicio debrid y las que se pueden usar.
    fn fill(&mut self, has_debrid: bool) -> (usize, usize) {
        let usable: Vec<Found> = self.all.iter().filter(|f| f.stream.url.is_some() || has_debrid).cloned().collect();
        let counts = (self.all.len() - usable.len(), usable.len());
        self.shown = self.filter.apply(usable);
        if let Some(o) = &self.origin { self.shown.retain(|f| f.origin == *o) }
        counts
    }
    /// Fuente elegida, cuando ya no merece la pena esperar a más addons. Solo contesta una vez.
    fn decide(&mut self, languages: &[Lang], has_debrid: bool) -> Option<Option<Found>> {
        if self.pending > 0 && !self.rush { return None }
        let auto = self.auto.take()?;
        self.fill(has_debrid);
        Some(choose(&self.shown, languages, &auto).map(|i| self.shown[i].clone()))
    }
    fn uses(&mut self, f: &Found) { self.current = identity(&f.stream).map(|id| (id, f.release.languages.audio.clone())) }
}
/// Una temporada que se está preparando para descargar: se busca la fuente de cada episodio, de uno en uno.
pub struct Batch { profile: i64, meta: Meta, left: VecDeque<usize>, added: u32, missed: u32, group: Option<String>, state: SourceState,
    /// La ha pedido Lumbra, no el usuario: no se avisa.
    quiet: bool }
thread_local!(static EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(1) });
/// La búsqueda en marcha con ese número: la de la pantalla, la de la temporada o la del episodio siguiente.
fn search(st: &mut crate::app::State, epoch: u64) -> Option<&mut SourceState> {
    if st.sources.epoch == epoch { return Some(&mut st.sources) }
    st.batch.as_mut().map(|b| &mut b.state).into_iter().chain(st.ahead.as_mut().map(|a| &mut a.state)).find(|s| s.epoch == epoch)
}
/// Dirección de un torrent en el primer servicio que lo tenga.
async fn resolve(client: reqwest::Client, services: Vec<(Service, String)>, torrent: Torrent) -> Result<String, Error> {
    let mut last = Error::NotCached;
    for (s, k) in services {
        match tokio::time::timeout(Duration::from_secs(25), debrid::Client::new(client.clone(), s, &k).resolve(&torrent)).await {
            Ok(Ok(url)) => return Ok(url),
            Ok(Err(e)) => last = e,
            Err(_) => last = Error::Timeout,
        }
    }
    Err(last)
}
/// Dirección con la que se abre una fuente.
async fn address(client: reqwest::Client, services: Vec<(Service, String)>, f: &Found, w: &Wanted) -> Option<String> {
    match &f.stream.url { Some(u) => Some(u.clone()), None => resolve(client, services, torrent(f, w)?).await.ok() }
}
fn torrent(f: &Found, wanted: &Wanted) -> Option<Torrent> {
    Some(Torrent { hash: f.stream.info_hash.clone()?, trackers: f.stream.sources.clone(), file_index: f.stream.file_idx, filename: f.stream.behavior_hints.filename.clone(), episode: wanted.episode() })
}

pub fn configured() -> Vec<(Service, String)> {
    Service::ALL.into_iter().filter_map(|s| Some((s, settings::secret(settings::secret_name(s))?))).collect()
}

impl App {
    fn wanted(&self, index: Option<usize>) -> Option<Wanted> {
        self.st.borrow().open.as_ref().map(|o| wanted(&o.meta, index))
    }
    /// Si está descargado se ve sin buscar nada.
    pub fn watch(self: &Rc<Self>, index: Option<usize>, auto: bool) {
        let Some(w) = self.wanted(index) else { return };
        match self.local_file(w.video()) { Some(path) => self.begin(&path, w, None), None => self.open_sources(index, auto) }
    }
    /// Lista de fuentes donde elegir descarga en lugar de reproducir.
    pub fn open_downloads(self: &Rc<Self>, index: Option<usize>) {
        self.open_sources(index, false);
        self.st.borrow_mut().sources.save = true;
        let g = self.ui.global::<Sources>();
        g.set_title(format!("{}: {}", self.ui.global::<Str>().get_download_action(), g.get_title()).into());
    }
    pub fn open_sources(self: &Rc<Self>, index: Option<usize>, auto: bool) {
        let Some(wanted) = self.wanted(index) else { return };
        self.find_sources(wanted, auto, For::Screen);
        self.show(Page::Sources);
    }
    /// Otras fuentes de lo que se está viendo, sin parar el vídeo. Si ya se buscaron, valen las mismas.
    pub fn other_sources(self: &Rc<Self>) {
        let Some(w) = self.st.borrow().playing.as_ref().map(|p| p.wanted.clone()).filter(|w| !w.meta.id.is_empty()) else { return };
        let known = { let s = &mut self.st.borrow_mut().sources; s.save = false; s.auto = None; s.wanted.video() == w.video() && (s.pending > 0 || !s.shown.is_empty()) };
        if known { self.show_sources() } else { self.find_sources(w, false, For::Screen) }
    }
    /// Sigue con otra fuente en el mismo segundo.
    pub fn switch_source(self: &Rc<Self>, id: &str) {
        let i = self.st.borrow().sources.shown.iter().position(|f| identity(&f.stream).as_deref() == Some(id));
        if let Some(i) = i { self.st.borrow_mut().sources.alone = false; self.play_source(i, false) }
    }
    /// La fuente en uso no sirve: sigue con otra del mismo idioma, en el mismo segundo. Falso si no queda ninguna.
    /// `worked`: llevaba un buen rato bien, así que los fallos anteriores ya no cuentan.
    pub fn next_source(self: &Rc<Self>, worked: bool) -> bool {
        let next = {
            let st = &mut *self.st.borrow_mut();
            let preferred = st.settings.preferences().languages;
            let s = &mut st.sources;
            // Un vídeo abierto a mano o descargado no tiene otras.
            if st.playing.as_ref().is_some_and(|p| p.wanted.video() != s.wanted.video() || p.source_key().is_none()) { return false }
            let Some((id, now)) = s.current.clone() else { return false };
            if worked { s.tried.clear() }
            s.tried.insert(id);
            if s.tried.len() >= TRIES { return false }
            let next = s.shown.iter().position(|f| f.cached != Some(false) && identity(&f.stream).is_some_and(|i| !s.tried.contains(&i)) && same_voice(&now, &f.release.languages.audio, &preferred));
            s.alone = true;
            next
        };
        let Some(i) = next else { return false };
        self.play_source(i, false);
        true
    }
    /// Busca ya la fuente del episodio siguiente, para no esperar al acabar este.
    pub fn prepare_next(self: &Rc<Self>) {
        let w = {
            let st = self.st.borrow();
            let Some(p) = &st.playing else { return };
            let Some(i) = p.wanted.next() else { return };
            wanted(&p.wanted.meta, Some(i))
        };
        if self.local_file(w.video()).is_some() { return }
        self.st.borrow_mut().ahead = Some(Ahead::default());
        self.find_sources(w, true, For::Ahead);
        let epoch = self.st.borrow().ahead.as_ref().map_or(0, |a| a.state.epoch);
        self.advance_ahead(epoch);
    }
    fn advance_ahead(self: &Rc<Self>, epoch: u64) {
        let services = configured();
        let (found, w) = {
            let st = &mut *self.st.borrow_mut();
            let languages = st.settings.preferences().languages;
            let Some(a) = st.ahead.as_mut().filter(|a| a.state.epoch == epoch) else { return };
            let Some(Some(f)) = a.state.decide(&languages, !services.is_empty()) else { return };
            (f, a.state.wanted.clone())
        };
        let client = self.http.clone();
        self.task(async move { address(client, services, &found, &w).await.map(|u| (u, found)) }, move |a, r| {
            if let Some(n) = a.st.borrow_mut().ahead.as_mut().filter(|n| n.state.epoch == epoch) { n.ready = r }
        });
    }
    /// Empieza el episodio siguiente si ya estaba preparado.
    pub fn play_ahead(self: &Rc<Self>) -> bool {
        let ready = {
            let st = &mut *self.st.borrow_mut();
            let Some(Ahead { mut state, ready: Some((url, f)) }) = st.ahead.take() else { return false };
            let due = st.playing.as_ref().and_then(|p| Some(&p.wanted.meta.videos[p.wanted.next()?].id));
            if due.is_none_or(|d| d != state.wanted.video()) { return false }
            state.uses(&f);
            state.alone = true;
            st.sources = state;
            (url, st.sources.wanted.clone(), f)
        };
        self.show_sources();
        self.play(&ready.0, ready.1, Some(ready.2));
        true
    }
    fn find_sources(self: &Rc<Self>, wanted: Wanted, auto: bool, what: For) {
        let batch = what == For::Season;
        let index = wanted.index;
        let next = self.st.borrow().playing.is_some();
        let group = if batch { self.st.borrow().batch.as_ref().and_then(|b| b.group.clone()) } else { self.st.borrow().playing.as_ref().and_then(|p| p.group.clone()) };
        let habit = index.and_then(|_| self.habit(&wanted.meta.id));
        let group = group.or_else(|| habit.as_ref()?.group.clone());
        let (epoch, wanted, addons, plugins) = {
            let st = &mut *self.st.borrow_mut();
            let filter = st.settings.preferences();
            let epoch = EPOCH.replace(EPOCH.get() + 1);
            let addons: Vec<_> = st.addons.iter().filter(|a| a.enabled && a.manifest.provides("stream", &wanted.meta.kind, wanted.video())).map(|a| (a.url.clone(), a.manifest.name.clone())).collect();
            let kind = if index.is_some() { "tv" } else { "movie" };
            let plugins: Vec<_> = st.plugins.iter().filter(|p| p.enabled).flat_map(|p| p.manifest.scrapers.iter()
                .filter(|s| s.enabled && s.supported_types.iter().any(|t| t == kind || (kind == "tv" && t == "series"))).map(|s| (p.url.clone(), s.clone()))).collect();
            let state = SourceState { epoch, wanted: wanted.clone(), filter, pending: addons.len() + plugins.len(), auto: auto.then_some(Auto { next: next && !batch, group, habit }), ..Default::default() };
            match (what, &mut st.batch, &mut st.ahead) { (For::Season, Some(b), _) => b.state = state, (For::Ahead, _, Some(a)) => a.state = state, _ => st.sources = state }
            (epoch, wanted, addons, plugins)
        };
        if what == For::Screen {
            self.ui.global::<Sources>().set_title(wanted.title.as_str().into());
            self.show_sources();
        } else {
            // De fondo no hay prisa, pero un addon caído no debe parar lo demás.
            slint::Timer::single_shot(Duration::from_secs(20), move || crate::app::with(|a| {
                if let Some(s) = search(&mut a.st.borrow_mut(), epoch) { s.rush = true }
                a.advance(epoch);
            }));
        }
        if auto && what == For::Screen {
            self.say(self.ui.global::<Str>().get_searching());
            // Un addon lento no debe retrasar lo que ya se puede ver.
            self.rush.start(slint::TimerMode::SingleShot, Duration::from_secs(7), move || crate::app::with(|a| {
                { let s = &mut a.st.borrow_mut().sources; if s.epoch != epoch { return } s.rush = true }
                a.show_sources();
            }));
        }

        for (url, name) in addons {
            let (client, kind, id, title) = (self.addon.clone(), wanted.meta.kind.clone(), wanted.video().to_string(), wanted.meta.name.clone());
            self.task(async move {
                client.streams(&url, &kind, &id).await.map(|v| v.into_iter().map(|s| Found::new(&name, s, &title)).collect::<Vec<_>>())
            }, move |a, r| a.add_found(epoch, r));
        }
        if plugins.is_empty() { return }
        // Los plugins buscan por el id de TMDB: se resuelve una vez para todos.
        let key = settings::secret("tmdb");
        let (client, sandbox, store) = (self.http.clone(), self.sandbox.clone(), self.store.clone());
        let (imdb, title, episode, known) = (wanted.meta.id.clone(), wanted.meta.name.clone(), wanted.episode(), wanted.meta.tmdb_id);
        let count = plugins.len();
        self.task(async move {
            let id = match known {
                Some(id) => id.to_string(),
                None => tmdb::find(&client, key.as_deref().ok_or(Error::Unauthorized)?, &imdb, episode.is_some(), "en-US").await?.id,
            };
            let q = plugin::Query { tmdb_id: id, series: episode.is_some(), season: episode.map(|e| e.0), episode: episode.map(|e| e.1) };
            Ok::<_, Error>((q, sandbox, store, title, plugins))
        }, move |a, r| match r {
            Err(e) => { note!("plugins: {e}"); for _ in 0..count { a.add_found(epoch, Ok(vec![])) } }
            Ok((q, sandbox, store, title, plugins)) => for (repo, entry) in plugins {
                let (q, sandbox, store, title) = (q.clone(), sandbox.clone(), store.clone(), title.clone());
                a.task(async move {
                    // El código se guarda por versión para no descargarlo en cada búsqueda.
                    let key = format!("plugin:{repo}:{}:{}", entry.id, entry.version);
                    let code = match store.cached(&key)? {
                        Some((c, age)) if age < 86_400 => c,
                        _ => {
                            let url = reqwest::Url::parse(&repo).and_then(|u| u.join(&entry.filename)).map_err(|e| Error::Data(e.to_string()))?;
                            let r = sandbox.get(url).send().await?;
                            if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
                            let c = String::from_utf8_lossy(&http::read_limited(r, 4 << 20).await?).into_owned();
                            store.save_cache(&key, &c)?;
                            c
                        }
                    };
                    let v = plugin::run(&sandbox, &code, &q, plugin::Limits::default()).await?;
                    Ok(v.into_iter().map(|s| Found::new(&entry.name, s, &title)).collect())
                }, move |a, r| a.add_found(epoch, r));
            },
        });
    }

    fn add_found(self: &Rc<Self>, epoch: u64, r: Result<Vec<Found>, Error>) {
        let mut hashes = Vec::new();
        {
            let mut st = self.st.borrow_mut();
            let st = &mut *st;
            let (learned, marked) = (std::mem::take(&mut st.learned), std::mem::take(&mut st.marked));
            let Some(s) = search(st, epoch) else { (st.learned, st.marked) = (learned, marked); return };
            s.pending = s.pending.saturating_sub(1);
            let native = lang::native_spanish(s.wanted.meta.country.as_deref().unwrap_or(""));
            match r {
                Ok(v) => {
                    let mut seen: HashSet<String> = s.all.iter().filter_map(|f| identity(&f.stream)).collect();
                    for mut f in v {
                        let Some(id) = identity(&f.stream) else { continue };
                        clarify(&mut f, native, &learned, &marked);
                        if seen.insert(id) { hashes.extend(f.stream.info_hash.as_ref().map(|h| h.to_lowercase())); s.all.push(f) }
                    }
                }
                Err(e) => note!("fuentes: {e}"),
            }
            (st.learned, st.marked) = (learned, marked);
        }
        let services: Vec<_> = configured().into_iter().filter(|(s, _)| s.can_check_cache()).collect();
        if !hashes.is_empty() && !services.is_empty() {
            let client = self.http.clone();
            if let Some(s) = search(&mut self.st.borrow_mut(), epoch) { s.pending += 1 }
            self.task(async move {
                let mut all = HashMap::new();
                for (s, k) in services { if let Ok(Some(found)) = debrid::Client::new(client.clone(), s, &k).cached(&hashes).await { for h in found { all.entry(h).or_insert(s.code()); } } }
                (hashes, all)
            }, move |a, (asked, found)| {
                {
                    let st = &mut *a.st.borrow_mut();
                    let Some(s) = search(st, epoch) else { return };
                    s.pending = s.pending.saturating_sub(1);
                    for f in &mut s.all {
                        if let Some(h) = f.stream.info_hash.as_ref().map(|h| h.to_lowercase()).filter(|h| asked.contains(h)) { f.cached = Some(found.contains_key(&h)) }
                    }
                    s.owner.extend(found);
                }
                a.advance(epoch);
            });
        }
        self.advance(epoch);
    }
    /// Han llegado fuentes: a la pantalla, a la temporada o al episodio que se prepara.
    fn advance(self: &Rc<Self>, epoch: u64) {
        let (here, ahead) = { let st = self.st.borrow(); (st.sources.epoch == epoch, st.ahead.as_ref().is_some_and(|a| a.state.epoch == epoch)) };
        if here { self.show_sources() } else if ahead { self.advance_ahead(epoch) } else { self.advance_season(epoch) }
    }

    // ---- Temporada entera ----
    /// Episodios ya emitidos de la temporada a la vista que aún no están descargados ni en cola.
    pub fn download_season(self: &Rc<Self>, episodes: Vec<usize>) {
        let t = self.ui.global::<Str>();
        if self.st.borrow().batch.is_some() { self.say(t.get_season_busy()); return }
        let (meta, profile) = { let st = self.st.borrow(); let Some(o) = &st.open else { return }; (o.meta.clone(), st.profile) };
        let have: HashSet<String> = self.store.offline(Some(profile)).unwrap_or_default().into_iter().filter(|o| o.error.is_none()).map(|o| o.video).collect();
        let left: VecDeque<usize> = episodes.into_iter().filter(|i| !have.contains(&meta.videos[*i].id)).collect();
        if left.is_empty() { self.say(t.get_already_downloaded()); return }
        self.say(format!("{} {}", t.get_season_start(), left.len()).into());
        self.st.borrow_mut().batch = Some(Batch { profile, meta, left, added: 0, missed: 0, group: None, state: Default::default(), quiet: false });
        self.next_in_season();
    }
    /// Igual, pero sin que nadie lo haya pedido ahora: espera su turno.
    pub fn prepare_episodes(self: &Rc<Self>, meta: Meta, episodes: Vec<usize>) {
        let profile = self.st.borrow().profile;
        // Las que fallaron o están en pausa las decide el usuario.
        let have: HashSet<String> = self.store.offline(Some(profile)).unwrap_or_default().into_iter().map(|o| o.video).collect();
        let left: VecDeque<usize> = episodes.into_iter().filter(|i| !have.contains(&meta.videos[*i].id)).collect();
        if left.is_empty() { return }
        {
            let q = &mut self.st.borrow_mut().waiting_batches;
            q.retain(|b| b.profile != profile || b.meta.id != meta.id);
            q.push_back(Batch { profile, meta, left, added: 0, missed: 0, group: None, state: Default::default(), quiet: true });
        }
        self.next_batch();
    }
    fn next_batch(self: &Rc<Self>) {
        {
            let st = &mut *self.st.borrow_mut();
            if st.batch.is_some() { return }
            let Some(b) = st.waiting_batches.pop_front() else { return };
            st.batch = Some(b);
        }
        self.next_in_season();
    }
    fn next_in_season(self: &Rc<Self>) {
        let next = {
            let mut st = self.st.borrow_mut();
            let profile = st.profile;
            let Some(b) = &mut st.batch else { return };
            // Con otro perfil ya no se sabe para quién sería.
            if b.profile != profile { st.batch = None; st.waiting_batches.clear(); return }
            b.left.pop_front().map(|i| wanted(&b.meta, Some(i)))
        };
        if let Some(w) = next { self.find_sources(w, true, For::Season); let epoch = self.st.borrow().batch.as_ref().map_or(0, |b| b.state.epoch); self.advance_season(epoch); return }
        let Some(b) = self.st.borrow_mut().batch.take() else { return };
        if b.quiet { self.next_batch(); return }
        let t = self.ui.global::<Str>();
        self.say(if b.missed == 0 { format!("{}: {}", t.get_season_added(), b.added) } else { format!("{}: {}. {}: {}", t.get_season_added(), b.added, t.get_season_missed(), b.missed) }.into());
        self.next_batch();
    }
    fn advance_season(self: &Rc<Self>, epoch: u64) {
        let services = configured();
        let (found, wanted) = {
            let mut st = self.st.borrow_mut();
            let languages = st.settings.preferences().languages;
            let Some(b) = st.batch.as_mut().filter(|b| b.state.epoch == epoch) else { return };
            let Some(found) = b.state.decide(&languages, !services.is_empty()) else { return };
            (found, b.state.wanted.clone())
        };
        let client = self.http.clone();
        let w = wanted.clone();
        self.task(async move {
            let f = found?;
            Some((address(client, services, &f, &w).await?, f))
        }, move |a, r| {
            let same = { let st = a.st.borrow(); st.batch.as_ref().is_some_and(|b| b.state.epoch == epoch && b.profile == st.profile) };
            if !same { let mut st = a.st.borrow_mut(); st.batch = None; st.waiting_batches.clear(); return }
            let ok = r.as_ref().is_some_and(|(url, f)| a.save_offline(url, wanted, f, true));
            if let Some(b) = &mut a.st.borrow_mut().batch {
                if ok { b.added += 1 } else { b.missed += 1 }
                // Mejor todos los episodios de la misma versión.
                if let Some((_, f)) = r && ok { b.group = f.stream.behavior_hints.binge_group.or(b.group.take()) }
            }
            a.next_in_season();
        });
    }

    pub fn show_sources(self: &Rc<Self>) {
        let services = configured();
        let has_debrid = !services.is_empty();
        let mut start = None;
        let mut unsure = false;
        {
            let mut st = self.st.borrow_mut();
            let preferred = st.settings.preferences().languages;
            let playing = st.playing.as_ref().map(|p| (p.wanted.video().to_string(), p.source_key()));
            let s = &mut st.sources;
            let (need, total) = s.fill(has_debrid);
            let g = self.ui.global::<Sources>();
            g.set_items(model(s.shown.iter().map(|f| row(f, &preferred, badge(f, &s.owner, &services, &self.ui.global::<Str>()))).collect()));
            let now = playing.as_ref();
            self.ui.global::<Playback>().set_sources(model(s.shown.iter().filter(|_| now.is_some_and(|n| n.0 == s.wanted.video())).map(|f| option(f, &preferred, badge(f, &s.owner, &services, &self.ui.global::<Str>()), now.and_then(|n| n.1.as_deref()) == Some(&*file_key(f)))).collect()));
            g.set_hidden((total - s.shown.len()) as i32);
            g.set_need_debrid(need as i32);
            g.set_loading(s.pending > 0);
            g.set_language(s.language.map_or_else(|| self.ui.global::<Str>().get_any(), |l| self.lang_name(l)));
            g.set_resolution(Self::resolution_name(s.filter.max_resolution).into());
            g.set_origin(s.origin.as_deref().map_or_else(|| self.ui.global::<Str>().get_any(), Into::into));
            g.set_cached_only(s.filter.only_cached);
            if let Some(auto) = &s.auto && (s.pending == 0 || s.rush) {
                start = choose(&s.shown, &preferred, auto);
                unsure = start.is_none() && s.pending == 0;
                if start.is_some() || unsure { s.auto = None }
                s.alone = start.is_some();
                unsure &= !s.shown.is_empty();
            }
        }
        if unsure { self.say(self.ui.global::<Str>().get_unsure()) }
        // Solo si el usuario sigue esperando aquí.
        if let Some(i) = start && self.page() == Page::Sources { self.play_source(i, false) }
    }
    /// El usuario quiere elegir: no se reproduce nada por su cuenta.
    pub fn hold_sources(&self) { let s = &mut self.st.borrow_mut().sources; s.auto = None; s.alone = false; }

    pub fn cycle_language(self: &Rc<Self>) {
        {
            let mut st = self.st.borrow_mut();
            let base = st.settings.preferences();
            let s = &mut st.sources;
            // Los preferidos y los que traen estas fuentes.
            let mut found: Vec<Lang> = s.all.iter().flat_map(|f| f.release.languages.audio.iter().copied()).filter(|l| !matches!(l, Lang::EspanolSinConfirmar | Lang::Multi)).collect();
            found.sort();
            let mut options: Vec<Option<Lang>> = vec![None];
            for l in base.languages.iter().copied().chain(found) { if !options.contains(&Some(l)) { options.push(Some(l)) } }
            s.language = cycle(&options, &s.language, 1);
            (s.filter.languages, s.filter.only_preferred) = match s.language { Some(l) => (vec![l], true), None => (base.languages, false) };
        }
        self.show_sources();
    }
    pub fn cycle_resolution(self: &Rc<Self>) {
        { let s = &mut self.st.borrow_mut().sources; s.filter.max_resolution = cycle(&settings::RESOLUTIONS, &s.filter.max_resolution, -1); }
        self.show_sources();
    }
    pub fn cycle_origin(self: &Rc<Self>) {
        {
            let s = &mut self.st.borrow_mut().sources;
            let mut all: Vec<Option<String>> = vec![None];
            for f in &s.all { if !all.contains(&Some(f.origin.clone())) { all.push(Some(f.origin.clone())) } }
            s.origin = cycle(&all, &s.origin, 1);
        }
        self.show_sources();
    }
    /// Vuelve a aplicar lo aprendido sobre un archivo a la lista que ya está en pantalla.
    pub fn refresh_spanish(self: &Rc<Self>) {
        {
            let st = &mut *self.st.borrow_mut();
            for f in &mut st.sources.all { clarify(f, None, &st.learned, &st.marked) }
        }
        self.show_sources();
    }
    pub fn toggle_cached(self: &Rc<Self>) {
        { let s = &mut self.st.borrow_mut().sources; s.filter.only_cached = !s.filter.only_cached; }
        self.show_sources();
    }

    /// `save`: descargar en lugar de reproducir.
    pub fn play_source(self: &Rc<Self>, i: usize, save: bool) {
        let save = save || self.st.borrow().sources.save;
        let (epoch, found, wanted) = { let s = &self.st.borrow().sources; let Some(f) = s.shown.get(i) else { return }; (s.epoch, f.clone(), s.wanted.clone()) };
        if !save { self.st.borrow_mut().sources.uses(&found) }
        let t = self.ui.global::<Str>();
        if let Some(url) = &found.stream.url { let url = url.clone(); self.use_source(&url, wanted, found, save); return }
        let Some(torrent) = torrent(&found, &wanted) else { self.say(t.get_not_supported()); return };
        let services = configured();
        if services.is_empty() { self.say(t.get_need_debrid()); return }
        let client = self.http.clone();
        let from = self.page();
        self.say(t.get_preparing());
        self.task(resolve(client, services, torrent), move |a, r| {
            // El usuario puede haberse ido a otra parte mientras tanto.
            if a.st.borrow().sources.epoch != epoch || a.page() != from { return }
            let t = a.ui.global::<Str>();
            let alone = !save && a.st.borrow().sources.alone;
            // Con la clave mal fallarían todas.
            if let Err(e) = &r && alone && !matches!(e, Error::Unauthorized) { note!("preparar la fuente: {e}"); if a.next_source(false) { return } }
            let bad = r.is_err();
            match r {
                Ok(url) => a.use_source(&url, wanted, found, save),
                Err(Error::NotCached) => a.say(t.get_not_cached()),
                Err(Error::NoVideo) => a.say(t.get_no_video()),
                Err(Error::Unauthorized) => a.say(t.get_key_bad()),
                Err(e) => a.say(e.to_string().into()),
            }
            // El vídeo ya estaba parado: no queda nada que ver aquí.
            if bad && alone && from == Page::Player { a.back() }
        });
    }
    fn use_source(self: &Rc<Self>, url: &str, wanted: Wanted, found: Found, save: bool) {
        if !save {
            { let st = &mut *self.st.borrow_mut(); if let Some(p) = st.playing.as_ref().filter(|p| p.wanted.video() == wanted.video()) { st.resume_at = Some((wanted.video().into(), p.position())) } }
            self.play(url, wanted, Some(found));
            let changed = { let s = &self.st.borrow().sources; s.alone && !s.tried.is_empty() };
            if changed { self.say(self.ui.global::<Str>().get_source_changed()) }
            return;
        }
        self.save_offline(url, wanted, &found, false);
        if self.st.borrow().sources.save { self.back() }
    }
}

fn wanted(meta: &Meta, index: Option<usize>) -> Wanted {
    let title = match index.map(|i| &meta.videos[i]) {
        Some(v) => format!("{} · {}×{:02}{}", meta.name, v.season.unwrap_or(1), v.episode.unwrap_or(1), v.title.as_ref().map(|t| format!(" · {t}")).unwrap_or_default()),
        None => meta.name.clone(),
    };
    Wanted { meta: meta.clone(), index, title }
}

/// Identidad para no repetir fuentes. `None` si no se puede reproducir.
fn identity(s: &Stream) -> Option<String> {
    if let Some(u) = s.url.as_ref().filter(|u| u.starts_with("http://") || u.starts_with("https://")) { return Some(u.clone()) }
    s.info_hash.as_ref().map(|h| format!("{}:{}", h.to_lowercase(), s.file_idx.unwrap_or(0)))
}

/// Nombre que identifica el archivo entre búsquedas. El tamaño evita confundir nombres genéricos.
pub fn file_key(f: &Found) -> String { format!("{}|{}", file_name(f).to_lowercase(), f.release.size.unwrap_or(0)) }
fn file_name(f: &Found) -> &str {
    f.stream.behavior_hints.filename.as_deref().or(f.stream.title.as_deref()).or(f.stream.description.as_deref()).or(f.stream.name.as_deref()).unwrap_or("").lines().next().unwrap_or("")
}

/// Concreta qué español lleva una fuente: lo dicho por el usuario, lo visto en el archivo o el país de la obra.
fn clarify(f: &mut Found, native: Option<Lang>, learned: &HashMap<String, Vec<Lang>>, marked: &HashMap<String, Lang>) {
    let key = file_key(f);
    let audio = &mut f.release.languages.audio;
    if let Some(l) = marked.get(&key) { lang::set_spanish(audio, &[*l]) }
    else if let Some(l) = learned.get(&key) { lang::set_spanish(audio, l) }
    else if let Some(n) = native && let Some(l) = audio.iter_mut().find(|l| **l == Lang::EspanolSinConfirmar) { *l = n; audio.sort(); audio.dedup(); }
}

/// "[TB · en caché]", "[TB · descargar]" o "[RD]" si el servicio no permite saberlo.
fn badge(f: &Found, owner: &HashMap<String, &'static str>, services: &[(Service, String)], t: &Str) -> String {
    let own = || {
        let hash = f.stream.info_hash.as_ref().filter(|_| f.stream.url.is_none())?;
        owner.get(&hash.to_lowercase()).copied().or_else(|| services.first().map(|s| s.0.code()))
    };
    match (f.debrid.or_else(own), f.cached) {
        (None, _) => String::new(),
        (Some(d), Some(true)) => format!("[{d} · {}]", t.get_cached()),
        (Some(d), Some(false)) => format!("[{d} · {}]", t.get_download()),
        (Some(d), None) => format!("[{d}]"),
    }
}

fn size(b: u64) -> String { if b >= 1 << 30 { format!("{:.1} GB", b as f64 / (1u64 << 30) as f64) } else { format!("{} MB", b >> 20) } }
/// Los que dice el nombre y los que trae la propia fuente aparte.
fn subtitles(f: &Found) -> Vec<Lang> {
    let mut v = f.release.languages.subtitles.clone();
    v.extend(f.stream.subtitles.iter().filter_map(|s| lang::track(&s.lang, "")));
    v.sort();
    v.dedup();
    v
}
/// Fuente en una línea, para la lista del reproductor.
fn option(f: &Found, preferred: &[Lang], debrid: String, now: bool) -> Track {
    let r = &f.release;
    let mut head = vec![if r.resolution == Resolution::Unknown { "—".into() } else { App::resolution_name(r.resolution).to_string() }];
    head.extend(r.size.map(size));
    let tail: Vec<&str> = [debrid.as_str(), &f.origin, file_name(f)].into_iter().filter(|s| !s.is_empty()).collect();
    Track { id: identity(&f.stream).unwrap_or_default().into(), label: head.join(" · ").into(), detail: tail.join(" · ").into(), selected: now, audio: flags(&r.languages.audio, preferred), subs: flags(&subtitles(f), preferred) }
}

fn row(f: &Found, preferred: &[Lang], debrid: String) -> Source {
    let r = &f.release;
    let mut tags: Vec<Tag> = vec![];
    let mut add = |t: &str, tone| tags.push(Tag { text: t.into(), tone });
    for h in &r.hdr { add(match h { Hdr::Hlg => "HLG", Hdr::Hdr10 => "HDR10", Hdr::Hdr10Plus => "HDR10+", Hdr::DolbyVision => "Dolby Vision" }, 3) }
    match r.source { Origin::Remux => add("REMUX", 3), Origin::BluRay => add("BluRay", 0), Origin::WebDl => add("WEB-DL", 0), Origin::WebRip => add("WEBRip", 0), Origin::Hdtv => add("HDTV", 0), Origin::Dvd => add("DVD", 0), Origin::Cam => add("CAM", 0), Origin::Unknown => {} }
    if let Some(c) = r.codec { add(match c { Codec::Av1 => "AV1", Codec::Hevc => "HEVC", Codec::Avc => "H.264", Codec::Xvid => "XviD" }, 0) }
    if let Some(a) = r.audio.iter().max() {
        let name = match a { Audio::Aac => "AAC", Audio::Dd => "DD", Audio::DdPlus => "DD+", Audio::Dts => "DTS", Audio::DtsHd => "DTS-HD", Audio::TrueHd => "TrueHD", Audio::Atmos => "Atmos" };
        add(&r.channels.as_ref().map_or(name.to_string(), |c| format!("{name} {c}")), 0);
    }
    Source {
        audio: flags(&r.languages.audio, preferred), subs: flags(&subtitles(f), preferred),
        title: file_name(f).into(), debrid: debrid.into(), origin: f.origin.as_str().into(), tracker: f.tracker.clone().unwrap_or_default().into(),
        resolution: if r.resolution == Resolution::Unknown { "—".into() } else { App::resolution_name(r.resolution).into() },
        tags: model(tags), size: r.size.map(size).unwrap_or_default().into(), seeders: r.seeders.map(|s| format!("▲ {s}")).unwrap_or_default().into(),
        cached: match f.cached { Some(true) => 1, Some(false) => 2, None => 0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacements_keep_the_language() {
        use Lang::*;
        let wanted = [Castellano, English];
        assert!(same_voice(&[Castellano, Latino], &[Castellano], &wanted));
        assert!(!same_voice(&[Castellano], &[Latino], &wanted));
        assert!(!same_voice(&[Castellano], &[EspanolSinConfirmar], &wanted));
        // Si se estaba viendo en inglés, se sigue en inglés.
        assert!(!same_voice(&[English], &[Castellano], &wanted));
        assert!(!same_voice(&[Latino], &[Castellano], &wanted));
        assert!(same_voice(&[], &[], &wanted) && same_voice(&[], &[Castellano], &wanted) && !same_voice(&[], &[Latino], &wanted));
    }
    #[test]
    fn automatic_choice() {
        let f = |name: &str, label: &str, group: &str| Found::new("A", serde_json::from_value(serde_json::json!({ "name": label, "title": name, "url": "https://x/y", "behaviorHints": { "bingeGroup": group } })).unwrap(), "");
        let all = [f("A 1080p Latino", "[TB+]", "a"), f("B 1080p Castellano", "[TB download]", "b"), f("C 1080p Spanish", "[TB+]", "c"), f("D 720p Castellano", "[TB+]", "d")];
        let auto = |next, g: Option<&str>| Auto { next, group: g.map(Into::into), habit: None };
        // Ni la que hay que descargar, ni la dudosa, ni la de la otra variante.
        assert_eq!(choose(&all, &[Lang::Castellano], &auto(false, None)), Some(3));
        assert_eq!(choose(&all[..3], &[Lang::Castellano], &auto(false, None)), None);
        assert_eq!(choose(&all[..3], &[Lang::Castellano], &auto(true, Some("c"))), Some(2));
        assert_eq!(choose(&all[..2], &[Lang::Castellano], &auto(true, Some("b"))), Some(0));
        assert_eq!(choose(&all, &[], &auto(false, None)), Some(0));
        // Se busca una como la que fue bien, pero nunca en otro idioma.
        let more = [f("E 2160p Castellano 20 GB", "[TB+]", "e"), f("F 1080p Castellano 3 GB", "[TB+]", "f"), f("G 1080p Castellano 2 GB", "[TB+]", "g"), f("H 1080p Latino 2 GB", "[TB+]", "h")];
        let like = |n: usize| Auto { next: false, group: None, habit: Some(Habit::of(&more[n])) };
        assert_eq!((choose(&more, &[Lang::Castellano], &like(2)), choose(&more, &[Lang::Castellano], &like(3)), choose(&more, &[Lang::Castellano], &like(0))), (Some(1), Some(1), Some(0)));
    }
}
