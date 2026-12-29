//! Estado de la aplicación y conexión entre las pantallas y el núcleo. Todo corre en el hilo de la interfaz
//! salvo lo que se lanza con `App::task`.
use crate::images::{self, Images};
use crate::settings::{self, Key, Settings, cycle};
use crate::shelf::{Card, Row, Shelf};
use crate::sources::SourceState;
use crate::playback::Playing;
use crate::*;
use lumbra_core::addon::{self, Catalog as AddonCatalog, Meta};
use lumbra_core::debrid::{self, Service};
use lumbra_core::lang::Lang;
use lumbra_core::store::{LibraryItem, Progress, Store, StoredAddon};
use crate::account::Ask;
use crate::browse::Browsing;
use lumbra_core::news::{self, Aired};
use lumbra_core::{Error, http, platforms, plugin, tmdb, update, voice};
use lumbra_mpv::Player;
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel, invoke_from_event_loop};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

thread_local!(static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) });
pub fn app() -> Option<Rc<App>> { APP.with_borrow(Clone::clone) }
pub fn with(f: impl FnOnce(&Rc<App>)) { if let Some(a) = app() { f(&a) } }

/// Caducidad de los catálogos guardados, en segundos.
const CATALOG_AGE: i64 = 3 * 3600;
/// Puntos de alto con los que se dibuja en una tele.
const TV_TALL: f32 = 700.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRepo { pub url: String, pub manifest: plugin::Manifest, pub enabled: bool }

#[derive(Default)]
pub struct Open { pub meta: Meta, pub season: u32, pub shown: Vec<usize>, pub similar: Vec<platforms::Similar>, pub cast: Vec<lumbra_core::people::Actor>, pub saga: lumbra_core::sagas::Saga }

pub struct State {
    pub profile: i64,
    pub settings: Settings,
    pub addons: Vec<StoredAddon>,
    pub plugins: Vec<PluginRepo>,
    pub home: Shelf, pub search: Shelf, pub library: Shelf, pub browse: Shelf, pub calendar: Shelf, pub browsing: Browsing, pub sagas: Vec<lumbra_core::sagas::Saga>,
    pub home_slots: Vec<Option<Row>>, home_order: Vec<String>,
    stack: Vec<Page>,
    keys: Vec<Key>,
    pub search_epoch: u64, pub home_epoch: u64, pub detail_epoch: u64,
    pub open: Option<Open>,
    /// Fichas a las que volver desde sus parecidos, con su imagen y lo que se estaba explorando.
    pub trail: Vec<(Open, Image, Browsing)>,
    /// Lo que se abra a continuación es el episodio siguiente.
    /// Instalador ya descargado, para cuando se cierre.
    pub update_file: Option<PathBuf>,
    pub ahead: Option<crate::sources::Ahead>,
    pub batch: Option<crate::sources::Batch>,
    /// Episodios que se preparan solos cuando acabe lo que haya en marcha.
    pub waiting_batches: std::collections::VecDeque<crate::sources::Batch>,
    /// Búsqueda de la que son las filas y el puesto de cada una.
    pub search_ranks: (u64, HashMap<u64, u8>),
    pub choose: crate::discover::Choosing,
    /// Filas del inicio que enseña el panel para ordenarlas.
    pub row_ids: Vec<String>,
    pub keep_speed: bool,
    /// Vídeo y segundo en el que seguir, al cambiar de fuente o venir de otro aparato.
    pub resume_at: Option<(String, f64)>,
    pub sources: SourceState,
    pub playing: Option<Playing>,
    /// Español que contiene de verdad cada archivo ya abierto.
    pub learned: HashMap<String, Vec<Lang>>,
    /// Lo que ha dicho el usuario a mano; manda sobre todo lo demás.
    pub marked: HashMap<String, Lang>,
    /// El perfil activo es infantil.
    pub kids: bool,
    /// Aún no se ha elegido perfil: solo se ve la pantalla de perfiles.
    pub locked: bool,
    pub ask: Option<Ask>,
    /// Ajuste que espera una segunda pulsación.
    pub confirm: Option<Key>,
    /// Ajuste cuyas opciones se están enseñando.
    pub choosing: Option<Key>,
    /// Carátula con el menú abierto: pantalla, fila y columna.
    held: Option<(Page, Card)>,
    /// Código que se enseña mientras se espera al otro equipo; al soltar el canal deja de ofrecerse.
    pub giving: Option<(String, tokio::sync::oneshot::Sender<()>)>,
    /// Lo que ha llegado de otro equipo, hasta elegir qué se copia.
    pub arrived: Option<serde_json::Value>,
    pub trakt_code: Option<String>, pub trakt_busy: bool,
    pub update: Option<update::Release>,
    pub voice_progress: Option<u8>,
}

/// De dónde sale una fila del inicio.
pub enum Place { Addon(String, String, String), Platform(usize, usize), Kids(usize, usize), News, Going, Soon, ForYou, Sagas }
pub struct Feed { pub id: String, pub title: String, pub key: String, pub from: Place }

pub struct App {
    /// Carpeta de los datos y lo último escrito para el widget.
    /// Hay un ajuste o una traducción de subtítulos en marcha, y el ajuste que está puesto.
    pub syncing: Cell<bool>, pub fine_on: RefCell<Option<crate::captions::Fine>>,
    pub clock: crate::limit::Clock, #[cfg(windows)] pub rate: crate::rate::Held, pub shop: crate::market::Shop,
    pub together: crate::room::Together, pub remote: crate::remote::Remote, pub dir: std::path::PathBuf, pub widget: RefCell<String>,
    pub ui: AppWindow, pub player: Player, pub store: Arc<Store>,
    pub http: reqwest::Client, pub sandbox: reqwest::Client, pub addon: addon::Client,
    images: Arc<Images>, runtime: tokio::runtime::Handle,
    pub st: RefCell<State>,
    toast: Timer, hide: Timer, typing: Timer, hero: Timer, pub rush: Timer, pub fitting: Timer, pub stuck: Timer,
    pub eye: crate::fit::Eye,
    /// Pantallas para el dedo: primera fila a la vista, cuántas y cuántas carátulas por fila.
    views: RefCell<std::collections::HashMap<i32, (i32, i32, i32)>>,
    pub fullscreen: Cell<bool>,
    /// Aumento de la interfaz y escala que pide la pantalla.
    zoom: Cell<(f32, f32)>,
    pub before_float: Cell<Option<slint::LogicalSize>>,
    pub offline: crate::offline::Queue, pub tv: crate::tv::Tv,
    pub cloud: crate::cloud::Cloud, pub thumbs: crate::thumbs::Thumbs,
    /// El dibujo del vídeo se prepara en la primera reproducción: ocupa mucha memoria.
    pub video_ready: Cell<bool>,
    /// Altura de los subtítulos de lo que se ve, cuando no hay controles encima.
    pub sub_place: Cell<u32>,
    pub waiting: RefCell<Option<String>>,
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LUMBRA_DATA") { return d.into() }
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    base.unwrap_or_else(|| ".".into()).join("Lumbra")
}

pub fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> { ModelRc::new(VecModel::from(v)) }

impl App {
    pub fn start(ui: AppWindow, runtime: tokio::runtime::Handle) -> Result<Rc<Self>, Box<dyn std::error::Error>> {
        let dir = data_dir();
        std::fs::create_dir_all(&dir)?;
        let store = Arc::new(Store::open(&dir.join("lumbra.db"))?);
        let http = http::client()?;
        // Solo lo ponen las compilaciones de prueba: el registro lleva las direcciones de los vídeos.
        let log = std::env::var("LUMBRA_REGISTRO").unwrap_or_default();
        // Android no da a mpv los certificados del sistema: sin ellos rechaza cualquier https.
        #[cfg(target_os = "android")]
        let certs = { let p = dir.join("certificados.pem"); http::write_certs(&p)?; p.to_string_lossy().into_owned() };
        let player = Player::new(
            &[#[cfg(target_os = "android")] ("tls-ca-file", &certs), #[cfg(target_os = "android")] ("tls-verify", "yes"), ("log-file", &log), ("hwdec", if cfg!(target_os = "android") { "mediacodec,mediacodec-copy" } else if cfg!(windows) { "auto" } else { "auto-safe" }), ("cache", "yes"), ("demuxer-max-bytes", "96MiB"), ("demuxer-max-back-bytes", "32MiB"), ("network-timeout", "20"), ("sub-auto", "no"), ("sub-font-size", "46")],
            |event| { let _ = invoke_from_event_loop(move || if let Some(a) = app() { a.on_player(event) }); },
        )?;
        let profiles = store.profiles()?;
        let profile = store.setting::<i64>(1, "active-profile")?.filter(|p| profiles.iter().any(|x| x.id == *p)).unwrap_or(1);
        let app = Rc::new(Self {
            player, runtime, http: http.clone(), sandbox: http::sandboxed_client()?, addon: addon::Client::new(http.clone()),
            images: Arc::new(Images::new(http, dir.join("images"))),
            st: RefCell::new(State {
                profile, settings: Settings::default(), addons: store.addons()?, plugins: store.setting(1, "plugins")?.unwrap_or_default(),
                home: Shelf::default(), search: Shelf::default(), library: Shelf::default(), browse: Shelf::default(), calendar: Shelf::default(), waiting_batches: Default::default(), sagas: vec![], search_ranks: Default::default(), choose: Default::default(), row_ids: vec![], browsing: Browsing::default(), home_slots: vec![], home_order: vec![], stack: vec![], keys: vec![],
                search_epoch: 0, home_epoch: 0, detail_epoch: 0, open: None, trail: vec![], keep_speed: false, resume_at: None, ahead: None, batch: None, update_file: None, sources: SourceState::default(), playing: None,
                learned: store.setting(1, "learned-spanish")?.unwrap_or_default(), marked: store.setting(1, "marked-spanish")?.unwrap_or_default(),
                kids: false, locked: profiles.len() > 1 || profiles.iter().any(|p| p.locked), ask: None, confirm: None, choosing: None, held: None, giving: None, arrived: None, trakt_code: None, trakt_busy: false, update: None, voice_progress: None,
            }),
            syncing: Default::default(), fine_on: Default::default(), clock: Default::default(), #[cfg(windows)] rate: Default::default(), shop: Default::default(),
            together: Default::default(), remote: Default::default(), dir: dir.clone(), widget: RefCell::default(), store, ui, toast: Timer::default(), hide: Timer::default(), typing: Timer::default(), hero: Timer::default(), rush: Timer::default(), fitting: Timer::default(), stuck: Timer::default(), eye: Default::default(), views: Default::default(), fullscreen: Cell::new(false), zoom: Cell::new((1.0, 0.0)), before_float: Cell::default(), offline: Default::default(), cloud: Default::default(), thumbs: Default::default(), tv: Default::default(), video_ready: Cell::new(false), sub_place: Cell::new(100), waiting: RefCell::default(),
        });
        APP.set(Some(app.clone()));
        {
            let st = app.st.borrow();
            let c = app.ui.global::<Catalog>();
            c.set_home(st.home.model());
            c.set_search(st.search.model());
            c.set_library(st.library.model());
            c.set_calendar(st.calendar.model());
            app.ui.global::<Browse>().set_grid(st.browse.model());
        }
        // Para poder ponerle el modo noche al sonido.
        if let Some(s) = crate::device::session() { for (k, v) in [("ao", "audiotrack,opensles"), ("audiotrack-session-id", &s.to_string())] { if let Err(e) = app.player.set(k, v) { note!("{k}: {e}") } } }
        app.wire();
        app.load_profile();
        // Con varios perfiles se pregunta quién está viendo.
        if app.st.borrow().locked { app.go(Page::Profiles) }
        app.first_guide();
        app.first_run();
        if !app.st.borrow().locked { app.sync_trakt(true) }
        app.check_update(false);
        app.next_download();
        app.start_cloud();
        app.start_remote();
        app.clean_downloads();
        // Con todo lo demás ya en marcha.
        Timer::single_shot(Duration::from_secs(12), || with(|a| a.keep_ready()));
        #[cfg(target_os = "android")]
        crate::device::notices(crate::notices::enabled(&app.store), false);
        let (s, d) = (app.store.clone(), dir.join("images"));
        app.runtime.spawn_blocking(move || { let _ = s.prune_cache(30); Images::prune(&d) });
        Ok(app)
    }
    pub fn finish() { APP.set(None) }

    /// Ejecuta `work` en segundo plano y `then` de vuelta en el hilo de la interfaz.
    pub fn task<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static, then: impl FnOnce(&Rc<App>, T) + Send + 'static) {
        self.runtime.spawn(async move {
            let out = work.await;
            let _ = invoke_from_event_loop(move || if let Some(a) = app() { then(&a, out) });
        });
    }

