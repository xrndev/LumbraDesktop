//! Miniaturas al pasar por la barra de tiempo. Las saca otro mpv, sin tocar el vídeo que se está viendo.
use crate::app::App;
use crate::*;
use lumbra_mpv::{Event, Player};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Segundos entre una miniatura y la siguiente.
const STEP: f64 = 5.0;
const WIDTH: u32 = 208;
type Picture = SharedPixelBuffer<Rgba8Pixel>;

#[derive(Default)]
pub struct Thumbs { job: RefCell<Option<(String, Sender<i32>)>>, seen: RefCell<HashMap<i32, Picture>>, wanted: std::cell::Cell<i32> }

impl App {
    /// `second` bajo el ratón. Solo hay miniatura de lo que está en el disco: por red cada una costaría una descarga.
    pub fn preview(&self, second: f32) {
        let Some(path) = self.watching().filter(|u| !u.starts_with("http")) else { return };
        let n = (f64::from(second.max(0.0)) / STEP) as i32;
        let g = self.ui.global::<Playback>();
        if self.thumbs.job.borrow().as_ref().is_none_or(|j| j.0 != path) {
            self.thumbs.seen.borrow_mut().clear();
            g.set_thumb(Image::default());
            let (tx, rx) = channel();
            let file = path.clone();
            let _ = std::thread::Builder::new().name("miniaturas".into()).spawn(move || if let Err(e) = work(&file, &rx) { eprintln!("miniaturas: {e}") });
            *self.thumbs.job.borrow_mut() = Some((path, tx));
        }
        self.thumbs.wanted.set(n);
        if let Some(p) = self.thumbs.seen.borrow().get(&n) { g.set_thumb(Image::from_rgba8(p.clone())); return }
        if let Some((_, tx)) = &*self.thumbs.job.borrow() { let _ = tx.send(n); }
    }
    fn keep_thumb(&self, n: i32, p: Picture) {
        if self.thumbs.wanted.get() == n { self.ui.global::<Playback>().set_thumb(Image::from_rgba8(p.clone())) }
        let mut seen = self.thumbs.seen.borrow_mut();
        // Unos 25 MB como mucho.
        if seen.len() > 250 { seen.clear() }
        seen.insert(n, p);
    }
    pub fn stop_thumbs(&self) { self.thumbs.job.take(); self.thumbs.seen.borrow_mut().clear(); self.ui.global::<Playback>().set_thumb(Image::default()) }
}

/// Termina solo cuando se suelta el otro extremo del canal.
fn work(path: &str, orders: &Receiver<i32>) -> Result<(), Box<dyn std::error::Error>> {
    let (tx, events) = channel();
    let p = Player::new(&[("pause", "yes"), ("aid", "no"), ("sid", "no"), ("hwdec", "no"), ("hr-seek", "no"), ("vd-lavc-threads", "2"), ("vd-lavc-skiploopfilter", "all"), ("demuxer-max-bytes", "16MiB")], move |e| if matches!(e, Event::FileLoaded | Event::EndFile { .. }) { let _ = tx.send(e); })?;
    let draw = p.software()?;
    p.load(path)?;
    if !matches!(events.recv_timeout(Duration::from_secs(10))?, Event::FileLoaded) { return Err("no se abre".into()) }
    // El primer fotograma dice las medidas.
    frame(&draw);
    let size = |k: &str| p.get(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0);
    let height = ((f64::from(WIDTH) * size("dheight").unwrap_or(9.0) / size("dwidth").unwrap_or(16.0)) as u32).clamp(60, 240);
    while let Ok(mut n) = orders.recv() {
        // Con el ratón en marcha solo importa el último punto.
        while let Ok(m) = orders.try_recv() { n = m }
        p.command(&["seek", &(f64::from(n) * STEP).to_string(), "absolute+keyframes"])?;
        if !frame(&draw) { continue }
        let mut b = Picture::new(WIDTH, height);
        draw.draw(WIDTH, height, b.make_mut_bytes())?;
        for px in b.make_mut_slice() { px.a = 255 }
        slint::invoke_from_event_loop(move || if let Some(a) = crate::app::app() { a.keep_thumb(n, b) })?;
    }
    Ok(())
}
fn frame(r: &lumbra_mpv::Software) -> bool {
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end { if r.has_new_frame() { return true } std::thread::sleep(Duration::from_millis(8)) }
    false
}
