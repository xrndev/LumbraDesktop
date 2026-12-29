//! Elegir addons de la lista pública e instalarlos sin escribir direcciones.
use crate::app::{App, model};
use crate::*;
use lumbra_core::market::{self, Offer};
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
pub struct Shop { all: RefCell<Vec<Offer>>, shown: RefCell<Vec<usize>>, query: RefCell<String>, what: Cell<i32> }

impl App {
    pub fn open_market(self: &Rc<Self>) {
        let g = self.ui.global::<Market>();
        self.shop.query.borrow_mut().clear();
        self.shop.what.set(0);
        g.set_what(0);
        g.set_open(true);
        if !self.shop.all.borrow().is_empty() { self.show_market(); return }
        g.set_rows(model(vec![]));
        g.set_loading(true);
        let http = self.http.clone();
        self.task(async move { market::list(&http).await }, |a, r| {
            a.ui.global::<Market>().set_loading(false);
            match r { Ok(v) => { *a.shop.all.borrow_mut() = v; a.show_market() } Err(e) => { note!("tienda: {e}"); a.say(a.ui.global::<Str>().get_offline()) } }
        });
    }
    pub fn show_market(&self) {
        let g = self.ui.global::<Market>();
        if !g.get_open() { return }
        let t = self.ui.global::<Str>();
        let all = self.shop.all.borrow();
        let own: Vec<String> = self.st.borrow().addons.iter().map(|a| a.url.clone()).collect();
        let found = market::find(&all, &self.shop.query.borrow(), self.shop.what.get());
        *self.shop.shown.borrow_mut() = found.iter().filter_map(|f| all.iter().position(|o| std::ptr::eq(o, *f))).collect();
        g.set_rows(model(found.into_iter().map(|o| {
            let gives: Vec<String> = [(o.streams, t.get_gives_sources()), (o.subtitles, t.get_gives_subtitles()), (o.catalogs, t.get_gives_catalogs())].into_iter().filter(|g| g.0).map(|g| g.1.to_string()).collect();
            MarketRow { name: o.name.as_str().into(), about: o.about.as_str().into(), gives: gives.join(" · ").into(), setup: o.setup, have: own.contains(&o.url) }
        }).collect()));
    }
    pub fn search_market(&self, q: &str) { *self.shop.query.borrow_mut() = q.into(); self.show_market() }
    pub fn filter_market(&self, what: i32) { self.shop.what.set(what); self.ui.global::<Market>().set_what(what); self.show_market() }
    pub fn take_market(self: &Rc<Self>, i: usize) {
        let Some(o) = self.shop.shown.borrow().get(i).and_then(|i| self.shop.all.borrow().get(*i).cloned()) else { return };
        if self.st.borrow().addons.iter().any(|a| a.url == o.url) { return }
        if !o.setup { self.add_addon(&o.url); return }
        // Su página da la dirección ya configurada, que se pega en Addons.
        let t = self.ui.global::<Str>();
        self.say(if crate::extra::open_page(&o.page()) { t.get_market_setup() } else { o.page().into() });
    }
}