    pub fn say(&self, text: SharedString) {
        self.ui.global::<Ui>().set_toast(text);
        let weak = self.ui.as_weak();
        self.toast.start(TimerMode::SingleShot, Duration::from_millis(3800), move || if let Some(ui) = weak.upgrade() { ui.global::<Ui>().set_toast("".into()) });
    }

    fn wire(self: &Rc<Self>) {
        macro_rules! on { ($global:ident . $method:ident ( $($arg:ident),* ) |$a:ident $(, $same:ident)*| $body:expr) => {
            self.ui.global::<$global>().$method(move |$($arg),*| if let Some($a) = app() { $body; })
        } }
        on!(Ui.on_go(p) |a, p| a.go(p));
        on!(Ui.on_back() |a| a.back());
        on!(Ui.on_fullscreen() |a| { a.fullscreen.set(!a.fullscreen.get()); a.ui.window().set_fullscreen(a.fullscreen.get()); a.match_rate() });
        on!(Ui.on_user_active() |a| a.show_controls());
        on!(Ui.on_float() |a| a.float());
        on!(Downloads.on_pick(i) |a, i| a.pick_download(i));
        on!(Downloads.on_remove(i) |a, i| a.remove_download(i));
        on!(Cast.on_find() |a| a.find_tvs());
        on!(Cast.on_pick(i) |a, i| a.send_to_tv(i));
        on!(Cast.on_leave() |a| a.leave_tv(true));
        on!(Catalog.on_scroll(p, r, f) |a, p, r, f| if let Some(s) = Self::shelf(&mut a.st.borrow_mut(), p) { s.scroll(r.max(0) as usize, f.max(0) as usize) });
        on!(Catalog.on_seen(p, r, f, v) |a, p, r, f, v| a.load_posters(p, r, f, v));
        on!(Catalog.on_view(p, top, rows, across) |a, p, top, rows, across| { a.views.borrow_mut().insert(p as i32, (top, rows, across)); a.refresh_posters(p) });
        on!(Catalog.on_pan(p, r, f) |a, p, r, f| { if let Some(s) = Self::shelf(&mut a.st.borrow_mut(), p) { s.scroll(r.max(0) as usize, f.max(0) as usize) } a.refresh_posters(p) });
        on!(Ui.on_enter(p) |a, p| a.enter_section(p));
        on!(Ui.on_shrink() |a| a.float_window(true));
        self.ui.global::<Ui>().on_level(|k| crate::device::level(if k == 1 { crate::device::Level::Brightness } else { crate::device::Level::Volume }));
        self.ui.global::<Ui>().on_set_level(|k, v| crate::device::set_level(if k == 1 { crate::device::Level::Brightness } else { crate::device::Level::Volume }, v));
        on!(Catalog.on_hold(p, r, c) |a, p, r, c| a.hold_card(p, r, c));
        on!(CardMenu.on_pick(id) |a, id| a.pick_card(&id));
        on!(Ui.on_turn(wide) |_a, wide| crate::device::screen(crate::device::Screen::Video { wide }));
        on!(Catalog.on_open(p, r, c) |a, p, r, c| a.open_card(p, r, c));
        on!(Catalog.on_find(q) |a, q| a.find(q));
        on!(Catalog.on_remove(r, c) |a, r, c| a.remove_card(r, c));
        on!(Catalog.on_browse(r) |a, r| a.browse_row(r));
        on!(Browse.on_pick(c) |a, c| a.open_chip(c));
        on!(Browse.on_choose(i) |a, i| a.choose_option(i));
        on!(Services.on_toggle(id) |a, id| a.toggle_service(id));
        on!(Services.on_shift(id, by) |a, id, by| a.move_service(id, by));
        on!(Services.on_done() |a| a.ui.global::<Services>().set_open(false));
        on!(Choose.on_show() |a| a.show_choose());
        on!(Choose.on_with(i) |a, i| a.choose_with(i));
        on!(Choose.on_vote(yes) |a, yes| a.vote(yes));
        on!(Choose.on_turn() |a| a.choose_turn());
        on!(Choose.on_again() |a| a.deal());
        on!(Summary.on_show(by) |a, by| a.show_year(by));
        on!(Summary.on_share() |a| a.share_year());
        on!(Ui.on_listen() |a| crate::device::listen(&a.tmdb_language().replace('_', "-")));
        on!(Account.on_show() |a| a.show_account());
        on!(Account.on_submit(s, x, y) |a, s, x, y| a.submit_account(s, &x, &y));
        on!(Pair.on_take(c) |a, c| a.take_copy(c.into()));
        on!(Pair.on_apply(all) |a, all| a.apply_copy(all));
        on!(Pair.on_close() |a| a.close_pair());
        on!(Pair.on_scan() |a| crate::device::scan(&a.ui.global::<Str>().get_scan_help()));
        on!(Report.on_share() |a| crate::device::share(&a.ui.global::<Report>().get_text()));
        on!(Welcome.on_choose_language(i) |a, i| a.guide_language(i as usize));
        on!(Welcome.on_key(i, t) |a, i, t| a.guide_key(i as usize, &t));
        on!(Welcome.on_other() |a| a.open_take());
        on!(Welcome.on_done() |a| a.end_guide());
        on!(Pin.on_done(t) |a, t| a.answer_pin(&t));
        on!(Details.on_play() |a| { let auto = a.st.borrow().settings.auto_source; a.play_default(auto) });
        on!(Details.on_action(id) |a, id| a.detail_action(&id));
        on!(Details.on_person(i) |a, i| a.open_person(i as usize));
        on!(Details.on_mark(i) |a, i| a.mark(Some(i)));
        on!(Details.on_sources() |a| { let i = a.default_index(); a.open_sources(i, false) });
        on!(Details.on_episode(i) |a, i| a.play_episode(i));
        on!(Details.on_select_season(s) |a, s| { if let Some(o) = &mut a.st.borrow_mut().open { o.season = s as u32 } a.show_episodes() });
        on!(Details.on_save() |a| a.open_lists(false));
        on!(Lists.on_administer() |a| a.open_lists(true));
        on!(Lists.on_toggle(id) |a, id| a.toggle_list(id));
        on!(Lists.on_create(n) |a, n| a.create_list(&n));
        on!(Lists.on_rename(id, n) |a, id, n| a.rename_list(id, &n));
        on!(Lists.on_remove(id) |a, id| a.remove_list(id));
        on!(Sources.on_play(i) |a, i| { a.hold_sources(); a.play_source(i as usize, false) });
        on!(Sources.on_download(i) |a, i| { a.hold_sources(); a.play_source(i as usize, true) });
        on!(Sources.on_hold() |a| a.hold_sources());
        on!(Sources.on_cycle_language() |a| a.cycle_language());
        on!(Sources.on_cycle_resolution() |a| a.cycle_resolution());
        on!(Sources.on_toggle_cached() |a| a.toggle_cached());
        on!(Sources.on_cycle_origin() |a| a.cycle_origin());
        on!(Playback.on_toggle() |a| if a.casting() { a.tv_toggle() } else { let _ = a.player.command(&["cycle", "pause"]); });
        on!(Room.on_create() |a| a.enter_room(None));
        on!(Room.on_join(code) |a, code| a.enter_room(Some(&code)));
        on!(Room.on_leave() |a| a.leave_room());
        on!(Room.on_share() |a| crate::device::share(&a.ui.global::<Room>().get_code()));
        on!(Market.on_show() |a| a.open_market());
        on!(Market.on_search(q) |a, q| a.search_market(&q));
        on!(Market.on_filter(w) |a, w| a.filter_market(w));
        on!(Market.on_pick(i) |a, i| a.take_market(i.max(0) as usize));
        on!(Import.on_login(e, p) |a, e, p| a.import_stremio(&e, &p));
        on!(Import.on_file() |a| a.pick_import());
        on!(Mando.on_press(id) |a, id| a.remote_press(&id));
        on!(Mando.on_text(t) |a, t| a.remote_text(&t));
        on!(Mando.on_seek(p) |a, p| a.remote_seek(p));
        on!(Mando.on_connect(i) |a, i| a.connect_device(i.max(0) as usize, None));
        on!(Mando.on_forget(i) |a, i| a.forget_device(i.max(0) as usize));
        on!(Mando.on_show() |a| a.open_remote());
        on!(Mando.on_add() |a| { a.ui.global::<Mando>().set_open(false); a.hang_up(); a.open_take(); a.ui.global::<Pair>().set_linking(true) });
        on!(Mando.on_bring() |a| a.bring());
        on!(Mando.on_close() |a| { a.ui.global::<Mando>().set_open(false); a.hang_up() });
        on!(Playback.on_seek_by(s) |a, s| if a.casting() { a.tv_seek(Some(s.into()), 0.0) } else { a.sought_by(s.into()); let _ = a.player.seek_by(s.into()); a.room_moved(None) });
        on!(Playback.on_seek_to(s) |a, s| if a.casting() { a.tv_seek(None, s.into()) } else { a.sought(s.into()); let _ = a.player.seek_to(s.into()); a.room_moved(Some(s.into())) });
        on!(Playback.on_set_volume(v) |a, v| a.set_volume(v));
        on!(Playback.on_pick_audio(id) |a, id| a.pick_audio(&id));
        on!(Playback.on_pick_subtitle(id) |a, id| a.choose_by_hand(&id));
        on!(Playback.on_next() |a| a.play_next());
        on!(Playback.on_stay() |a| a.stay());
        on!(Playback.on_skip_now() |a| a.skip_segment());
        on!(Playback.on_preview(s) |a, s| a.preview(s));
        on!(Playback.on_find_sources() |a| a.other_sources());
        on!(Playback.on_pick_source(id) |a, id| a.switch_source(&id));
        on!(Playback.on_tweak(id) |a, id| a.tweak(&id));
        on!(Config.on_add_addon(url) |a, url| a.add_addon(&url));
        on!(Config.on_toggle_addon(i) |a, i| a.toggle_addon(i as usize));
        on!(Config.on_remove_addon(i) |a, i| a.remove_addon(i as usize));
        on!(Config.on_change(i, by) |a, i, by| a.change_setting(i as usize, by));
        on!(Config.on_options(i) |a, i| a.show_options(i as usize));
        on!(Config.on_set_text(i, t) |a, i, t| a.set_text(i as usize, t.trim()));
        on!(Config.on_pick_profile(i) |a, i| a.pick_profile(i as usize));
        on!(Config.on_add_profile(n) |a, n| a.add_profile(n.trim()));
        on!(Config.on_edit_profile(i, what) |a, i, what| a.edit_profile(i as usize, what));
    }

