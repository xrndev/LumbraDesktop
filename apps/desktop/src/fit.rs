//! Tamaño de la imagen: agranda el vídeo todo lo que permite la pantalla.
//! Muchas películas llevan las franjas negras dentro del propio vídeo, así que se miran los fotogramas para no contarlas.
use crate::app::App;
use crate::{Page, Playback, Str, Ui};
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::cell::Cell;
use std::ffi::{CStr, c_void};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    /// Lo más grande posible sin perder nada de la imagen.
    #[default]
    Auto,
    /// Toda la pantalla, aunque se corten los bordes.
    Fill,
    Original,
}
impl Fit {
    pub fn next(self) -> Self { match self { Self::Auto => Self::Fill, Self::Fill => Self::Original, Self::Original => Self::Auto } }
}

/// Parte más alta que puede ser franja: la de 2,76:1 dentro de 16:9 mide 0,18.
const MOST: f64 = 0.2;
/// Muestras necesarias antes de fiarse: una escena oscura parece tener franjas.
const ENOUGH: u32 = 4;

/// Cuánto ampliar un vídeo que ya cabe entero. `window` y `video`: ancho entre alto. `bar`: parte del alto que ocupa cada franja.
pub fn scale(fit: Fit, window: f64, video: f64, bar: f64) -> f64 {
    if !(window > 0.0 && video > 0.0) { return 1.0 }
    // En vertical, llenar la pantalla dejaría ver solo una tira.
    let fit = if window < 1.0 && fit == Fit::Fill { Fit::Auto } else { fit };
    // Medidas del vídeo ajustado, con la ventana de lado 1 en cada sentido.
    let (wide, tall) = ((video / window).min(1.0), (window / video).min(1.0) * (1.0 - 2.0 * bar));
    match fit {
        Fit::Auto => (1.0 / wide).min(1.0 / tall),
        Fit::Fill => (1.0 / wide).max(1.0 / tall),
        Fit::Original => 1.0,
    }.clamp(1.0, 4.0)
}

/// Alto de la franja en un fotograma, como parte del vídeo. `lit`: qué filas de la ventana tienen luz, de arriba abajo.
/// Los subtítulos pueden ocupar una de las dos franjas: vale la mayor. `None` si el fotograma no aclara nada.
fn bar(lit: &[bool], top: f64, tall: f64) -> Option<f64> {
    let at = |row: usize| (row as f64 - top) / tall;
    let first = lit.iter().position(|l| *l)?;
    let last = lit.len() - lit.iter().rev().position(|l| *l)?;
    let bar = at(first).max(1.0 - at(last));
    if bar > MOST { return None }
    Some(if bar < 0.015 { 0.0 } else { bar })
}

type ReadPixels = unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void);

#[derive(Default)]
pub struct Eye {
    read: Cell<Option<ReadPixels>>,
    video: Cell<f64>, applied: Cell<f64>,
    /// La menor franja vista y en cuántos fotogramas.
    bar: Cell<Option<f64>>, seen: Cell<u32>,
    next: Cell<Option<Instant>>,
}
impl Eye {
    pub fn setup(&self, proc: &dyn Fn(&CStr) -> *const c_void) {
        let p = proc(c"glReadPixels");
        // SAFETY: puntero de glReadPixels entregado por el propio contexto; la firma es la de OpenGL.
        if !p.is_null() { self.read.set(Some(unsafe { std::mem::transmute::<*const c_void, ReadPixels>(p) })) }
    }
    pub fn reset(&self) { self.video.set(0.0); self.applied.set(0.0); self.bar.set(None); self.seen.set(0); self.next.set(None); }
    fn known(&self) -> f64 { if self.seen.get() >= ENOUGH { self.bar.get().unwrap_or(0.0) } else { 0.0 } }
    /// Mira unas columnas del fotograma recién dibujado. Se llama con el contexto de mpv activo; casi nunca hace nada.
    pub fn look(&self, width: u32, height: u32) {
        let (Some(read), video, zoom) = (self.read.get(), self.video.get(), self.applied.get()) else { return };
        if video <= 0.0 || zoom <= 0.0 || height < 100 || self.next.get().is_some_and(|n| Instant::now() < n) { return }
        self.next.set(Some(Instant::now() + Duration::from_millis(if self.seen.get() < ENOUGH { 700 } else { 4000 })));
        let (w, h) = (f64::from(width), f64::from(height));
        let tall = (w / video).min(h) * zoom;
        let mut lit = vec![false; height as usize];
        let mut px = vec![0u8; height as usize * 4];
        for c in 1..8 {
            let x = (w * f64::from(c) / 8.0) as i32;
            // SAFETY: contexto activo y búfer de 1 x height píxeles RGBA (0x1908) de un byte (0x1401).
            unsafe { read(x, 0, 1, height as i32, 0x1908, 0x1401, px.as_mut_ptr().cast()) }
            // OpenGL cuenta las filas desde abajo.
            for (row, p) in lit.iter_mut().rev().zip(px.as_chunks::<4>().0) { *row |= p[0].max(p[1]).max(p[2]) > 26 }
        }
        if let Some(b) = bar(&lit, (h - tall) / 2.0, tall) { self.bar.set(Some(self.bar.get().map_or(b, |o| o.min(b)))); self.seen.set(self.seen.get() + 1) }
    }
}

