//! La aplicación completa: pantallas y estado. El escritorio y Android solo aportan el arranque.
#[macro_use]
pub mod report;
mod account;
mod app;
mod browse;
mod captions;
mod dates;
mod discover;
mod extra;
mod files;
mod fit;
mod flags;
mod gl;
#[doc(hidden)]
mod cloud;
pub mod device;
#[cfg(feature = "guion")]
mod guion;
mod guide;
mod images;
mod import;
mod limit;
mod market;
pub mod notices;
mod going;
mod offline;
mod pairing;
mod playback;
mod rate;
mod remote;
mod room;
mod sagas;
mod settings;
mod shelf;
mod sources;
mod thumbs;
mod tv;

slint::include_modules!();

use lumbra_mpv::Renderer;
use slint::{ComponentHandle, GraphicsAPI, RenderingState};
use std::cell::RefCell;
use std::rc::Rc;

/// Abre la aplicación y no vuelve hasta que se cierra. `target`: vídeo o enlace que abrir al empezar.
pub fn run(target: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    report::catch_crashes();
    // En Android ya lo elige su arranque.
    #[cfg(not(target_os = "android"))]
    slint::BackendSelector::new().require_opengl().select()?;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(4).thread_name("lumbra").enable_all().build()?;
    let ui = AppWindow::new()?;
    ui.global::<Ui>().set_mobile(cfg!(target_os = "android"));
    ui.global::<Ui>().set_touch(device::touch());
    ui.global::<Ui>().set_can_listen(device::can_listen());
    let app = app::App::start(ui.clone_strong(), runtime.handle().clone())?;

    let renderer: Rc<RefCell<Option<Renderer>>> = Rc::default();
    ui.window().set_rendering_notifier({
        let (weak, app) = (ui.as_weak(), Rc::downgrade(&app));
        let mut canvas = gl::Canvas::default();
        move |state, api| match state {
            #[cfg(feature = "guion")]
            RenderingState::RenderingSetup => if let GraphicsAPI::NativeOpenGL { get_proc_address } = api { guion::setup(get_proc_address) },
            RenderingState::BeforeRendering => {
                let (Some(ui), Some(app)) = (weak.upgrade(), app.upgrade()) else { return };
                if !app.zoom_held() { slint::Timer::single_shot(std::time::Duration::ZERO, || app::with(|a| a.apply_zoom())) }
                let playing = ui.global::<Ui>().get_page() == Page::Player;
                if playing && renderer.borrow().is_none() && app.waiting.borrow().is_some() && let GraphicsAPI::NativeOpenGL { get_proc_address } = api {
                    let redraw = weak.clone();
                    let made = canvas.with(|| app.player.renderer(get_proc_address, move || {
                        let _ = redraw.upgrade_in_event_loop(|ui| ui.window().request_redraw());
                    }));
                    match made {
                        Some(Ok(r)) => {
                            // Sin tarjeta, el dibujo de calidad de mpv va a tirones, y el de Ubuntu 24.04 sale en negro.
                            if gl::no_gpu(get_proc_address) && let Err(e) = app.player.command_async(&["apply-profile", "fast"]) { note!("perfil rápido: {e}") }
                            *renderer.borrow_mut() = Some(r); app.video_ready.set(true)
                        }
                        Some(Err(e)) => note!("sin vídeo: {e}"),
                        None => note!("sin contexto para el vídeo"),
                    }
                    app.eye.setup(get_proc_address);
                    // Fuera del dibujo: abrir el vídeo cambia la interfaz.
                    let app = Rc::downgrade(&app);
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || if let Some(a) = app.upgrade() { a.load_waiting() });
                }
                // Fuera del reproductor no se guarda la memoria de vídeo.
                if !playing && app.waiting.borrow().is_none() && let Some(r) = renderer.take() { app.video_ready.set(false); canvas.with(move || drop(r)); }
                let held = renderer.borrow();
                let Some(r) = &*held else { return };
                let _fresh = r.has_new_frame();
                if playing {
                    let size = ui.window().size();
                    canvas.with(|| { let _ = r.draw(0, size.width, size.height); app.eye.look(size.width, size.height) });
                    #[cfg(feature = "guion")]
                    guion::video_frame(_fresh);
                }
            }
            RenderingState::AfterRendering => {
                if let Some(r) = &*renderer.borrow() { r.report_swap() }
                #[cfg(feature = "guion")]
                guion::frame(weak.upgrade().map(|ui| ui.window().size()));
            }
            RenderingState::RenderingTeardown => {
                // Android quita la ventana al pasar a segundo plano, no solo al cerrar.
                #[cfg(target_os = "android")]
                if let Some(a) = app.upgrade() { a.suspend() }
                if let Some(r) = renderer.take() { canvas.with(move || drop(r)); }
                canvas = gl::Canvas::default();
                if let Some(a) = app.upgrade() { a.video_ready.set(false) }
            }
            _ => {}
        }
    })?;

    #[cfg(feature = "guion")]
    let _guion = guion::start(&app);
    if let Some(target) = target { app.open_external(&target) }
    app.open_wanted();
    ui.run()?;
    app.close_player();
    app.finish_update();
    app::App::finish();
    runtime.shutdown_timeout(std::time::Duration::from_millis(500));
    Ok(())
}

/// Vacía la cola de descargas sin interfaz, para el servicio de Android. `tell`: título, detalle y tanto por ciento
/// (-1 si no se sabe, 100 al terminar y -2 si ha fallado).
pub fn download_queue(dir: &std::path::Path, wifi: impl Fn() -> bool, tell: impl Fn(&str, &str, i32)) {
    use lumbra_core::{Error, download::{self, Report}, http, store::Store};
    let work = || -> lumbra_core::Result<()> {
        let store = Store::open(&dir.join("lumbra.db"))?;
        let client = http::client()?;
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| Error::Storage(e.to_string()))?;
        let allowed = || wifi() || !store.setting(1, offline::WIFI).ok().flatten().unwrap_or(false);
        rt.block_on(download::work(&store, &client, allowed, |r| match r {
            Report::Working { title, done, total, speed } => tell(title, &format!("{} / {} · {:.1} MB/s", offline::size(done), if total > 0 { offline::size(total) } else { "?".into() }, speed as f64 / 1e6), (done * 100).checked_div(total).map_or(-1, |p| p.min(99) as i32)),
            Report::Waiting { title } => tell(title, "Wi-Fi…", -1),
            Report::Done { title, size } => tell(title, &offline::size(size), 100),
            Report::Failed { title } => tell(title, "", -2),
        }))
    };
    if let Err(e) = work() { note!("descargas: {e}") }
}