    // ---- Navegación ----
    pub fn page(&self) -> Page { self.ui.global::<Ui>().get_page() }
    pub fn show(&self, page: Page) {
        let now = self.page();
        if now != page { self.st.borrow_mut().stack.push(now); self.ui.global::<Ui>().set_page(page) }
    }
    /// Quita la última pantalla de la pila si es esa.
    pub fn drop_page(&self, page: Page) { let s = &mut self.st.borrow_mut().stack; if s.last() == Some(&page) { s.pop(); } }
    pub fn go(self: &Rc<Self>, page: Page) {
        self.ui.global::<Ui>().set_typing(false);
        let page = { let st = self.st.borrow(); if st.locked { Page::Profiles } else if st.kids && matches!(page, Page::Addons | Page::Settings) { Page::Home } else { page } };
        self.st.borrow_mut().confirm = None;
        self.to_top(page);
        // Las secciones del menú empiezan una navegación nueva.
        self.st.borrow_mut().stack.clear();
        self.st.borrow_mut().trail.clear();
        match page {
            Page::Home => self.load_home(),
            Page::Library => self.load_library(),
            Page::Addons => self.show_addons(),
            Page::Downloads => self.show_downloads(),
            Page::Settings => self.show_settings(),
            Page::Profiles => self.show_profiles(),
            Page::Browse => self.start_browse(Browsing::default()),
            Page::Calendar => self.load_calendar(),
            _ => {}
        }
        self.ui.global::<Ui>().set_page(page);
    }
    pub fn touch(&self) -> bool { self.ui.global::<Ui>().get_touch() }
    /// Abre una sección desde "Más": Atrás vuelve allí.
    pub fn enter_section(self: &Rc<Self>, page: Page) {
        self.go(page);
        // En el ordenador se llega desde la biblioteca.
        if self.page() == page { self.st.borrow_mut().stack.push(if self.touch() { Page::More } else { Page::Library }) }
    }
    /// Tocar la sección en la que ya se está vuelve arriba.
    fn to_top(&self, page: Page) {
        if self.page() != page { return }
        let c = self.ui.global::<Catalog>();
        match page {
            Page::Home => c.set_home_pos(0.0),
            Page::Search => c.set_search_pos(0.0),
            Page::Library => c.set_library_pos(0.0),
            _ => {}
        }
    }
    pub fn back(self: &Rc<Self>) {
        let from = self.page();
        if from == Page::Player { self.close_player(); }
        let Some(to) = self.st.borrow_mut().stack.pop() else {
            if from == Page::Home { if self.touch() { crate::device::screen(crate::device::Screen::Leave) } else { self.ui.global::<Ui>().set_nav(true) } } else { self.go(Page::Home) }
            return;
        };
        match to {
            Page::Details => { if from == Page::Browse { self.restore_detail() } self.show_detail() }
            Page::Downloads => self.show_downloads(),
            Page::Home => self.load_home(),
            Page::Library => self.load_library(),
            Page::Calendar => self.refresh_posters(Page::Calendar),
            _ => {}
        }
        self.ui.global::<Ui>().set_page(to);
    }
    fn show_controls(&self) {
        let ui = self.ui.global::<Ui>();
        if !ui.get_controls() { ui.set_controls(true) }
        // Los subtítulos suben mientras se ven los controles, para que no se tapen.
        let _ = self.player.set("sub-pos", &self.sub_place.get().min(82).to_string());
        self.hide.start(TimerMode::SingleShot, Duration::from_secs(3), || {
            let Some(a) = app() else { return };
            a.ui.global::<Ui>().set_controls(false);
            if !a.ui.global::<Playback>().get_paused() { let _ = a.player.set("sub-pos", &a.sub_place.get().to_string()); }
        });
    }

    // ---- Catálogos ----
    fn first_run(self: &Rc<Self>) {
        let http = self.addon.clone();
        let known: Vec<String> = self.st.borrow().addons.iter().map(|a| a.url.clone()).collect();
        // Los de serie se instalan una sola vez: si el usuario los quita, no vuelven.
        let done: bool = self.store.setting(1, "defaults-installed").ok().flatten().unwrap_or(false);
        let urls: Vec<String> = if done { known } else { addon::DEFAULT_ADDONS.iter().map(|s| s.to_string()).chain(known).collect() };
        self.task(async move {
            futures_util::future::join_all(urls.into_iter().map(|u| { let h = http.clone(); async move { let m = h.manifest(&u).await; (u, m) } })).await
        }, move |a, found| {
            let failed = found.iter().any(|(_, m)| m.is_err());
            for (url, m) in found.iter().filter_map(|(u, m)| Some((u, m.as_ref().ok()?))) { let _ = a.store.save_addon(url, m); }
            if !done && !failed { let _ = a.store.set_setting(1, "defaults-installed", &true); }
            a.reload_addons();
            if a.page() == Page::Home { a.load_home() }
        });
        self.load_home();
    }
    pub fn reload_addons(&self) { if let Ok(v) = self.store.addons() { self.st.borrow_mut().addons = v } }

    fn catalog_title(&self, c: &AddonCatalog, addon: &str) -> String {
        let s = self.ui.global::<Str>();
        let kind = match c.kind.as_str() { "movie" => s.get_movies(), "series" => s.get_series(), k => k.into() };
        let name = match c.name.as_deref().unwrap_or(addon) { "Popular" => s.get_popular().to_string(), "Featured" => s.get_featured().to_string(), n => n.to_string() };
        format!("{name} · {kind}")
    }

    /// Filas del inicio que quiere ver el usuario, en su orden.
    pub fn feeds(&self, st: &State) -> Vec<Feed> { crate::discover::arrange(self.all_feeds(st), |f| &f.id, &st.settings.home_order, &st.settings.home_hidden).0 }
    pub fn all_feeds(&self, st: &State) -> Vec<Feed> {
        let t = self.ui.global::<Str>();
        let (country, language) = settings::region(&st.settings.language);
        let own = |id: &str, title: SharedString, key: String, from| Feed { id: id.into(), title: title.into(), key, from };
        let mut out = vec![
            own("going", t.get_continue_watching(), String::new(), Place::Going), own("news", t.get_new_episodes(), format!("news:{}", st.profile), Place::News),
            own("soon", t.get_soon(), String::new(), Place::Soon), own("foryou", t.get_foryou(), format!("foryou:{}:{country}:{language}", st.profile), Place::ForYou),
        ];
        // Un perfil infantil solo ve lo que tiene calificación para niños.
        if st.settings.platforms || st.kids {
            for p in st.settings.services.iter().filter_map(|c| platforms::position(c)) {
                let (code, name, _) = platforms::PLATFORMS[p];
                if st.kids {
                    for (k, what) in [t.get_series(), t.get_movies()].into_iter().enumerate() {
                        out.push(Feed { id: format!("{code}:{k}"), title: format!("{name} · {what}"), key: format!("kids:{country}:{language}:{code}:{k}"), from: Place::Kids(p, k) });
                    }
                    continue;
                }
                for (k, kind) in platforms::Kind::ALL.iter().enumerate() {
                    let what = match kind { platforms::Kind::Week => t.get_week(), platforms::Kind::New => t.get_new(), platforms::Kind::Series => t.get_series(), platforms::Kind::Movies => t.get_movies() };
                    out.push(Feed { id: format!("{code}:{k}"), title: format!("{name} · {what}"), key: format!("platform:{country}:{language}:{code}:{k}"), from: Place::Platform(p, k) });
                }
            }
        }
        if !st.kids { out.push(own("sagas", t.get_sagas(), format!("sagas:{language}"), Place::Sagas)) }
        for a in st.addons.iter().filter(|a| a.enabled && !st.kids) {
            for c in a.manifest.catalogs.iter().filter(|c| c.is_browsable()) {
                out.push(Feed { id: crate::discover::addon_row(&a.url, &c.kind, &c.id), title: self.catalog_title(c, &a.manifest.name), key: format!("catalog:{}:{}:{}:{}", env!("CARGO_PKG_VERSION"), a.url, c.kind, c.id), from: Place::Addon(a.url.clone(), c.kind.clone(), c.id.clone()) });
            }
        }
        out
    }

