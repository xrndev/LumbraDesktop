//! Enviar a la tele lo que se está viendo. Mientras dura, los controles del reproductor mandan en la tele.
use crate::app::{App, model};
use crate::*;
use lumbra_core::Error;
use lumbra_core::cast::{self, Device};
use lumbra_core::share::{Origin, Share, mime};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
pub struct Tv { found: RefCell<Vec<Device>>, on: RefCell<Option<On>>, clock: Timer }
struct On { device: Device, _share: Share, epoch: u64, paused: bool, failures: u32, position: f64, duration: f64, busy: bool }
thread_local!(static EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });

impl App {
    pub fn casting(&self) -> bool { self.tv.on.borrow().is_some() }
    pub fn find_tvs(self: &Rc<Self>) {
        let g = self.ui.global::<Cast>();
        g.set_open(true);
        g.set_searching(true);
        g.set_rows(model(self.own_devices()));
        let http = self.http.clone();
        self.task(async move { cast::discover(&http).await }, |a, mut v| {
            // Las pruebas nunca envían nada a una tele de verdad.
            if cfg!(feature = "guion") { v.retain(|d| d.name.ends_with("(prueba)")) }
            let g = a.ui.global::<Cast>();
            g.set_searching(false);
            g.set_rows(model(a.own_devices().into_iter().chain(v.iter().map(|d| d.name.as_str().into())).collect()));
            *a.tv.found.borrow_mut() = v;
        });
    }
    /// Los aparatos con Lumbra ya emparejados van los primeros.
    fn own_devices(&self) -> Vec<slint::SharedString> { self.devices().iter().map(|n| format!("{n} · Lumbra").into()).collect() }
    pub fn send_to_tv(self: &Rc<Self>, i: i32) {
        let g = self.ui.global::<Cast>();
        let (i, ours) = (i.max(0) as usize, self.devices().len());
        if i < ours { self.send_device(i); return }
        let Some(device) = self.tv.found.borrow().get(i - ours).cloned() else { return };
        let Some((url, headers, title, name, at)) = self.st.borrow().playing.as_ref().map(|p| p.for_tv()) else { return };
        g.set_open(false);
        self.say(self.ui.global::<Str>().get_connecting());
        let _ = self.player.set("pause", "yes");
        let origin = if url.starts_with("http://") || url.starts_with("https://") { Origin::Url(url, headers) } else { Origin::File(url.into()) };
        let (http, d, video) = (self.http.clone(), device.clone(), self.watching());
        self.task(async move {
            let kind = mime(&name);
            let share = Share::start(http.clone(), d.local, origin, kind).await?;
            d.play(&http, &share.url, &title, kind, at).await?;
            Ok::<_, Error>(share)
        }, move |a, r| match r {
            Err(e) => { a.say(format!("{}: {e}", device.name).into()); let _ = a.player.set("pause", "no"); }
            Ok(share) => {
                let epoch = EPOCH.replace(EPOCH.get() + 1) + 1;
                // Se ha salido del reproductor mientras conectaba.
                if a.page() != Page::Player || a.watching() != video { let http = a.http.clone(); a.task(async move { let _ = device.stop(&http).await; drop(share) }, |_, ()| {}); return }
                a.ui.global::<Playback>().set_tv(device.name.as_str().into());
                a.ui.global::<Playback>().set_paused(false);
                let duration = a.ui.global::<Playback>().get_duration().into();
                *a.tv.on.borrow_mut() = Some(On { device, _share: share, epoch, paused: false, failures: 0, position: at, duration, busy: false });
                let _ = a.player.stop();
                a.tv.clock.start(TimerMode::Repeated, Duration::from_secs(2), || crate::app::with(|a| a.poll_tv()));
            }
        });
    }
    /// Manda una orden sin esperar en la interfaz.
    fn order<F: Future<Output = Result<(), Error>> + Send + 'static>(self: &Rc<Self>, f: impl FnOnce(Device, reqwest::Client) -> F) {
        let Some(d) = self.tv.on.borrow().as_ref().map(|o| o.device.clone()) else { return };
        self.task(f(d, self.http.clone()), |a, r| if let Err(e) = r { a.say(e.to_string().into()) });
    }
    pub fn tv_toggle(self: &Rc<Self>) {
        let on = { let mut o = self.tv.on.borrow_mut(); let Some(o) = &mut *o else { return }; o.paused = !o.paused; o.paused };
        self.ui.global::<Playback>().set_paused(on);
        self.order(move |d, c| async move { d.pause(&c, on).await });
    }
    pub fn tv_seek(self: &Rc<Self>, by: Option<f64>, to: f64) {
        let to = { let mut o = self.tv.on.borrow_mut(); let Some(o) = &mut *o else { return }; let to = by.map_or(to, |b| o.position + b).clamp(0.0, (o.duration - 1.0).max(0.0)); o.position = to; to };
        self.set_clock(to);
        self.order(move |d, c| async move { d.seek(&c, to).await });
    }
    fn poll_tv(self: &Rc<Self>) {
        let (d, epoch) = { let mut o = self.tv.on.borrow_mut(); let Some(o) = &mut *o else { return }; if o.busy { return } o.busy = true; (o.device.clone(), o.epoch) };
        let http = self.http.clone();
        self.task(async move { d.position(&http).await }, move |a, r| {
            let (mut ended, mut lost, mut now) = (false, false, None);
            {
                let mut o = a.tv.on.borrow_mut();
                let Some(o) = o.as_mut().filter(|o| o.epoch == epoch) else { return };
                o.busy = false;
                let near = o.duration > 0.0 && o.position / o.duration > 0.95;
                match r {
                    Ok((t, d)) if t > 0.0 => { o.failures = 0; o.position = t; if d > 0.0 { o.duration = d } now = Some(t) }
                    // Al acabar, unas teles vuelven a cero y otras dejan de contestar.
                    _ if near => ended = true,
                    Ok(_) => o.failures = 0,
                    Err(_) => { o.failures += 1; lost = o.failures > 5 }
                }
            }
            if let Some(t) = now { a.set_clock(t) }
            if ended { a.finish_playing(); a.back() } else if lost { a.say(a.ui.global::<Str>().get_tv_lost()); a.leave_tv(true) }
        });
    }
    /// Suelta la tele. `resume`: sigue aquí por donde iba.
    pub fn leave_tv(self: &Rc<Self>, resume: bool) {
        self.tv.clock.stop();
        let Some(o) = self.tv.on.take() else { return };
        self.ui.global::<Playback>().set_tv("".into());
        let http = self.http.clone();
        let at = o.position;
        // El servidor se cierra después de que la tele pare.
        self.task(async move { let _ = tokio::time::timeout(Duration::from_secs(5), o.device.stop(&http)).await; drop(o) }, |_, ()| {});
        if resume { self.reopen(at) }
    }
}
