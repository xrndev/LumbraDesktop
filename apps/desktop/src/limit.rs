//! Límite de tiempo al día de los perfiles infantiles.
use crate::account::Ask;
use crate::app::App;
use crate::{Pin, Str, dates};
use lumbra_core::time;
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

/// Minutos que se pueden elegir; cero es sin límite.
const CHOICES: [u32; 6] = [0, 30, 60, 90, 120, 180];
const LIMIT: &str = "time-limit";
const USED: &str = "time-used";
/// Minutos que da el PIN de un adulto.
const MORE: u32 = 30;

/// Lo visto en un día.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct Used { day: i64, seconds: f64, /** Minutos de más que ha dado un adulto. */ more: u32 }
#[derive(Default)]
pub struct Clock { last: Cell<Option<Instant>>, used: RefCell<Option<(i64, Used)>>, saved: Cell<f64>, warned: Cell<bool> }

impl App {
    fn today(&self) -> i64 { dates::day(time::now(), self.store.offset()) }
    pub fn limit(&self, profile: i64) -> u32 { self.store.setting(profile, LIMIT).ok().flatten().unwrap_or(0) }
    pub fn turn_limit(&self, profile: i64) { let _ = self.store.set_setting(profile, LIMIT, &crate::settings::cycle(&CHOICES, &self.limit(profile), 1)); }
    fn used(&self, profile: i64) -> Used {
        let day = self.today();
        let held = self.clock.used.borrow().filter(|u| u.0 == profile).map(|u| u.1);
        held.or_else(|| self.store.setting(profile, USED).ok().flatten()).filter(|u| u.day == day).unwrap_or(Used { day, ..Default::default() })
    }
    /// Segundos que le quedan hoy al perfil activo. Nada si no tiene límite.
    fn left(&self) -> Option<f64> {
        let (profile, kids) = { let st = self.st.borrow(); (st.profile, st.kids) };
        let limit = if kids { self.limit(profile) } else { 0 };
        if limit == 0 { return None }
        let u = self.used(profile);
        Some(f64::from((limit + u.more) * 60) - u.seconds)
    }
    /// Verdadero si hoy ya no puede ver más; en ese caso lo dice.
    pub fn time_up(self: &Rc<Self>) -> bool {
        if self.left().is_none_or(|l| l > 0.0) { return false }
        self.ask_more();
        true
    }
    /// Cada vez que avanza el vídeo.
    pub fn count_time(self: &Rc<Self>) {
        if !self.st.borrow().kids { return }
        let now = Instant::now();
        // Tras una pausa o un salto el hueco no cuenta.
        let gone = self.clock.last.replace(Some(now)).map_or(0.0, |l| (now - l).as_secs_f64()).min(3.0);
        let profile = self.st.borrow().profile;
        let mut u = self.used(profile);
        u.seconds += gone;
        *self.clock.used.borrow_mut() = Some((profile, u));
        if (u.seconds - self.clock.saved.get()).abs() > 15.0 { self.save_time() }
        let Some(left) = self.left() else { return };
        if left <= 0.0 { self.save_time(); self.back(); self.ask_more(); return }
        if left > 300.0 { self.clock.warned.set(false) } else if !self.clock.warned.replace(true) { self.say(self.ui.global::<Str>().get_time_soon()) }
    }
    /// Para las pruebas: lo que queda de hoy, en segundos.
    #[cfg(feature = "guion")]
    pub fn leave_time(&self, seconds: f64) {
        let profile = self.st.borrow().profile;
        let u = Used { day: self.today(), seconds: f64::from(self.limit(profile) * 60) - seconds, more: 0 };
        *self.clock.used.borrow_mut() = Some((profile, u));
        self.save_time();
    }
    pub fn save_time(&self) {
        self.clock.last.set(None);
        if let Some((profile, u)) = *self.clock.used.borrow() { self.clock.saved.set(u.seconds); let _ = self.store.set_setting(profile, USED, &u); }
    }
    /// Un adulto con PIN puede dar más tiempo. Si nadie lo tiene, no hay forma de saber quién lo pide.
    fn ask_more(self: &Rc<Self>) {
        let (t, g) = (self.ui.global::<Str>(), self.ui.global::<Pin>());
        if !self.store.profiles().unwrap_or_default().iter().any(|p| p.locked && !p.kids) { self.say(t.get_time_up()); return }
        self.st.borrow_mut().ask = Some(Ask::More);
        g.set_title(t.get_time_up());
        g.set_hint(t.get_time_more());
        g.set_error("".into());
        g.set_open(true);
    }
    pub fn grown_up(&self, pin: &str) -> bool { self.store.profiles().unwrap_or_default().iter().any(|p| p.locked && !p.kids && self.store.check_pin(p.id, pin).unwrap_or(false)) }
    pub fn give_time(&self) {
        let profile = self.st.borrow().profile;
        let mut u = self.used(profile);
        // Desde ahora, aunque se hubiera pasado del límite.
        let over = (u.seconds / 60.0).ceil() as u32;
        u.more = (over + MORE).saturating_sub(self.limit(profile));
        *self.clock.used.borrow_mut() = Some((profile, u));
        self.save_time();
    }
}