    pub fn load_home(self: &Rc<Self>) {
        let (feeds, epoch, region) = {
            let mut st = self.st.borrow_mut();
            st.home_epoch += 1;
            let feeds = self.feeds(&st);
            let progress = self.store.continue_watching(st.profile, 20).unwrap_or_default();
            let mut old: Vec<Option<Row>> = std::mem::take(&mut st.home_slots);
            old.extend(std::mem::take(&mut st.home.rows).into_iter().map(Some));
            // Se reutilizan las filas que ya existen para no recargar sus carátulas.
            let slots = feeds.iter().map(|f| old.iter_mut().find(|r| r.as_ref().is_some_and(|r| r.title == f.title)).and_then(Option::take));
            let slots = slots.collect::<Vec<_>>();
            st.home_slots = feeds.iter().zip(slots).map(|(f, old)| if matches!(f.from, Place::Going) { Some(Row::new(&f.title, progress.iter().map(from_progress).map(|c| self.rated(c)).collect())) } else { old }).collect();
            (feeds, st.home_epoch, settings::region(&st.settings.language))
        };
        self.write_widget();
        let global = self.ui.global::<Catalog>();
        global.set_loading(!feeds.is_empty() || self.st.borrow().addons.is_empty());
        let mut pending = 0;
        // Una sola petición trae las cuatro filas de cada plataforma.
        let mut stale: Vec<Vec<(usize, Feed)>> = platforms::PLATFORMS.iter().map(|_| vec![]).collect();
        for (slot, f) in feeds.into_iter().enumerate() {
            match f.from { Place::Going => continue, Place::Soon => { self.load_soon(slot, epoch, f.title); continue } _ => {} }
            let stored = self.store.cached(&f.key).ok().flatten();
            let fresh = stored.as_ref().is_some_and(|(_, age)| *age < CATALOG_AGE);
            if matches!(f.from, Place::Sagas) { self.load_sagas(slot, epoch, f); continue }
            if matches!(f.from, Place::ForYou) { self.load_foryou(slot, epoch, f, stored, fresh); continue }
            if self.st.borrow().home_slots[slot].is_none() && let Some((body, _)) = &stored && let Ok(m) = serde_json::from_str::<Vec<Meta>>(body) { self.fill_home(slot, &m, &f) }
            if let Place::News = f.from { self.load_news(slot, epoch, f, stored.filter(|_| fresh)); continue }
            if fresh { continue }
            if let Place::Kids(p, k) = f.from { pending += 1; self.load_kids(slot, epoch, f, p, k); continue }
            let Place::Addon(url, kind, id) = &f.from else { if let Place::Platform(p, _) = f.from { stale[p].push((slot, f)) } continue };
            pending += 1;
            let (http, store) = (self.addon.clone(), self.store.clone());
            let (url, kind, id, key) = (url.clone(), kind.clone(), id.clone(), f.key.clone());
            self.task(async move {
                let m = http.catalog(&url, &kind, &id, &[]).await?;
                if !m.is_empty() { store.save_cache(&key, &serde_json::to_string(&m)?)?; }
                Ok::<_, Error>(m)
            }, move |a, r| {
                if a.st.borrow().home_epoch != epoch { return }
                match r {
                    Ok(m) => { a.fill_home(slot, &m, &f); a.publish_home() }
                    Err(e) => { note!("catálogo: {e}"); if a.st.borrow().home.rows.is_empty() { a.say(a.ui.global::<Str>().get_offline()) } }
                }
                a.ui.global::<Catalog>().set_loading(false);
            });
        }
        for (p, wanted) in stale.into_iter().enumerate().filter(|(_, w)| !w.is_empty()) {
            pending += 1;
            let (http, store, region) = (self.http.clone(), self.store.clone(), region.clone());
            self.task(async move {
                let rows = platforms::fetch(&http, platforms::PLATFORMS[p].0, &region.0, region.1).await?;
                let mut out = Vec::new();
                for (slot, f) in wanted {
                    let Place::Platform(_, k) = f.from else { continue };
                    store.save_cache(&f.key, &serde_json::to_string(&rows[k])?)?;
                    out.push((slot, rows[k].clone(), f));
                }
                Ok::<_, Error>(out)
            }, move |a, r| {
                if a.st.borrow().home_epoch != epoch { return }
                match r {
                    Ok(v) => { for (slot, m, f) in &v { a.fill_home(*slot, m, f) } a.publish_home() }
                    Err(e) => note!("plataforma: {e}"),
                }
                a.ui.global::<Catalog>().set_loading(false);
            });
        }
        self.publish_home();
        if pending == 0 && !self.st.borrow().addons.is_empty() { global.set_loading(false) }
    }
    fn load_kids(self: &Rc<Self>, slot: usize, epoch: u64, f: Feed, p: usize, k: usize) {
        let (http, store, region) = (self.http.clone(), self.store.clone(), settings::region(&self.st.borrow().settings.language));
        let filter = platforms::Filter { codes: vec![platforms::PLATFORMS[p].0.into()], series: Some(k == 0), kids: true, ..Default::default() };
        let key = f.key.clone();
        self.task(async move {
            let m = platforms::browse(&http, &filter, &region.0, region.1, None).await?.0;
            store.save_cache(&key, &serde_json::to_string(&m)?)?;
            Ok::<_, Error>(m)
        }, move |a, r| {
            if a.st.borrow().home_epoch != epoch { return }
            match r { Ok(m) => { a.fill_home(slot, &m, &f); a.publish_home() } Err(e) => note!("infantil: {e}") }
            a.ui.global::<Catalog>().set_loading(false);
        });
    }
    /// Episodios de las últimas tres semanas que el perfil aún no ha visto, de las series que sigue.
    fn load_news(self: &Rc<Self>, slot: usize, epoch: u64, f: Feed, stored: Option<(String, i64)>) {
        let profile = self.st.borrow().profile;
        let followed = self.store.followed(profile).unwrap_or_default();
        if followed.is_empty() { return }
        if let Some(v) = stored.and_then(|(b, _)| serde_json::from_str::<Vec<Aired>>(&b).ok()) { self.fill_news(slot, profile, &followed, &v, &f.title); return }
        let (http, store) = (self.http.clone(), self.store.clone());
        let ids: Vec<String> = followed.iter().map(|i| i.id.clone()).collect();
        self.task(async move {
            let v = news::fetch(&http, &ids).await?;
            store.save_cache(&f.key, &serde_json::to_string(&v)?)?;
            Ok::<_, Error>((v, f))
        }, move |a, r| {
            if a.st.borrow().home_epoch != epoch { return }
            match r { Ok((v, f)) => { a.fill_news(slot, profile, &followed, &v, &f.title); a.publish_home() } Err(e) => note!("novedades: {e}") }
        });
    }
    fn fill_news(&self, slot: usize, profile: i64, followed: &[LibraryItem], aired: &[Aired], title: &str) {
        let new = news::recent(&self.store, profile, aired);
        let cards: Vec<Card> = new.iter().filter_map(|e| {
            // El título guardado está en el idioma del usuario.
            let own = followed.iter().find(|i| i.id == e.series)?;
            Some(Card { id: e.series.clone(), kind: "series".into(), name: own.name.clone(), label: Some(format!("{}×{:02} · {}", e.season, e.episode, own.name)), poster: own.poster.clone().or(e.poster.clone()), ..Default::default() })
        }).collect();
        if !self.st.borrow().locked {
            let fresh = news::untold(&self.store, profile, &new);
            let names: Vec<&str> = cards.iter().filter(|c| fresh.iter().any(|e| e.series == c.id)).map(|c| c.name.as_str()).collect();
            if !names.is_empty() { self.say(format!("{}: {}", title, names.join(", ")).into()) }
        }
        if let Some(s) = self.st.borrow_mut().home_slots.get_mut(slot) { *s = Some(Row::new(title, cards)) }
    }
    fn fill_home(&self, slot: usize, metas: &[Meta], f: &Feed) {
        let local = matches!(f.from, Place::Platform(..) | Place::Kids(..));
        let mut row = Row::new(&f.title, metas.iter().map(|m| self.rated(Card { local, ..from_meta(m) })).collect());
        row.more = true;
        if let Some(s) = self.st.borrow_mut().home_slots.get_mut(slot) { *s = Some(row) }
    }
    pub fn publish_home(self: &Rc<Self>) {
        let g = self.ui.global::<Catalog>();
        let at = (g.get_home_row(), g.get_home_col());
        // Fila que hay arriba del todo, si la cabecera ya no se ve.
        let top = self.views.borrow().get(&(Page::Home as i32)).filter(|_| self.touch() && g.get_home_pos() < -g.get_home_rail()).map(|v| v.0.max(0) as usize);
        let seen: Option<(String, usize)>;
        let moved = {
            let mut st = self.st.borrow_mut();
            let current = st.home.rows.get(at.0 as usize).map(|r| r.title.clone());
            let old = std::mem::take(&mut st.home_order);
            seen = top.and_then(|t| old.get(t).cloned().map(|n| (n, t)));
            // Las filas pasan a la estantería en orden; los huecos siguen esperando su catálogo.
            let ready: Vec<Row> = st.home_slots.iter_mut().filter_map(|s| s.take_if(|r| !r.cards.is_empty())).collect();
            let old = std::mem::take(&mut st.home.rows);
            let mut all: Vec<Row> = old.into_iter().filter(|o| !ready.iter().any(|r| r.title == o.title)).collect();
            all.extend(ready);
            let order: Vec<String> = self.feeds(&st).into_iter().map(|f| f.title).collect();
            all.retain(|r| order.contains(&r.title));
            all.sort_by_key(|r| order.iter().position(|t| *t == r.title));
            st.home.set(all);
            st.home_order = st.home.rows.iter().map(|r| r.title.clone()).collect();
            // Si llegan filas por encima, la selección se queda en la que estaba el usuario.
            let last = st.home.rows.len().saturating_sub(1);
            if at == (0, 0) { 0 } else { current.and_then(|c| st.home.rows.iter().position(|r| r.title == c)).unwrap_or((at.0 as usize).min(last)) }
        };
        if moved as i32 != at.0 { g.set_home_row(moved as i32) }
        // Con el dedo, lo que se está viendo no se mueve aunque lleguen filas por encima.
        if let Some((title, was)) = seen && let Some(now) = self.st.borrow().home.rows.iter().position(|r| r.title == title) && now != was {
            g.set_home_pos(g.get_home_pos() - (now as f32 - was as f32) * g.get_home_rail());
        }
        self.refresh_posters(Page::Home);
    }
    pub fn refresh_posters(self: &Rc<Self>, page: Page) {
        if self.touch() {
            let Some((top, rows, across)) = self.views.borrow().get(&(page as i32)).copied() else { return };
            if page == Page::Home { self.load_hero() }
            // Varios catálogos pueden faltar a la vez: se piden hasta la última fila a la vista.
            if page == Page::Browse { self.browse_seen(top + rows) }
            let missing = Self::shelf(&mut self.st.borrow_mut(), page).map(|s| s.look_near(top.max(0) as usize, across.max(1) as usize, rows.max(1) as usize)).unwrap_or_default();
            return self.fetch_posters(page, missing);
        }
        let c = self.ui.global::<Catalog>();
        let (row, col) = if page == Page::Home { (c.get_home_row(), c.get_home_col()) } else if page == Page::Browse { (self.ui.global::<Browse>().get_row(), 0) } else { (0, 0) };
        let visible = (self.ui.window().size().width as f32 / self.ui.window().scale_factor() / 182.0) as i32;
        self.load_posters(page, row, (col - 1).max(0), visible.max(4));
    }

    fn shelf(st: &mut State, page: Page) -> Option<&mut Shelf> {
        Some(match page { Page::Home => &mut st.home, Page::Search => &mut st.search, Page::Library => &mut st.library, Page::Browse => &mut st.browse, Page::Calendar => &mut st.calendar, _ => return None })
    }
    fn load_posters(self: &Rc<Self>, page: Page, row: i32, first: i32, visible: i32) {
        if page == Page::Home { self.load_hero() }
        if page == Page::Browse { self.browse_seen(row) }
        let window = self.ui.window();
        let tall = (window.size().height as f32 / window.scale_factor() / 300.0) as usize;
        let missing = Self::shelf(&mut self.st.borrow_mut(), page).map(|s| s.look_at(row.max(0) as usize, first.max(0) as usize, visible.max(1) as usize, tall.max(1))).unwrap_or_default();
        self.fetch_posters(page, missing);
    }
    fn fetch_posters(self: &Rc<Self>, page: Page, missing: Vec<(u64, usize, String)>) {
        let k = self.ui.window().scale_factor().clamp(1.0, 2.0);
        for (token, col, url) in missing {
            let images = self.images.clone();
            self.task(async move { tokio::time::timeout(images::TIMEOUT, images.load(&url, (164.0 * k) as u32, (246.0 * k) as u32)).await },
                move |a, r| if let (Ok(Ok(b)), Some(s)) = (r, Self::shelf(&mut a.st.borrow_mut(), page)) { s.set_image(token, col, Image::from_rgb8(b)) });
        }
    }

    /// Cabecera del inicio: el texto cambia al momento y la imagen cuando la selección se detiene.
    fn load_hero(self: &Rc<Self>) {
        let g = self.ui.global::<Catalog>();
        let pick = (g.get_home_row(), g.get_home_col());
        let Some(card) = self.st.borrow().home.card(pick.0, pick.1).cloned() else { return };
        if g.get_hero_id() == card.id.as_str() { return }
        g.set_hero_id(card.id.as_str().into());
        g.set_hero_text(card.description.as_str().into());
        self.hero.start(TimerMode::SingleShot, Duration::from_millis(240), move || {
            let (Some(a), Some(url)) = (app(), card.background.clone().or(card.poster.clone())) else { return };
            // Lo que viene del historial no trae sinopsis: se pide al addon de fichas.
            if card.description.is_empty() {
                let source = a.st.borrow().addons.iter().find(|x| x.enabled && x.manifest.provides("meta", &card.kind, &card.id)).map(|x| x.url.clone());
                if let Some(source) = source {
                    let (http, kind, id) = (a.addon.clone(), card.kind.clone(), card.id.clone());
                    a.task(async move { http.meta(&source, &kind, &id).await }, move |a, r| {
                        let g = a.ui.global::<Catalog>();
                        if let Ok(m) = r && g.get_hero_id() == m.id.as_str() { g.set_hero_text(m.description.unwrap_or_default().into()) }
                    });
                }
            }
            let (images, id) = (a.images.clone(), card.id.clone());
            a.task(async move { images.load(&url, 1280, 720).await }, move |a, r| {
                let g = a.ui.global::<Catalog>();
                if let Ok(b) = r && g.get_hero_id() == id.as_str() { g.set_hero(Image::from_rgb8(b)); g.set_hero_shown(id.as_str().into()) }
            });
        });
    }

    pub fn images(&self) -> Arc<Images> { self.images.clone() }
    pub fn find(self: &Rc<Self>, q: SharedString) {
        let epoch = { let mut st = self.st.borrow_mut(); st.search_epoch += 1; st.search_epoch };
        let g = self.ui.global::<Catalog>();
        g.set_query(q.clone());
        let q = q.trim().to_string();
        if q.chars().count() < 2 { self.st.borrow_mut().search.set(vec![]); g.set_loading(false); return }
        g.set_loading(true);
        // Espera a que se deje de escribir.
        self.typing.start(TimerMode::SingleShot, Duration::from_millis(280), move || {
            let Some(a) = app() else { return };
            a.search_more(epoch, &q);
            if a.st.borrow().kids {
                let (http, region) = (a.http.clone(), settings::region(&a.st.borrow().settings.language));
                let filter = platforms::Filter { query: Some(q.clone()), kids: true, ..Default::default() };
                a.task(async move { platforms::browse(&http, &filter, &region.0, region.1, None).await.map(|r| r.0).unwrap_or_default() }, move |a, m| {
                    if a.st.borrow().search_epoch != epoch { return }
                    let t = a.ui.global::<Str>();
                    let rows = [("movie", t.get_movies()), ("series", t.get_series())].map(|(k, name)| Row::new(&name, m.iter().filter(|m| m.kind == k).map(|m| Card { local: true, ..from_meta(m) }).collect()));
                    a.place_search(epoch, 2, rows.into());
                    a.ui.global::<Catalog>().set_loading(false);
                });
                return;
            }
            let wanted: Vec<(String, String, AddonCatalog)> = a.st.borrow().addons.iter().filter(|x| x.enabled)
                .flat_map(|x| x.manifest.catalogs.iter().filter(|c| c.supports("search")).map(|c| (x.url.clone(), a.catalog_title(c, &x.manifest.name), c.clone()))).collect();
            let http = a.addon.clone();
            let q = q.clone();
            a.task(async move {
                futures_util::future::join_all(wanted.into_iter().map(|(u, t, c)| { let (h, q) = (http.clone(), q.clone());
                    async move { (t, h.catalog(&u, &c.kind, &c.id, &[("search", &q)]).await.unwrap_or_default()) } })).await
            }, move |a, found| {
                if a.st.borrow().search_epoch != epoch { return }
                // El mismo título puede llegar por varios catálogos.
                let mut seen = std::collections::HashSet::new();
                let rows = found.into_iter().map(|(t, m)| Row::new(&t, m.iter().filter(|m| seen.insert(m.id.clone())).map(from_meta).collect())).collect();
                a.place_search(epoch, 2, rows);
                a.ui.global::<Catalog>().set_loading(false);
            });
        });
    }

