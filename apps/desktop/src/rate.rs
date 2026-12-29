//! Fotogramas de la pantalla a juego con los del vídeo: una película a 24 en una pantalla de 60 va a tirones.
use crate::app::App;

/// Refresco real de los que Windows redondea: 59 es 59,94.
#[cfg(any(windows, test))]
fn real(hz: u32) -> f64 { if (hz + 1).is_multiple_of(12) || (hz + 1).is_multiple_of(30) { f64::from(hz + 1) / 1.001 } else { f64::from(hz) } }
/// Lo que se desvía cada fotograma; cero si caben un número justo de veces.
#[cfg(any(windows, test))]
fn miss(hz: f64, fps: f64) -> f64 { let n = hz / fps; if n < 0.9 { 1.0 } else { (n - n.round()).abs() / n.round() } }
/// El mejor de los refrescos disponibles. Nada si el actual ya vale o ninguno lo mejora.
#[cfg(any(windows, test))]
pub fn pick(rates: &[u32], now: u32, fps: f64) -> Option<u32> {
    if !(20.0..=61.0).contains(&fps) { return None }
    // Exacto o, si no, con un salto cada cuarenta segundos.
    for limit in [0.0004, 0.0015] {
        let good = |r: u32| miss(real(r), fps) < limit;
        if good(now) { return None }
        if let Some(r) = rates.iter().copied().filter(|r| good(*r)).max() { return Some(r) }
    }
    None
}

#[cfg(windows)]
mod screen {
    use windows_sys::Win32::Graphics::Gdi::{CDS_FULLSCREEN, CDS_TEST, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    type Name = [u16; 32];
    fn blank() -> DEVMODEW { DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() } }
    fn mode(name: &Name, n: u32) -> Option<DEVMODEW> {
        let mut m = blank();
        // SAFETY: nombre acabado en cero y estructura con su tamaño puesto.
        (unsafe { EnumDisplaySettingsW(name.as_ptr(), n, &raw mut m) } != 0).then_some(m)
    }
    /// Pantalla en la que está la ventana.
    fn name() -> Option<Name> {
        let mut i = MONITORINFOEXW::default();
        i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: MONITORINFOEXW empieza por MONITORINFO, y el tamaño dice cuál de las dos es.
        (unsafe { GetMonitorInfoW(MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST), (&raw mut i).cast()) } != 0).then_some(i.szDevice)
    }
    /// Lo cambia mientras dure la aplicación: Windows lo deshace si se cierra de golpe.
    pub fn set(fps: f64) -> Option<(Name, u32)> {
        let name = name()?;
        let now = mode(&name, ENUM_CURRENT_SETTINGS)?;
        let rates: Vec<u32> = (0..).map_while(|n| mode(&name, n)).filter(|m| (m.dmPelsWidth, m.dmPelsHeight, m.dmBitsPerPel) == (now.dmPelsWidth, now.dmPelsHeight, now.dmBitsPerPel)).map(|m| m.dmDisplayFrequency).collect();
        let to = super::pick(&rates, now.dmDisplayFrequency, fps)?;
        let m = DEVMODEW { dmDisplayFrequency: to, dmFields: DM_DISPLAYFREQUENCY | DM_PELSWIDTH | DM_PELSHEIGHT, ..now };
        // Las pruebas solo preguntan si se podría.
        let how = if cfg!(feature = "guion") { CDS_TEST } else { CDS_FULLSCREEN };
        // SAFETY: igual que en `mode`; sin ventana ni parámetros de vídeo.
        (unsafe { ChangeDisplaySettingsExW(name.as_ptr(), &raw const m, std::ptr::null_mut(), how, std::ptr::null()) } == DISP_CHANGE_SUCCESSFUL).then_some((name, to))
    }
    pub fn restore(name: &Name) {
        if cfg!(feature = "guion") { return }
        // SAFETY: sin modo, vuelve al que tiene guardado el usuario.
        unsafe { ChangeDisplaySettingsExW(name.as_ptr(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null()); }
    }
    #[derive(Default)]
    pub struct Held(std::cell::RefCell<Option<Name>>);
    impl Held {
        pub fn hold(&self, n: Name) { *self.0.borrow_mut() = Some(n) }
        pub fn free(&self) { if let Some(n) = self.0.take() { restore(&n) } }
    }
    impl Drop for Held { fn drop(&mut self) { self.free() } }
}
#[cfg(windows)]
pub use screen::Held;

impl App {
    /// En el ordenador solo a pantalla completa: en una ventana afectaría a todo lo demás.
    pub fn match_rate(&self) {
        if !self.st.borrow().settings.match_rate || self.page() != crate::Page::Player || self.casting() { return }
        let Some(fps) = self.player.get("container-fps").and_then(|f| f.parse::<f64>().ok()).filter(|f| *f > 0.0) else { return };
        #[cfg(windows)]
        if self.fullscreen.get() {
            if let Some((name, hz)) = screen::set(fps) { self.rate.hold(name); note!("pantalla a {hz} Hz para {fps:.3}"); }
        } else { self.rate.free() }
        #[cfg(not(windows))]
        crate::device::rate(fps as f32);
    }
    pub fn free_rate(&self) {
        #[cfg(windows)]
        self.rate.free();
        #[cfg(not(windows))]
        crate::device::rate(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::pick;
    #[test]
    fn the_best_one() {
        let tv = [23, 24, 25, 29, 30, 50, 59, 60];
        assert_eq!([pick(&tv, 60, 23.976), pick(&tv, 60, 24.0), pick(&tv, 60, 25.0), pick(&tv, 60, 29.97), pick(&tv, 60, 59.94)], [Some(23), Some(24), Some(50), Some(59), Some(59)]);
        // Sin el exacto vale el que casi lo es, y si ya se tiene no se toca nada.
        assert_eq!([pick(&[60, 144], 60, 23.976), pick(&[60, 120], 120, 24.0), pick(&[60], 60, 24.0), pick(&tv, 60, 30.0), pick(&tv, 60, 90000.0)], [Some(144), None, None, None, None]);
    }
}