impl App {
    /// Aplica el tamaño elegido. Se llama a menudo: la ventana gira y las franjas se descubren sobre la marcha.
    pub fn refit(&self) {
        if self.ui.global::<Ui>().get_page() != Page::Player { return }
        let number = |k: &str| self.player.get(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0);
        let Some(video) = number("video-params/aspect") else { return };
        let size = self.ui.window().size();
        if size.height == 0 { return }
        let turned = number("video-params/rotate").is_some_and(|r| r as i64 % 180 == 90);
        let video = if turned { 1.0 / video } else { video };
        let fit = self.st.borrow().settings.fit;
        let to = scale(fit, f64::from(size.width) / f64::from(size.height), video, self.eye.known());
        self.eye.video.set(video);
        if (to - self.eye.applied.get()).abs() < 0.004 { return }
        self.eye.applied.set(to);
        let _ = self.player.set("video-zoom", &format!("{:.4}", to.log2()));
        // Con la imagen ampliada, los subtítulos se colocan respecto a la pantalla para que no se corten.
        let on = if to > 1.0 { "yes" } else { "no" };
        for k in ["sub-ass-force-margins", "stretch-image-subs-to-screen"] { let _ = self.player.set(k, on); }
    }
    pub fn show_fit(&self) {
        let t = self.ui.global::<Str>();
        let fit = self.st.borrow().settings.fit;
        self.ui.global::<Playback>().set_fit(match fit { Fit::Auto => t.get_fit_auto(), Fit::Fill => t.get_fit_fill(), Fit::Original => t.get_fit_original() });
    }
    /// `None`: pasa al siguiente.
    pub fn set_fit(&self, to: Option<Fit>) {
        { let s = &mut self.st.borrow_mut().settings; s.fit = to.unwrap_or(s.fit.next()); }
        self.show_fit();
        self.refit();
        self.say(self.ui.global::<Playback>().get_fit());
        self.save_settings();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: f64, b: f64) { assert!((a - b).abs() < 0.01, "{a} no es {b}") }
    #[test]
    fn grows_without_losing_picture() {
        let (phone, video) = (2340.0 / 1080.0, 16.0 / 9.0);
        // Sin franjas no se puede agrandar sin cortar.
        near(scale(Fit::Auto, phone, video, 0.0), 1.0);
        // Cine 2,39:1 metido en 16:9: crece hasta tocar los lados.
        let bar = (1.0 - video / 2.39) / 2.0;
        near(scale(Fit::Auto, phone, video, bar), phone / video);
        near(scale(Fit::Fill, phone, video, bar), 2.39 / video);
        near(scale(Fit::Fill, phone, video, 0.0), phone / video);
        near(scale(Fit::Original, phone, video, bar), 1.0);
        // En vertical no se recorta nunca.
        near(scale(Fit::Fill, 1.0 / phone, video, bar), 1.0);
        near(scale(Fit::Auto, 0.0, video, bar), 1.0);
    }
    #[test]
    fn measures_the_bars() {
        let rows = |from: usize, to: usize| (0..1000).map(|i| (from..to).contains(&i)).collect::<Vec<_>>();
        near(bar(&rows(128, 872), 0.0, 1000.0).unwrap(), 0.128);
        // Subtítulos dentro de la franja de abajo.
        near(bar(&rows(128, 960), 0.0, 1000.0).unwrap(), 0.128);
        near(bar(&rows(0, 1000), 0.0, 1000.0).unwrap(), 0.0);
        // Todo negro, o solo un logotipo en el centro.
        assert_eq!(bar(&rows(0, 0), 0.0, 1000.0), None);
        assert_eq!(bar(&rows(400, 600), 0.0, 1000.0), None);
        // Ya ampliado: el vídeo empieza por encima de la ventana.
        near(bar(&rows(46, 954), -110.0, 1220.0).unwrap(), 0.128);
    }
}