    /// Con la nota de la última vez que se abrió su ficha.
    pub fn rated(&self, mut c: Card) -> Card { if c.rating.is_empty() { c.rating = self.store.rating(&c.id) } c }
    pub fn load_library(self: &Rc<Self>) {
        let s = self.ui.global::<Str>();
        {
            let mut st = self.st.borrow_mut();
            let saved = self.store.library(st.profile).unwrap_or_default();
            let card = |i: &LibraryItem, list| self.rated(Card { id: i.id.clone(), kind: i.kind.clone(), name: i.name.clone(), poster: i.poster.clone(), list, ..Default::default() });
            let of = |series: bool| saved.iter().filter(|i| (i.kind == "series") == series).map(|i| card(i, None)).collect::<Vec<_>>();
            let going = self.store.continue_watching(st.profile, 40).unwrap_or_default();
            let history = self.store.history(st.profile, 200).unwrap_or_default();
            let mut rows = vec![Row::new(&s.get_continue_watching(), going.iter().map(from_progress).map(|c| self.rated(c)).collect())];
            for l in self.store.lists(st.profile, "").unwrap_or_default() {
                rows.push(Row::new(&l.name, self.store.list_items(st.profile, l.id).unwrap_or_default().iter().map(|i| card(i, Some(l.id))).collect()));
            }
            rows.extend([
                Row::new(&s.get_movies(), of(false)), Row::new(&s.get_series(), of(true)),
                Row::new(&s.get_history(), history.iter().map(from_progress).map(|c| self.rated(c)).collect()),
            ]);
            st.library.set(rows);
        }
        self.refresh_posters(Page::Library);
    }
    /// Suprimir en la biblioteca: quita lo guardado, de su lista si está en una, o su progreso si es "Seguir viendo" o "Historial".
    fn remove_card(self: &Rc<Self>, row: i32, col: i32) {
        let (profile, card) = { let st = self.st.borrow(); (st.profile, st.library.card(row, col).cloned()) };
        let Some(c) = card else { return };
        if c.video.is_some() { let _ = self.store.forget_progress(profile, &c.id); }
        else {
            let item = LibraryItem { id: c.id, kind: c.kind, name: c.name, poster: c.poster };
            let _ = match c.list { Some(l) => self.store.toggle_list(profile, l, &item), None => self.store.toggle_library(profile, &item).map(drop) };
        }
        self.load_library();
    }

    // ---- Listas ----
    /// Abre el panel de listas: para guardar la obra abierta, o para administrarlas.
    fn open_lists(&self, manage: bool) {
        let g = self.ui.global::<Lists>();
        g.set_manage(manage);
        self.show_lists();
        g.set_open(true);
    }
    fn current_item(&self) -> Option<LibraryItem> {
        let st = self.st.borrow();
        st.open.as_ref().map(|o| &o.meta).map(|m| LibraryItem { id: m.id.clone(), kind: m.kind.clone(), name: m.name.clone(), poster: m.poster.clone() })
    }
    fn show_lists(&self) {
        let g = self.ui.global::<Lists>();
        let profile = self.st.borrow().profile;
        let item = if g.get_manage() { None } else { self.current_item() };
        let id = item.as_ref().map_or("", |i| &i.id);
        let mut rows = Vec::new();
        if item.is_some() {
            let count = self.store.library(profile).map_or(0, |l| l.len());
            rows.push(ListRow { id: 0, name: self.ui.global::<Str>().get_library(), count: count as i32, has: self.store.in_library(profile, id).unwrap_or(false) });
        }
        rows.extend(self.store.lists(profile, id).unwrap_or_default().into_iter().map(|l| ListRow { id: l.id as i32, name: l.name.into(), count: l.count as i32, has: l.has }));
        g.set_rows(model(rows));
    }
    /// Tras cualquier cambio: el panel y lo que hay debajo.
    fn lists_changed(self: &Rc<Self>) {
        self.show_lists();
        match self.page() { Page::Library => self.load_library(), Page::Details => self.show_detail(), _ => {} }
    }
    fn toggle_list(self: &Rc<Self>, id: i32) {
        let Some(item) = self.current_item() else { return };
        let profile = self.st.borrow().profile;
        let r = if id == 0 { self.store.toggle_library(profile, &item).map(drop) } else { self.store.toggle_list(profile, id.into(), &item) };
        if let Err(e) = r { self.say(e.to_string().into()) }
        self.lists_changed();
    }
    fn create_list(self: &Rc<Self>, name: &str) {
        let name: String = name.trim().chars().take(40).collect();
        if name.is_empty() { return }
        let profile = self.st.borrow().profile;
        match self.store.add_list(profile, &name) {
            // Creada desde una ficha, la obra entra directamente.
            Ok(id) => if !self.ui.global::<Lists>().get_manage() && let Some(i) = self.current_item() { let _ = self.store.toggle_list(profile, id, &i); },
            Err(e) => self.say(e.to_string().into()),
        }
        self.lists_changed();
    }
    fn rename_list(self: &Rc<Self>, id: i32, name: &str) {
        let name: String = name.trim().chars().take(40).collect();
        if !name.is_empty() { let _ = self.store.rename_list(self.st.borrow().profile, id.into(), &name); }
        self.lists_changed();
    }
    fn remove_list(self: &Rc<Self>, id: i32) {
        let _ = self.store.remove_list(self.st.borrow().profile, id.into());
        self.lists_changed();
    }

