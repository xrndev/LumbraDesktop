//! Guía del primer arranque: idioma, servicio debrid y addons.
use crate::app::{App, model};
use crate::settings::{self, LANGUAGES};
use crate::*;
use lumbra_core::Error;
use lumbra_core::debrid::{self, Service};
use slint::ComponentHandle;
use std::rc::Rc;

const DONE: &str = "guia-hecha";

impl App {
    /// Solo en un equipo nuevo: quien ya usaba Lumbra no la necesita.
    pub fn first_guide(&self) {
        let has = |k: &str| self.store.setting::<bool>(1, k).ok().flatten().unwrap_or(false);
        if !has(DONE) && !has("defaults-installed") && !self.st.borrow().locked { self.open_guide() }
    }
    pub fn open_guide(&self) {
        let g = self.ui.global::<Welcome>();
        g.set_languages(model(LANGUAGES.iter().map(|l| l.1.into()).collect()));
        g.set_error("".into());
        g.set_step(0);
        self.show_guide();
        self.show_addons();
        g.set_open(true);
    }
    fn show_guide(&self) {
        let g = self.ui.global::<Welcome>();
        let now = self.st.borrow().settings.language.clone();
        g.set_language(LANGUAGES.iter().position(|l| l.0 == now).map_or(0, |i| i as i32));
        g.set_services(model(Service::ALL.iter().map(|s| Action { id: settings::secret_name(*s).into(), name: s.name().into(), active: settings::secret(settings::secret_name(*s)).is_some() }).collect()));
    }
    /// Quien elige un idioma quiere también el audio y los subtítulos en él.
    pub fn guide_language(&self, i: usize) {
        let Some(l) = LANGUAGES.get(i) else { return };
        {
            let s = &mut self.st.borrow_mut().settings;
            s.language = l.0.into();
            s.audio = settings::native(l.0);
            s.subtitles = s.audio;
        }
        self.save_settings();
        self.reload_settings();
        self.show_guide();
    }
    pub fn guide_key(self: &Rc<Self>, i: usize, text: &str) {
        let g = self.ui.global::<Welcome>();
        let Some(s) = Service::ALL.get(i).copied() else { return };
        let key = text.trim().to_string();
        if key.is_empty() || g.get_busy() { return }
        g.set_busy(true);
        g.set_error("".into());
        let (client, k) = (self.http.clone(), key.clone());
        self.task(async move { debrid::Client::new(client, s, &k).check_key().await }, move |a, r| {
            let (g, t) = (a.ui.global::<Welcome>(), a.ui.global::<Str>());
            g.set_busy(false);
            match r {
                Ok(()) if a.save_secret(settings::secret_name(s), &key) => { a.say(t.get_key_ok()); a.show_guide(); if g.get_open() && g.get_step() == 1 { g.set_step(2) } }
                Ok(()) => g.set_error(t.get_key_unsaved()),
                Err(Error::Unauthorized) => g.set_error(t.get_key_bad()),
                Err(e) => g.set_error(e.to_string().into()),
            }
        });
    }
    pub fn finish_guide(&self) {
        let _ = self.store.set_setting(1, DONE, &true);
        self.ui.global::<Welcome>().set_open(false);
    }
    pub fn end_guide(self: &Rc<Self>) { self.finish_guide(); if self.page() == Page::Home { self.load_home() } }
}