    // ---- Ficha ----
    fn open_card(self: &Rc<Self>, page: Page, row: i32, col: i32) {
        let Some(c) = Self::shelf(&mut self.st.borrow_mut(), page).and_then(|s| s.card(row, col).cloned()) else { return };
        self.open_item(c);
    }
    pub fn open_item(self: &Rc<Self>, c: Card) {
        if c.kind == crate::sagas::KIND { self.open_saga(&c.id); return }
        if c.local {
            // Lo guardado antes con la carátula o el título en inglés se pone al día.
            let profile = self.st.borrow().profile;
            let _ = self.store.update_item(profile, &LibraryItem { id: c.id.clone(), kind: c.kind.clone(), name: c.name.clone(), poster: c.poster.clone() });
        }
        let epoch = {
            let mut st = self.st.borrow_mut();
            st.detail_epoch += 1;
            st.resume_at = None;
            st.open = Some(Open { meta: Meta { id: c.id.clone(), kind: c.kind.clone(), name: c.name.clone(), poster: c.poster, background: c.background, description: Some(c.description.clone()).filter(|d| !d.is_empty()), release_info: Some(c.year).filter(|y| !y.is_empty()), imdb_rating: Some(c.rating).filter(|r| !r.is_empty()), ..Default::default() }, ..Default::default() });
            st.detail_epoch
        };
        let d = self.ui.global::<Details>();
        d.set_loading(true);
        d.set_item(Detail::default());
        d.set_cast(model(vec![]));
        self.show_detail();
        self.show(Page::Details);

        let urls: Vec<String> = self.st.borrow().addons.iter().filter(|a| a.enabled && a.manifest.provides("meta", &c.kind, &c.id)).map(|a| a.url.clone()).collect();
        let (http, client) = (self.addon.clone(), self.http.clone());
        let tmdb_key = settings::secret("tmdb");
        let language = self.tmdb_language();
        self.task(async move {
            let local = async { match &tmdb_key { Some(k) => tmdb::find(&client, k, &c.id, c.kind == "series", language).await.ok(), None => None } };
            let meta = async { for u in &urls { if let Ok(m) = http.meta(u, &c.kind, &c.id).await { return Some(m) } } None };
            let (meta, local) = futures_util::future::join(meta, local).await;
            let names = crate::extra::names(meta.as_ref().unwrap_or(&Meta::default()), &c.name, local.as_ref());
            let overview = local.as_ref().is_none_or(|l| l.overview.is_empty()) && !(c.local && !c.description.is_empty());
            // Sin TMDB vale el texto de la tarjeta; la sinopsis, solo si viene en el idioma del usuario.
            (meta, local.or(Some(tmdb::Localized { id: String::new(), title: c.name, overview: if c.local { c.description } else { String::new() } })), names, overview)
        }, move |a, (meta, local, names, overview)| {
            if a.st.borrow().detail_epoch != epoch { return }
            {
                let mut st = a.st.borrow_mut();
                let profile = st.profile;
                let Some(o) = &mut st.open else { return };
                if let Some(mut m) = meta {
                    if m.kind.is_empty() { m.kind = o.meta.kind.clone() }
                    // La de la tarjeta es la que el usuario ha visto, a menudo en su idioma.
                    m.poster = o.meta.poster.take().or(m.poster);
                    m.background = m.background.or(o.meta.background.take());
                    m.imdb_rating = m.imdb_rating.or(o.meta.imdb_rating.take());
                    o.meta = m;
                }
                if let Some(l) = local {
                    if !l.title.is_empty() { o.meta.name = l.title }
                    if !l.overview.is_empty() { o.meta.description = Some(l.overview) }
                }
                o.meta.videos.sort_by_key(|v| (v.season.unwrap_or(0) == 0, v.season, v.episode));
                o.season = default_episode(&a.store, profile, &o.meta).and_then(|i| o.meta.videos[i].season).unwrap_or(1);
            }
            a.ui.global::<Details>().set_loading(false);
            a.show_detail();
            a.complete_detail(epoch, names, overview);
            a.play_wish();
            let url = a.st.borrow().open.as_ref().and_then(|o| o.meta.background.clone().or(o.meta.poster.clone()));
            if let Some(url) = url {
                let images = a.images.clone();
                a.task(async move { images.load(&url, 1280, 720).await }, move |a, r| {
                    let Ok(b) = r else { return };
                    if a.st.borrow().detail_epoch != epoch { return }
                    let d = a.ui.global::<Details>();
                    let mut i = d.get_item();
                    i.image = Image::from_rgb8(b);
                    d.set_item(i);
                });
            }
        });
    }
    pub fn tmdb_language(&self) -> &'static str {
        let l = &self.st.borrow().settings.language;
        settings::LANGUAGES.iter().find(|x| x.0 == l).map_or("en-US", |x| x.2)
    }
    pub fn show_detail(&self) {
        let d = self.ui.global::<Details>();
        let s = self.ui.global::<Str>();
        {
            let st = self.st.borrow();
            let Some(o) = &st.open else { return };
            let m = &o.meta;
            let text = |t: &Option<String>| SharedString::from(t.as_deref().unwrap_or(""));
            let next = default_episode(&self.store, st.profile, m);
            let video = next.map_or(m.id.clone(), |i| m.videos[i].id.clone());
            let started = self.store.progress(st.profile, &video).ok().flatten().is_some_and(|p| !p.watched && p.position > 30.0);
            let mut resume = if started { s.get_resume() } else { s.get_play() }.to_string();
            if let Some(v) = next.map(|i| &m.videos[i]) { resume += &format!("  {}×{:02}", v.season.unwrap_or(1), v.episode.unwrap_or(1)) }
            d.set_item(Detail {
                title: m.name.as_str().into(), year: text(&m.release_info), rating: text(&m.imdb_rating), runtime: text(&m.runtime),
                genres: m.genres.iter().take(3).cloned().collect::<Vec<_>>().join(" · ").into(), cast: m.cast.iter().take(6).cloned().collect::<Vec<_>>().join(", ").into(),
                description: text(&m.description), image: d.get_item().image, in_library: self.store.in_library(st.profile, &m.id).unwrap_or(false) || self.store.lists(st.profile, &m.id).is_ok_and(|l| l.iter().any(|l| l.has)),
                series: !m.videos.is_empty() && m.kind != "movie", resume: resume.into(),
            });
            let mut seasons: Vec<i32> = m.videos.iter().map(|v| v.season.unwrap_or(0) as i32).collect();
            seasons.dedup();
            d.set_seasons(model(seasons));
        }
        self.show_episodes();
    }
    fn show_episodes(&self) {
        let mut st = self.st.borrow_mut();
        let profile = st.profile;
        let Some(o) = &mut st.open else { return };
        o.shown = (0..o.meta.videos.len()).filter(|i| o.meta.videos[*i].season.unwrap_or(0) == o.season).collect();
        let rows = o.shown.iter().map(|i| {
            let v = &o.meta.videos[*i];
            let p = self.store.progress(profile, &v.id).ok().flatten();
            let n = v.episode.unwrap_or(*i as u32 + 1);
            Episode {
                id: v.id.as_str().into(), number: n as i32, title: v.title.clone().unwrap_or_else(|| n.to_string()).into(), overview: v.overview.clone().unwrap_or_default().into(),
                date: v.released.as_deref().and_then(|d| d.get(..10)).unwrap_or("").into(), watched: p.as_ref().is_some_and(|p| p.watched),
                progress: p.filter(|p| !p.watched && p.duration > 0.0).map_or(0.0, |p| (p.position / p.duration) as f32),
            }
        }).collect();
        let d = self.ui.global::<Details>();
        d.set_season(o.season as i32);
        d.set_episodes(model(rows));
        drop(st);
        self.show_extras();
    }
    fn play_default(self: &Rc<Self>, auto: bool) {
        let i = self.default_index();
        self.watch(i, auto);
    }
    fn default_index(&self) -> Option<usize> { let st = self.st.borrow(); default_episode(&self.store, st.profile, &st.open.as_ref()?.meta) }
    /// Una película, o el episodio que toca.
    pub fn download_default(self: &Rc<Self>) { let i = self.default_index(); self.open_downloads(i) }
    fn play_episode(self: &Rc<Self>, i: i32) {
        let v = self.st.borrow().open.as_ref().and_then(|o| o.shown.get(i as usize).copied());
        let auto = self.st.borrow().settings.auto_source;
        if v.is_some() { self.watch(v, auto) }
    }

    // ---- Addons y plugins ----
    pub fn show_addons(&self) {
        let st = self.st.borrow();
        let rows = st.addons.iter().map(|a| AddonRow { name: a.manifest.name.as_str().into(), detail: a.manifest.description.clone().unwrap_or_default().replace('\n', " ").into(), enabled: a.enabled, plugin: false })
            .chain(st.plugins.iter().map(|p| AddonRow { name: p.manifest.name.as_str().into(), detail: p.manifest.scrapers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ").into(), enabled: p.enabled, plugin: true }));
        self.ui.global::<Config>().set_addons(model(rows.collect()));
    }
    pub fn save_plugins(&self) { let _ = self.store.set_setting(1, "plugins", &self.st.borrow().plugins); }
    pub fn add_addon(self: &Rc<Self>, url: &str) {
        let c = self.ui.global::<Config>();
        let s = self.ui.global::<Str>();
        let Ok(url) = addon::normalize_url(url) else { self.say(s.get_addon_bad()); return };
        c.set_busy(true);
        let client = self.http.clone();
        let u = url.clone();
        self.task(async move {
            let r = client.get(&u).send().await?;
            if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
            let v: serde_json::Value = serde_json::from_slice(&http::read_limited(r, 4 << 20).await?)?;
            // Un repositorio de plugins se reconoce por su lista de "scrapers".
            if v["scrapers"].is_array() { Ok((None, Some(serde_json::from_value::<plugin::Manifest>(v)?))) } else { Ok((Some(serde_json::from_value::<addon::Manifest>(v)?), None)) }
        }, move |a, r| {
            a.ui.global::<Config>().set_busy(false);
            let s = a.ui.global::<Str>();
            match r {
                Ok((Some(m), _)) => { let _ = a.store.save_addon(&url, &m); a.reload_addons() }
                Ok((_, Some(manifest))) => {
                    { let mut st = a.st.borrow_mut(); st.plugins.retain(|p| p.url != url); st.plugins.push(PluginRepo { url, manifest, enabled: true }) }
                    a.save_plugins();
                }
                _ => { a.say(s.get_addon_bad()); return }
            }
            a.say(s.get_addon_added());
            a.show_addons();
            a.show_market();
        });
    }
    fn toggle_addon(&self, i: usize) {
        {
            let mut st = self.st.borrow_mut();
            let n = st.addons.len();
            if i < n { let a = &mut st.addons[i]; a.enabled = !a.enabled; let _ = self.store.enable_addon(&a.url, a.enabled); }
            else if let Some(p) = st.plugins.get_mut(i - n) { p.enabled = !p.enabled }
        }
        self.save_plugins();
        self.show_addons();
    }
    fn remove_addon(&self, i: usize) {
        {
            let mut st = self.st.borrow_mut();
            let n = st.addons.len();
            if i < n { let a = st.addons.remove(i); let _ = self.store.remove_addon(&a.url); } else if i - n < st.plugins.len() { st.plugins.remove(i - n); }
        }
        self.save_plugins();
        self.show_addons();
    }

    // ---- Perfiles ----
    pub fn show_profiles(&self) {
        let active = self.st.borrow().profile;
        let main = self.ui.global::<Str>().get_main_profile();
        let rows = self.store.profiles().unwrap_or_default().into_iter()
            .map(|p| ProfileRow { name: if p.name.is_empty() { main.clone() } else { p.name.into() }, color: p.color as i32, active: p.id == active, kids: p.kids, limit: self.limit(p.id) as i32, locked: p.locked }).collect();
        self.ui.global::<Config>().set_profiles(model(rows));
    }
    /// Carga los ajustes del perfil activo.
    pub fn load_profile(self: &Rc<Self>) {
        let profile = self.st.borrow().profile;
        let kids = self.store.profiles().is_ok_and(|p| p.iter().any(|p| p.id == profile && p.kids));
        self.ui.global::<Ui>().set_kids(kids);
        {
            let mut st = self.st.borrow_mut();
            st.kids = kids;
            // Nada de lo que veía el perfil anterior pasa a este.
            st.home_epoch += 1;
            st.search_epoch += 1;
            st.home_slots.clear();
            st.home.set(vec![]);
            st.search.set(vec![]);
        }
        self.ui.global::<Catalog>().set_query("".into());
        self.st.borrow_mut().settings = self.store.setting(profile, "settings").ok().flatten().unwrap_or_default();
        self.apply_settings();
        let c = self.ui.global::<Catalog>();
        c.set_home_row(0);
        c.set_home_col(0);
    }

    // ---- Ajustes ----
    pub fn save_settings(&self) { let st = self.st.borrow(); let _ = self.store.set_setting(st.profile, "settings", &st.settings); }
    /// Ajustes cambiados desde otro aparato.
    pub fn reload_settings(&self) {
        let profile = self.st.borrow().profile;
        self.st.borrow_mut().settings = self.store.setting(profile, "settings").ok().flatten().unwrap_or_default();
        self.apply_settings();
    }
    pub fn apply_settings(&self) {
        let s = self.st.borrow().settings.clone();
        // El texto original está en español de España: no necesita traducción.
        let _ = slint::select_bundled_translation(if s.language == "es" { "" } else { &s.language });
        self.ui.global::<Theme>().set_oled(s.oled);
        self.ui.global::<Theme>().set_contrast(s.contrast);
        self.apply_zoom();
        self.ui.global::<Playback>().set_volume(s.volume);
        self.apply_look(&s.look());
        self.apply_night();
        for (k, v) in [("volume", s.volume.to_string()), ("sub-border-style", if s.subtitle_box { "opaque-box" } else { "outline-and-shadow" }.into()), ("sub-back-color", if s.subtitle_box { "#B0000000" } else { "#00000000" }.into())] {
            if let Err(e) = self.player.set(k, &v) { note!("{k}: {e}") }
        }
    }
    pub fn apply_look(&self, l: &settings::Look) {
        let of = |all: &[(&str, &str); 4], code: &str| all.iter().find(|f| f.0 == code).unwrap_or(&all[0]).1.to_string();
        self.sub_place.set(l.place);
        for (k, v) in [("sub-scale", format!("{:.2}", l.scale as f32 / 100.0)), ("sub-color", l.color.clone()), ("sub-font", of(&settings::FONTS, &l.font)), ("sub-outline-size", of(&settings::BORDERS, &l.border)), ("sub-pos", l.place.to_string())] {
            // Así se llamaba antes de mpv 0.39, que es lo que traen muchos Linux.
            if k == "sub-outline-size" && self.player.set("sub-border-size", &v).is_ok() { continue }
            if let Err(e) = self.player.set(k, &v) { note!("{k}: {e}") }
        }
    }
    /// En Android lo hace el sistema: su mpv no trae filtros de sonido.
    pub fn apply_night(&self) {
        let on = self.st.borrow().settings.night;
        if cfg!(target_os = "android") { crate::device::night(on); return }
        // Realza la voz, junta lo flojo con lo fuerte y pone un techo.
        let filter = "lavfi=[equalizer=f=2600:t=q:w=0.9:g=3,acompressor=threshold=0.05:ratio=6:attack=10:release=300:makeup=4:knee=6,alimiter=limit=0.7:level=0]";
        if let Err(e) = self.player.set("af", if on { filter } else { "" }) { note!("modo noche: {e}") }
    }
    /// Agranda toda la interfaz. La escala de la pantalla puede cambiar al moverla de monitor: se vuelve a mirar en cada dibujo.
    pub fn apply_zoom(&self) {
        let w = self.ui.window();
        let (applied, base) = self.zoom.get();
        let now = w.scale_factor();
        let base = if (now - applied * base).abs() < 0.001 { base } else { now };
        let zoom = self.st.borrow().settings.zoom.clamp(100, *settings::zooms().last().unwrap_or(&100)) as f32 / 100.0;
        self.ui.global::<Ui>().set_zoom(zoom);
        let zoom = zoom * self.tv_fit(base);
        self.zoom.set((zoom, base));
        if (now - base * zoom).abs() < 0.001 { return }
        let size = w.size();
        w.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: base * zoom });
        w.dispatch_event(slint::platform::WindowEvent::Resized { size: size.to_logical(base * zoom) });
    }
    /// Las teles dicen medir 540 puntos de alto, y las pantallas de escritorio están pensadas para más.
    fn tv_fit(&self, base: f32) -> f32 {
        let tall = self.ui.window().size().height as f32 / base;
        if cfg!(target_os = "android") && !crate::device::touch() && tall > 100.0 { (tall / TV_TALL).min(1.0) } else { 1.0 }
    }
    /// Falso si el sistema ha cambiado la escala por su cuenta, o el tamaño en una tele.
    pub fn zoom_held(&self) -> bool {
        let ((z, b), user) = (self.zoom.get(), self.ui.global::<Ui>().get_zoom());
        (self.ui.window().scale_factor() - z * b).abs() < 0.001 && (z - user * self.tv_fit(b)).abs() < 0.001
    }
    pub fn lang_name(&self, l: Lang) -> SharedString {
        let s = self.ui.global::<Str>();
        match l {
            Lang::Castellano => s.get_castellano(), Lang::Latino => s.get_latino(), Lang::EspanolSinConfirmar => s.get_spanish_unknown(), Lang::English => s.get_english(),
            Lang::Portuguese => s.get_portuguese(), Lang::Brazilian => s.get_brazilian(), Lang::French => s.get_french(), Lang::Italian => s.get_italian(),
            Lang::German => s.get_german(), Lang::Japanese => s.get_japanese(), l => l.name().into(),
        }
    }
    pub fn resolution_name(r: lumbra_core::release::Resolution) -> &'static str {
        use lumbra_core::release::Resolution::*;
        match r { Unknown => "—", Sd => "SD", P720 => "720p", P1080 => "1080p", P1440 => "1440p", P2160 => "4K" }
    }
    pub fn color_name(&self, c: &str) -> SharedString {
        let t = self.ui.global::<Str>();
        match settings::COLORS.iter().position(|x| *x == c) { Some(1) => t.get_yellow(), Some(2) => t.get_blue(), Some(3) => t.get_grey(), _ => t.get_white() }
    }
    pub fn font_name(&self, code: &str) -> SharedString {
        let t = self.ui.global::<Str>();
        match code { "serif" => t.get_font_serif(), "mono" => t.get_font_mono(), "hand" => t.get_font_hand(), _ => t.get_font_normal() }
    }
    pub fn border_name(&self, code: &str) -> SharedString {
        let t = self.ui.global::<Str>();
        match code { "thin" => t.get_border_thin(), "thick" => t.get_border_thick(), "none" => t.get_border_none(), _ => t.get_font_normal() }
    }
    pub fn show_settings(&self) {
        self.show_user();
        let t = self.ui.global::<Str>();
        let s = self.st.borrow().settings.clone();
        let yes = |b: bool| if b { t.get_yes() } else { t.get_no() };
        let lang = |l: Option<Lang>, none: SharedString| l.map_or(none, |l| self.lang_name(l));
        let mut keys = Vec::new();
        let mut rows = Vec::new();
        let mut add = |k: Key, label: SharedString, help: SharedString, value: SharedString, kind: i32| {
            // Dependen de programas o ventanas que en Android no existen.
            // El motor de voz es de Windows, y sin instalador no hay quien avise con Lumbra cerrada.
            if !cfg!(any(windows, target_os = "android")) && matches!(k, Key::Voice | Key::Notices) { return }
            if cfg!(target_os = "android") && matches!(k, Key::Folder | Key::Voice | Key::External | Key::Backup | Key::Restore) { return }
            keys.push(k);
            rows.push(SettingRow { label, help, value, kind, secret: matches!(k, Key::Debrid(_) | Key::Tmdb | Key::Deepl | Key::TraktSecret) });
        };
        let no = SharedString::default;
        let (confirm, newer, code, progress, profile) = { let st = self.st.borrow(); (st.confirm, st.update.as_ref().map(|u| u.version.clone()), st.trakt_code.clone(), st.voice_progress, st.profile) };
        let ask = |k: Key, v: SharedString| if confirm == Some(k) { t.get_sure() } else { v };
        let state = |n: &str| if settings::secret(n).is_some() { t.get_saved() } else { t.get_not_set() };
        add(Key::Group, t.get_group_general(), no(), no(), 2);
        add(Key::Language, t.get_set_language(), no(), settings::LANGUAGES.iter().find(|l| l.0 == s.language).map_or("", |l| l.1).into(), 0);
        add(Key::Oled, t.get_set_oled(), no(), yes(s.oled), 0);
        add(Key::Zoom, t.get_set_zoom(), no(), format!("{} %", s.zoom).into(), 0);
        add(Key::Contrast, t.get_set_contrast(), no(), yes(s.contrast), 0);
        add(Key::Rows, t.get_set_rows(), t.get_set_rows_help(), no(), 3);
        add(Key::Platforms, t.get_set_platforms(), t.get_set_platforms_help(), yes(s.platforms), 0);
        add(Key::Services, t.get_set_services(), no(), s.services.len().to_string().into(), 3);
        add(Key::Update, t.get_set_update(), no(), newer.map_or(env!("CARGO_PKG_VERSION").into(), |v| format!("{} → {v}", env!("CARGO_PKG_VERSION")).into()), 3);
        add(Key::Notices, t.get_set_notices(), t.get_set_notices_help(), yes(crate::notices::enabled(&self.store)), 0);
        add(Key::Folder, t.get_set_folder(), self.download_folder().into(), no(), 3);
        if cfg!(target_os = "android") { add(Key::Wifi, t.get_set_wifi(), no(), yes(self.device_flag(crate::offline::WIFI)), 0) }
        add(Key::Clean, t.get_set_clean(), t.get_set_clean_help(), yes(self.device_flag(crate::offline::CLEAN)), 0);
        add(Key::Guide, t.get_set_guide(), no(), no(), 3);
        add(Key::Report, t.get_set_report(), t.get_set_report_help(), no(), 3);
        if settings::DONATE.is_some() { add(Key::Donate, t.get_donate(), t.get_donate_help(), no(), 3) }
        if crate::cloud::server().is_some() {
            add(Key::Room, t.get_room(), t.get_room_help(), no(), 3);
            add(Key::Group, t.get_group_account(), no(), no(), 2);
            if self.has_account() {
                add(Key::Account, t.get_set_sync(), self.store.account().email.into(), self.account_status(), 3);
                add(Key::Password, t.get_set_password(), no(), no(), 3);
                add(Key::Logout, t.get_set_logout(), t.get_set_logout_help(), ask(Key::Logout, no()), 3);
                add(Key::Delete, t.get_set_delete(), t.get_set_delete_help(), no(), 3);
            } else { add(Key::Account, t.get_set_account(), t.get_set_account_help(), no(), 3) }
        }
        add(Key::Group, t.get_group_sources(), no(), no(), 2);
        add(Key::AutoSource, t.get_set_auto(), t.get_set_auto_help(), yes(s.auto_source), 0);
        add(Key::Audio, t.get_set_audio(), no(), lang(s.audio, t.get_any()), 0);
        add(Key::Audio2, t.get_set_audio2(), no(), lang(s.audio2, t.get_none()), 0);
        add(Key::Only, t.get_set_only(), t.get_set_only_help(), yes(s.sources.only_preferred), 0);
        add(Key::MaxResolution, t.get_set_max(), no(), Self::resolution_name(s.sources.max_resolution).into(), 0);
        add(Key::MaxSize, t.get_set_size(), no(), s.sources.max_size.map_or(t.get_any(), |b| format!("{} GB", b >> 30).into()), 0);
        add(Key::Cached, t.get_set_cached(), no(), yes(s.sources.only_cached), 0);
        add(Key::Cam, t.get_set_cam(), no(), yes(s.sources.allow_cam), 0);
        // Solo le sirve a quien ve cosas en español.
        let spanish = [s.audio, s.audio2].iter().any(|l| matches!(l, Some(Lang::Castellano | Lang::Latino)));
        if spanish || progress.is_some() { add(Key::Voice, t.get_set_voice(), t.get_set_voice_help(), ask(Key::Voice, progress.map_or(if voice::installed(&crate::account::voice_dir()) { t.get_installed() } else { t.get_no() }, |p| format!("{p} %").into())), 3) }
        add(Key::Group, t.get_group_player(), no(), no(), 2);
        add(Key::Subtitles, t.get_set_subs(), t.get_set_subs_help(), lang(s.subtitles, t.get_none()), 0);
        add(Key::Subtitles2, t.get_set_subs2(), t.get_set_subs2_help(), lang(s.subtitles2, t.get_none()), 0);
        add(Key::SubtitleSize, t.get_set_sub_size(), no(), format!("{} %", s.subtitle_scale).into(), 0);
        add(Key::SubtitleBox, t.get_set_sub_box(), no(), yes(s.subtitle_box), 0);
        add(Key::SubtitleColor, t.get_set_sub_color(), no(), self.color_name(&s.subtitle_color), 0);
        add(Key::SubtitleFont, t.get_sub_font(), no(), self.font_name(&s.subtitle_font), 0);
        add(Key::SubtitleBorder, t.get_sub_border(), no(), self.border_name(&s.subtitle_border), 0);
        add(Key::SubtitlePlace, t.get_sub_place(), no(), format!("{} %", 100 - s.subtitle_place).into(), 0);
        add(Key::Night, t.get_night(), t.get_night_help(), yes(s.night), 0);
        if cfg!(any(windows, target_os = "android")) { add(Key::Rate, t.get_set_rate(), if cfg!(target_os = "android") { t.get_set_rate_help() } else { t.get_set_rate_full() }, yes(s.match_rate), 0) }
        add(Key::Skip, t.get_set_skip(), t.get_set_skip_help(), match s.skip { settings::Skip::Off => t.get_no(), settings::Skip::Ask => t.get_skip_ask(), settings::Skip::Auto => t.get_skip_auto() }, 0);
        add(Key::AutoNext, t.get_set_next(), no(), yes(s.auto_next), 0);
        add(Key::External, t.get_set_external(), t.get_set_external_help(), if s.external_player.is_empty() { t.get_no() } else { s.external_player.as_str().into() }, 1);
        add(Key::Group, t.get_group_debrid(), no(), no(), 2);
        for d in Service::ALL { add(Key::Debrid(d), d.name().into(), t.get_set_key_help(), state(settings::secret_name(d)), 1) }
        add(Key::Group, t.get_group_other(), no(), no(), 2);
        add(Key::Tmdb, t.get_set_tmdb(), t.get_set_tmdb_help(), state("tmdb"), 1);
        add(Key::Deepl, t.get_set_deepl(), t.get_set_deepl_help(), state("deepl"), 1);
        add(Key::Import, t.get_set_import(), t.get_set_import_help(), no(), 3);
        add(Key::Group, "Trakt".into(), no(), no(), 2);
        add(Key::TraktId, t.get_set_trakt_id(), t.get_set_trakt_help(), state("trakt-id"), 1);
        add(Key::TraktSecret, t.get_set_trakt_secret(), no(), state("trakt-secret"), 1);
        add(Key::Trakt, t.get_set_trakt(), t.get_set_trakt_use(), ask(Key::Trakt, code.map_or(if settings::secret(&crate::account::token_name(profile)).is_some() { t.get_connected() } else { t.get_connect() }, Into::into)), 3);
        add(Key::Group, t.get_group_devices(), no(), no(), 2);
        if !self.touch() {
            add(Key::Obey, t.get_set_obey(), t.get_set_obey_help(), no(), 3);
            let n = self.remotes();
            if n > 0 { add(Key::Disown, t.get_set_disown(), no(), ask(Key::Disown, n.to_string().into()), 3) }
        }
        add(Key::Command, t.get_set_command(), t.get_set_command_help(), no(), 3);
        add(Key::Group, t.get_group_backup(), no(), no(), 2);
        add(Key::Give, t.get_set_give(), t.get_set_give_help(), no(), 3);
        add(Key::Take, t.get_set_take(), t.get_set_take_help(), no(), 3);
        add(Key::Backup, t.get_set_backup(), t.get_set_backup_help(), no(), 3);
        add(Key::Restore, t.get_set_restore(), t.get_set_restore_help(), ask(Key::Restore, no()), 3);
        self.st.borrow_mut().keys = keys;
        self.ui.global::<Config>().set_settings(model(rows));
    }
    /// Nombre del valor de un ajuste de varias opciones.
    fn setting_value(&self, k: Key, s: &Settings) -> SharedString {
        let t = self.ui.global::<Str>();
        let lang = |l: Option<Lang>, none: SharedString| l.map_or(none, |l| self.lang_name(l));
        match k {
            Key::Language => settings::LANGUAGES.iter().find(|l| l.0 == s.language).map_or("", |l| l.1).into(),
            Key::Audio => lang(s.audio, t.get_any()),
            Key::Audio2 => lang(s.audio2, t.get_none()),
            Key::Subtitles => lang(s.subtitles, t.get_none()),
            Key::Subtitles2 => lang(s.subtitles2, t.get_none()),
            Key::MaxResolution => Self::resolution_name(s.sources.max_resolution).into(),
            Key::MaxSize => s.sources.max_size.map_or(t.get_any(), |b| format!("{} GB", b >> 30).into()),
            Key::SubtitleSize => format!("{} %", s.subtitle_scale).into(),
            Key::Zoom => format!("{} %", s.zoom).into(),
            Key::SubtitleColor => self.color_name(&s.subtitle_color),
            Key::SubtitleFont => self.font_name(&s.subtitle_font),
            Key::SubtitleBorder => self.border_name(&s.subtitle_border),
            Key::SubtitlePlace => format!("{} %", 100 - s.subtitle_place).into(),
            Key::Skip => match s.skip { settings::Skip::Off => t.get_no(), settings::Skip::Ask => t.get_skip_ask(), settings::Skip::Auto => t.get_skip_auto() },
            _ => SharedString::default(),
        }
    }
    /// Todas las opciones de un ajuste, desde la primera hasta que se repite.
    fn setting_options(&self, k: Key) -> Vec<(SharedString, Settings)> {
        let mut s = self.st.borrow().settings.clone();
        let mut all: Vec<(SharedString, Settings)> = Vec::new();
        turn(k, &mut s, settings::FIRST);
        loop {
            let name = self.setting_value(k, &s);
            if name.is_empty() || all.iter().any(|a| a.0 == name) { return all }
            all.push((name, s.clone()));
            turn(k, &mut s, 1);
        }
    }
    /// Con el dedo se elige de una lista; lo que solo es sí o no cambia al tocarlo.
    fn show_options(self: &Rc<Self>, i: usize) {
        let Some(key) = self.st.borrow().keys.get(i).copied() else { return };
        let all = self.setting_options(key);
        if all.is_empty() { self.change_setting(i, 1); return }
        let now = self.setting_value(key, &self.st.borrow().settings);
        let at = all.iter().position(|a| a.0 == now);
        self.st.borrow_mut().choosing = Some(key);
        let g = self.ui.global::<Browse>();
        g.set_options(model(all.into_iter().map(|a| a.0).collect()));
        g.set_current(at.map_or(-1, |i| i as i32));
        g.set_open(true);
    }
    pub fn choose_setting(self: &Rc<Self>, key: Key, i: usize) {
        if let Some((_, s)) = self.setting_options(key).into_iter().nth(i) { self.st.borrow_mut().settings = s }
        self.save_settings();
        self.apply_settings();
        self.show_settings();
    }

    // ---- Menú de una carátula ----
    fn hold_card(&self, page: Page, row: i32, col: i32) {
        let (card, image) = {
            let mut st = self.st.borrow_mut();
            let Some(s) = Self::shelf(&mut st, page) else { return };
            // Una saga no se puede guardar ni marcar.
            let Some(c) = s.card(row, col).cloned().filter(|c| c.kind != crate::sagas::KIND) else { return };
            (c, s.image(row, col))
        };
        let profile = self.st.borrow().profile;
        let t = self.ui.global::<Str>();
        let act = |id: &str, name, active| Action { id: id.into(), name, active };
        let mut v = vec![act("open", t.get_open_card(), false)];
        // La película entera, o el episodio que toca si se está siguiendo la serie.
        if card.kind == "movie" {
            let seen = self.store.progress(profile, &card.id).ok().flatten().is_some_and(|p| p.watched);
            v.push(act("seen", if seen { t.get_unmark() } else { t.get_mark_watched() }, seen));
        } else if card.video.is_some() { v.push(act("seen", t.get_episode_seen(), false)) }
        let kept = self.store.in_library(profile, &card.id).unwrap_or(false);
        v.push(act("keep", if kept { t.get_unkeep() } else { t.get_keep() }, kept));
        if card.id.starts_with("tt") {
            let vote = self.store.vote(profile, &card.id);
            v.push(act("like", t.get_like(), vote == Some(true)));
            v.push(act("dislike", t.get_dislike(), vote == Some(false)));
        }
        if card.list.is_some() { v.push(act("unlist", t.get_unlist(), true)) }
        if card.video.is_some() { v.push(act("forget", t.get_forget(), true)) }
        let g = self.ui.global::<CardMenu>();
        g.set_title(card.name.as_str().into());
        g.set_image(image);
        g.set_actions(model(v));
        self.st.borrow_mut().held = Some((page, card));
        g.set_open(true);
    }
    fn pick_card(self: &Rc<Self>, id: &str) {
        self.ui.global::<CardMenu>().set_open(false);
        let Some((page, c)) = self.st.borrow_mut().held.take() else { return };
        if id == "open" { self.open_item(c); return }
        if matches!(id, "like" | "dislike") { self.set_vote(&c.id, &c.kind, &c.name, id == "like"); if page == Page::Home { self.load_home() } return }
        let profile = self.st.borrow().profile;
        let item = LibraryItem { id: c.id.clone(), kind: c.kind.clone(), name: c.name.clone(), poster: c.poster.clone() };
        let r = match id {
            "seen" => {
                let video = if c.kind == "movie" { c.id.clone() } else { c.video.clone().unwrap_or_default() };
                let seen = self.store.progress(profile, &video).ok().flatten().is_some_and(|p| p.watched);
                self.store.mark_watched(profile, &[Progress { video, meta: c.id, kind: c.kind, name: c.name, poster: c.poster, position: 0.0, duration: 0.0, watched: !seen }], !seen)
            }
            "keep" => self.store.toggle_library(profile, &item).map(drop),
            "unlist" => c.list.map_or(Ok(()), |l| self.store.toggle_list(profile, l, &item)),
            _ => self.store.forget_progress(profile, &c.id),
        };
        if let Err(e) = r { self.say(e.to_string().into()) }
        match page { Page::Home => self.load_home(), Page::Library => self.load_library(), _ => {} }
        if id == "seen" { self.sync_trakt(false) }
    }
    fn change_setting(self: &Rc<Self>, i: usize, by: i32) {
        let Some(key) = self.st.borrow().keys.get(i).copied() else { return };
        if matches!(key, Key::Folder | Key::Donate | Key::Services | Key::Rows | Key::Update | Key::Voice | Key::Backup | Key::Restore | Key::Give | Key::Take | Key::Obey | Key::Disown | Key::Command | Key::Import | Key::Guide | Key::Report | Key::Trakt | Key::Account | Key::Password | Key::Logout | Key::Delete | Key::Wifi | Key::Clean | Key::Notices | Key::Room) { self.action(key); return }
        self.st.borrow_mut().confirm = None;
        if !turn(key, &mut self.st.borrow_mut().settings, by) { return }
        self.save_settings();
        self.apply_settings();
        self.show_settings();
    }
    fn set_text(self: &Rc<Self>, i: usize, text: &str) {
        let Some(key) = self.st.borrow().keys.get(i).copied() else { return };
        let text = text.to_string();
        match key {
            Key::External => { self.st.borrow_mut().settings.external_player = text.trim_matches('"').into(); self.save_settings(); self.show_settings() }
            Key::TraktId | Key::TraktSecret => {
                if !self.save_secret(if key == Key::TraktId { "trakt-id" } else { "trakt-secret" }, &text) { self.say(self.ui.global::<Str>().get_key_unsaved()) }
                self.show_settings();
            }
            Key::Deepl => { if !self.save_secret("deepl", &text) { self.say(self.ui.global::<Str>().get_key_unsaved()) } self.show_settings() }
            Key::Debrid(_) | Key::Tmdb if text.is_empty() => {
                self.save_secret(if let Key::Debrid(d) = key { settings::secret_name(d) } else { "tmdb" }, "");
                self.show_settings();
            }
            Key::Debrid(_) | Key::Tmdb => {
                // La clave solo se guarda si el servicio la acepta.
                let client = self.http.clone();
                let k = text.clone();
                self.task(async move { match key {
                    Key::Debrid(d) => debrid::Client::new(client, d, &k).check_key().await,
                    _ => tmdb::find(&client, &k, "tt0133093", false, "es-ES").await.map(drop),
                } }, move |a, r| {
                    let s = a.ui.global::<Str>();
                    a.say(match r {
                        Ok(()) => if a.save_secret(if let Key::Debrid(d) = key { settings::secret_name(d) } else { "tmdb" }, &text) { s.get_key_ok() } else { s.get_key_unsaved() },
                        Err(Error::Unauthorized) => s.get_key_bad(),
                        Err(e) => e.to_string().into(),
                    });
                    a.show_settings();
                });
            }
            _ => {}
        }
    }
}

/// Pasa un ajuste a su opción siguiente o anterior. Falso si no es de los que tienen opciones.
fn turn(key: Key, s: &mut Settings, by: i32) -> bool {
    let codes = settings::LANGUAGES.map(|l| l.0.to_string());
    match key {
        Key::Language => s.language = cycle(&codes, &s.language, by),
        Key::Oled => s.oled = !s.oled,
        Key::Contrast => s.contrast = !s.contrast,
        Key::Zoom => s.zoom = cycle(settings::zooms(), &s.zoom, by),
        Key::Platforms => s.platforms = !s.platforms,
        Key::Audio => s.audio = cycle(&settings::audio(&s.language), &s.audio, by),
        Key::Audio2 => s.audio2 = cycle(&settings::audio(&s.language), &s.audio2, by),
        Key::Only => s.sources.only_preferred = !s.sources.only_preferred,
        Key::MaxResolution => s.sources.max_resolution = cycle(&settings::RESOLUTIONS, &s.sources.max_resolution, by),
        Key::MaxSize => s.sources.max_size = cycle(&settings::SIZES, &s.sources.max_size, by),
        Key::Cached => s.sources.only_cached = !s.sources.only_cached,
        Key::Cam => s.sources.allow_cam = !s.sources.allow_cam,
        Key::Subtitles => s.subtitles = cycle(&settings::audio(&s.language), &s.subtitles, by),
        Key::Subtitles2 => s.subtitles2 = cycle(&settings::audio(&s.language), &s.subtitles2, by),
        Key::Rate => s.match_rate = !s.match_rate,
        Key::SubtitleSize => s.subtitle_scale = cycle(&[60, 80, 100, 120, 140, 170, 200], &s.subtitle_scale, by),
        Key::SubtitleBox => s.subtitle_box = !s.subtitle_box,
        Key::SubtitleFont => s.subtitle_font = cycle(&settings::FONTS.map(|f| f.0.to_string()), &s.subtitle_font, by),
        Key::SubtitleBorder => s.subtitle_border = cycle(&settings::BORDERS.map(|f| f.0.to_string()), &s.subtitle_border, by),
        Key::SubtitlePlace => s.subtitle_place = cycle(&settings::PLACES, &s.subtitle_place, by),
        Key::Night => s.night = !s.night,
        Key::AutoNext => s.auto_next = !s.auto_next,
        Key::AutoSource => s.auto_source = !s.auto_source,
        Key::SubtitleColor => s.subtitle_color = cycle(&settings::COLORS.map(String::from), &s.subtitle_color, by),
        Key::Skip => s.skip = cycle(&[settings::Skip::Off, settings::Skip::Ask, settings::Skip::Auto], &s.skip, by),
        _ => return false,
    }
    true
}

pub fn from_meta(m: &Meta) -> Card {
    Card { id: m.id.clone(), kind: m.kind.clone(), name: m.name.clone(), year: m.release_info.clone().unwrap_or_default(), poster: m.poster.clone(), background: m.background.clone(), description: m.description.clone().unwrap_or_default(), rating: m.imdb_rating.clone().unwrap_or_default(), ..Default::default() }
}
pub fn from_progress(p: &Progress) -> Card {
    let done = if p.watched || p.duration <= 0.0 { 0.0 } else { (p.position / p.duration) as f32 };
    Card { id: p.meta.clone(), kind: p.kind.clone(), name: p.name.clone(), poster: p.poster.clone(), progress: done, video: Some(p.video.clone()), ..Default::default() }
}

/// Episodio que toca: el que está a medias, el siguiente al último visto o el primero.
pub fn default_episode(store: &Store, profile: i64, m: &Meta) -> Option<usize> {
    if m.videos.is_empty() || m.kind == "movie" { return None }
    let done = |i: &usize| store.progress(profile, &m.videos[*i].id).ok().flatten();
    let last = (0..m.videos.len()).rev().find(|i| done(i).is_some());
    Some(match last {
        Some(i) if done(&i).is_some_and(|p| p.watched) && i + 1 < m.videos.len() => i + 1,
        Some(i) => i,
        None => m.videos.iter().position(|v| v.season.unwrap_or(0) > 0).unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn next_episode() {
        let s = Store::in_memory().unwrap();
        let v = |id: &str, season| addon::Video { id: id.into(), season: Some(season), ..Default::default() };
        let m = Meta { id: "a".into(), kind: "series".into(), videos: vec![v("a1", 1), v("a2", 1), v("a3", 2), v("s", 0)], ..Default::default() };
        let mark = |id: &str, position| s.save_progress(1, &Progress { video: id.into(), meta: "a".into(), kind: "series".into(), name: "".into(), poster: None, position, duration: 100.0, watched: false }).unwrap();
        assert_eq!(default_episode(&s, 1, &m), Some(0));
        mark("a1", 99.0);
        assert_eq!(default_episode(&s, 1, &m), Some(1));
        mark("a2", 40.0);
        assert_eq!(default_episode(&s, 1, &m), Some(1));
        mark("a2", 100.0);
        assert_eq!(default_episode(&s, 1, &m), Some(2));
        assert_eq!(default_episode(&s, 2, &m), Some(0));
        assert_eq!(default_episode(&s, 1, &Meta { kind: "movie".into(), ..Default::default() }), None);
    }
}
