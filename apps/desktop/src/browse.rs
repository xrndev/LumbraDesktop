//! Explorar: todo el catálogo de una plataforma o de un addon, con filtros.
use crate::app::{App, Place, from_meta, model};
use crate::shelf::{Card, Row};
use crate::*;
use lumbra_core::platforms::{self, Filter, Sort};
use lumbra_core::{Error, addon, time};
use slint::{ComponentHandle, SharedString};
use std::rc::Rc;

/// Catálogo de un addon: solo admite su propio género.
#[derive(Clone)]
struct Origin { url: String, kind: String, id: String, title: String, genres: Vec<String>, genre: Option<String> }

#[derive(Default)]
pub struct Browsing {
    /// Título de una lista cerrada, sin filtros ni más páginas.
    fixed: Option<String>,
    pub filter: Filter, addon: Option<Origin>, pub genres: Vec<(String, String)>,
    cards: Vec<Card>, columns: usize, epoch: u64, busy: bool,
    /// Por dónde seguir; nada al llegar al final.
    next: Option<String>,
    /// Filtro cuyas opciones están abiertas.
    chip: usize,
}

impl Browsing {
    pub fn fixed(title: String, cards: Vec<Card>) -> Self { Self { fixed: Some(title), cards, ..Default::default() } }
}

const SCORES: [Option<u8>; 6] = [None, Some(5), Some(6), Some(7), Some(8), Some(9)];
/// Últimos tres años, y antes por décadas.
fn years() -> Vec<Option<(u32, u32)>> {
    let y = time::date(time::now()).0 as u32;
    let decade = y / 10 * 10;
    [None, Some((y, y)), Some((y - 1, y - 1)), Some((y - 2, y - 2))].into_iter().chain((0..5).map(|i| Some((decade - i * 10, decade - i * 10 + 9)))).chain([Some((1900, decade - 41))]).collect()
}
fn year_name(y: Option<(u32, u32)>, any: &SharedString) -> SharedString {
    match y { None => any.clone(), Some((a, b)) if a == b => a.to_string().into(), Some((1900, b)) => format!("< {}", b + 1).into(), Some((a, b)) => format!("{a}–{b}").into() }
}

impl App {
    /// Abre el catálogo completo de una fila del inicio, o el explorador general.
    pub fn browse_row(self: &Rc<Self>, row: i32) {
        let place = {
            let st = self.st.borrow();
            let Some(title) = st.home.rows.get(row as usize).map(|r| r.title.clone()) else { return };
            // Una fila calculada no tiene más de lo que se ve: se abre en cuadrícula.
            let cards = st.home.rows[row as usize].cards.clone();
            self.feeds(&st).into_iter().find(|f| f.title == title).map(|f| (f.from, title, cards))
        };
        let mut b = Browsing::default();
        match place {
            Some((Place::Platform(p, k), ..)) => {
                b.filter.codes = vec![platforms::PLATFORMS[p].0.into()];
                b.filter.series = match k { 2 => Some(true), 3 => Some(false), _ => None };
                if k == 1 { b.filter.sort = Sort::Newest }
            }
            Some((Place::Kids(p, k), ..)) => { b.filter.codes = vec![platforms::PLATFORMS[p].0.into()]; b.filter.series = Some(k == 0) }
            Some((Place::ForYou, title, cards)) => b = Browsing::fixed(title, cards),
            Some((Place::Addon(url, kind, id), title, _)) => {
                let st = self.st.borrow();
                let genres = st.addons.iter().find(|a| a.url == url).and_then(|a| a.manifest.catalogs.iter().find(|c| c.kind == kind && c.id == id))
                    .and_then(|c| c.extra.iter().find(|e| e.name == "genre")).and_then(|e| e.options.clone()).unwrap_or_default();
                b.addon = Some(Origin { url, kind, id, title, genres: genres.iter().filter_map(|g| g.as_str().map(Into::into)).collect(), genre: None });
            }
            _ => return,
        }
        self.start_browse(b);
        self.show(Page::Browse);
    }
    pub fn start_browse(self: &Rc<Self>, mut b: Browsing) {
        {
            let st = &mut *self.st.borrow_mut();
            b.filter.kids = st.kids;
            b.genres = std::mem::take(&mut st.browsing.genres);
            b.epoch = st.browsing.epoch;
            b.columns = self.ui.get_columns().max(1) as usize;
            st.browsing = b;
        }
        let missing = { let st = self.st.borrow(); st.browsing.genres.is_empty() && st.browsing.addon.is_none() && st.browsing.fixed.is_none() };
        if missing {
            let (http, language) = (self.http.clone(), crate::settings::region(&self.st.borrow().settings.language).1);
            self.task(async move { platforms::genres(&http, language).await }, |a, r| if let Ok(g) = r { a.st.borrow_mut().browsing.genres = g; a.show_chips() });
        }
        self.reload_browse();
    }
    fn reload_browse(self: &Rc<Self>) {
        {
            let st = &mut *self.st.borrow_mut();
            let b = &mut st.browsing;
            b.epoch += 1;
            (b.next, b.busy) = (None, false);
            if b.fixed.is_none() { b.cards.clear() }
            st.browse.set(vec![]);
        }
        let g = self.ui.global::<Browse>();
        g.set_reset(!g.get_reset());
        self.show_chips();
        if self.st.borrow().browsing.fixed.is_some() { g.set_loading(false); self.fill_grid(true); self.refresh_posters(Page::Browse) } else { self.more_browse(true) }
    }
    fn more_browse(self: &Rc<Self>, first: bool) {
        let (epoch, addon, filter, next, loaded) = {
            let b = &mut self.st.borrow_mut().browsing;
            if b.busy || !first && b.next.is_none() { return }
            b.busy = true;
            (b.epoch, b.addon.clone(), b.filter.clone(), b.next.clone(), b.cards.len())
        };
        self.ui.global::<Browse>().set_loading(true);
        let (http, client, region) = (self.http.clone(), self.addon.clone(), crate::settings::region(&self.st.borrow().settings.language));
        let local = addon.is_none();
        self.task(async move {
            let Some(o) = addon else { return platforms::browse(&http, &filter, &region.0, region.1, next.as_deref()).await };
            let skip = loaded.to_string();
            let mut extra = Vec::new();
            if let Some(g) = &o.genre { extra.push(("genre", g.as_str())) }
            if loaded > 0 { extra.push(("skip", &skip)) }
            let v: Vec<addon::Meta> = client.catalog(&o.url, &o.kind, &o.id, &extra).await?;
            let more = (!v.is_empty()).then(|| "skip".to_string());
            Ok::<_, Error>((v, more))
        }, move |a, r| {
            {
                let b = &mut a.st.borrow_mut().browsing;
                if b.epoch != epoch { return }
                b.busy = false;
                match r {
                    Ok((v, next)) => {
                        let known: std::collections::HashSet<String> = b.cards.iter().map(|c| c.id.clone()).collect();
                        let new: Vec<Card> = v.iter().filter(|m| !known.contains(&m.id)).map(|m| Card { local, ..from_meta(m) }).collect();
                        // Un addon que repite lo mismo no tiene más páginas.
                        b.next = next.filter(|_| !local || !v.is_empty()).filter(|_| local || !new.is_empty());
                        b.cards.extend(new);
                    }
                    Err(e) => { note!("explorar: {e}"); b.next = None }
                }
            }
            a.ui.global::<Browse>().set_loading(false);
            a.fill_grid(false);
            a.refresh_posters(Page::Browse);
        });
    }
    /// Reparte las tarjetas en filas. Las filas ya completas se conservan con sus carátulas.
    fn fill_grid(&self, all: bool) {
        let st = &mut *self.st.borrow_mut();
        let n = st.browsing.columns;
        let mut rows = if all { vec![] } else { std::mem::take(&mut st.browse.rows) };
        if rows.last().is_some_and(|r| r.cards.len() < n) { rows.pop(); }
        let done = rows.len() * n;
        rows.extend(st.browsing.cards.get(done..).unwrap_or(&[]).chunks(n).map(|c| Row::new("", c.to_vec())));
        st.browse.set(rows);
    }
    /// Se llama al moverse por la cuadrícula: ajusta las columnas al ancho y pide más al acercarse al final.
    pub fn browse_seen(self: &Rc<Self>, row: i32) {
        let (resize, near) = {
            let b = &mut self.st.borrow_mut().browsing;
            // No el dato de la cuadrícula: al crearse aún no tiene su ancho definitivo.
            let n = self.ui.get_columns().max(1) as usize;
            let resize = b.columns != n;
            b.columns = n;
            (resize, (row as usize + 4) * n > b.cards.len())
        };
        if resize { self.fill_grid(true) }
        if near { self.more_browse(false) }
    }

    fn show_chips(&self) {
        let t = self.ui.global::<Str>();
        let g = self.ui.global::<Browse>();
        let st = self.st.borrow();
        let b = &st.browsing;
        let any = t.get_any();
        let chip = |label: SharedString, value: SharedString| SharedString::from(format!("{label}: {value}"));
        if let Some(title) = &b.fixed { g.set_title(title.as_str().into()); g.set_chips(model(vec![])); return }
        if let Some(o) = &b.addon {
            g.set_title(o.title.as_str().into());
            g.set_chips(model(if o.genres.is_empty() { vec![] } else { vec![chip(t.get_genre(), o.genre.as_deref().map_or(any, Into::into))] }));
            return;
        }
        g.set_title(t.get_explore());
        let f = &b.filter;
        let platform = match f.codes.first() { Some(c) => platforms::PLATFORMS.iter().find(|p| p.0 == c).map_or(any.clone(), |p| p.1.into()), None => any.clone() };
        let genre = f.genre.as_ref().and_then(|c| b.genres.iter().find(|g| g.0 == *c)).map_or(any.clone(), |g| g.1.as_str().into());
        g.set_chips(model(vec![
            chip(t.get_platform(), platform), chip(t.get_kind(), self.kind_name(f.series)), chip(t.get_genre(), genre), chip(t.get_year(), year_name(f.years, &any)),
            chip(t.get_score(), f.score.map_or(any.clone(), |s| format!("★ {s}+").into())), chip(t.get_order(), self.sort_name(f.sort)),
        ]));
    }
    fn kind_name(&self, series: Option<bool>) -> SharedString {
        let t = self.ui.global::<Str>();
        match series { None => t.get_any(), Some(true) => t.get_series(), Some(false) => t.get_movies() }
    }
    fn sort_name(&self, s: Sort) -> SharedString {
        let t = self.ui.global::<Str>();
        match s { Sort::Popular => t.get_popular(), Sort::Score => t.get_score(), Sort::Newest => t.get_newest() }
    }
    /// Abre las opciones de un filtro.
    pub fn open_chip(&self, chip: i32) {
        self.st.borrow_mut().choosing = None;
        let here = self.platforms_here();
        let any = self.ui.global::<Str>().get_any();
        let (names, current): (Vec<SharedString>, usize) = {
            let b = &mut self.st.borrow_mut().browsing;
            b.chip = chip as usize;
            let f = &b.filter;
            let with_any = |v: Vec<SharedString>| std::iter::once(any.clone()).chain(v).collect::<Vec<_>>();
            if let Some(o) = &b.addon {
                (with_any(o.genres.iter().map(|g| g.as_str().into()).collect()), o.genre.as_ref().and_then(|c| o.genres.iter().position(|g| g == c)).map_or(0, |i| i + 1))
            } else { match chip {
                0 => (with_any(here.iter().map(|i| platforms::PLATFORMS[*i].1.into()).collect()), f.codes.first().and_then(|c| here.iter().position(|i| platforms::PLATFORMS[*i].0 == c)).map_or(0, |i| i + 1)),
                1 => ([None, Some(true), Some(false)].map(|k| self.kind_name(k)).into(), match f.series { None => 0, Some(true) => 1, Some(false) => 2 }),
                2 => (with_any(b.genres.iter().map(|g| g.1.as_str().into()).collect()), f.genre.as_ref().and_then(|c| b.genres.iter().position(|g| g.0 == *c)).map_or(0, |i| i + 1)),
                3 => { let y = years(); (y.iter().map(|y| year_name(*y, &any)).collect(), y.iter().position(|y| *y == f.years).unwrap_or(0)) }
                4 => (SCORES.iter().map(|s| s.map_or(any.clone(), |s| format!("★ {s}+").into())).collect(), SCORES.iter().position(|s| *s == f.score).unwrap_or(0)),
                _ => ([Sort::Popular, Sort::Score, Sort::Newest].map(|s| self.sort_name(s)).into(), f.sort as usize),
            } }
        };
        let g = self.ui.global::<Browse>();
        g.set_options(model(names));
        g.set_current(current as i32);
        g.set_open(true);
    }
    pub fn choose_option(self: &Rc<Self>, i: i32) {
        self.ui.global::<Browse>().set_open(false);
        let i = i.max(0) as usize;
        let setting = self.st.borrow_mut().choosing.take();
        if let Some(key) = setting { self.choose_setting(key, i); return }
        let here = self.platforms_here();
        {
            let b = &mut self.st.borrow_mut().browsing;
            let f = &mut b.filter;
            if let Some(o) = &mut b.addon { o.genre = i.checked_sub(1).and_then(|i| o.genres.get(i).cloned()) }
            else { match b.chip {
                0 => f.codes = i.checked_sub(1).and_then(|i| here.get(i)).map(|i| platforms::PLATFORMS[*i].0.to_string()).into_iter().collect(),
                1 => f.series = [None, Some(true), Some(false)][i.min(2)],
                2 => f.genre = i.checked_sub(1).and_then(|i| b.genres.get(i)).map(|g| g.0.clone()),
                3 => f.years = years().get(i).copied().flatten(),
                4 => f.score = SCORES[i.min(5)],
                _ => f.sort = [Sort::Popular, Sort::Score, Sort::Newest][i.min(2)],
            } }
        }
        self.reload_browse();
    }

    // ---- Plataformas del inicio ----
    /// Las que hay en el país del usuario y las que ya tuviera elegidas.
    fn platforms_here(&self) -> Vec<usize> {
        let st = self.st.borrow();
        let mut v: Vec<usize> = platforms::available(&crate::settings::region(&st.settings.language).0).collect();
        for i in st.settings.services.iter().filter_map(|c| platforms::position(c)) { if !v.contains(&i) { v.push(i) } }
        v
    }
    pub fn show_services(&self) {
        let here = self.platforms_here();
        self.ui.global::<Services>().set_home(false);
        let st = self.st.borrow();
        let on = &st.settings.services;
        let row = |i: usize, has| ListRow { id: i as i32, name: platforms::PLATFORMS[i].1.into(), count: 0, has };
        let mut rows: Vec<ListRow> = on.iter().filter_map(|c| platforms::position(c)).map(|i| row(i, true)).collect();
        rows.extend(here.into_iter().filter(|i| !on.iter().any(|c| c == platforms::PLATFORMS[*i].0)).map(|i| row(i, false)));
        self.ui.global::<Services>().set_rows(model(rows));
    }
    pub fn toggle_service(self: &Rc<Self>, id: i32) {
        if self.ui.global::<Services>().get_home() { self.toggle_row(id as usize); return }
        {
            let on = &mut self.st.borrow_mut().settings.services;
            let code = platforms::PLATFORMS[id as usize].0;
            if on.iter().any(|c| c == code) { on.retain(|c| c != code) } else { on.push(code.into()) }
        }
        self.save_settings();
        self.show_services();
    }
    pub fn move_service(self: &Rc<Self>, id: i32, by: i32) {
        if self.ui.global::<Services>().get_home() { self.move_row(id as usize, by); return }
        {
            let on = &mut self.st.borrow_mut().settings.services;
            let code = platforms::PLATFORMS[id as usize].0;
            let Some(i) = on.iter().position(|c| c == code) else { return };
            let to = (i as i32 + by).clamp(0, on.len() as i32 - 1) as usize;
            on.swap(i, to);
        }
        self.save_settings();
        self.show_services();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn year_options() {
        let any = SharedString::from("Todos");
        assert_eq!([None, Some((2026, 2026)), Some((2010, 2019)), Some((1900, 1979))].map(|y| year_name(y, &any).to_string()), ["Todos", "2026", "2010–2019", "< 1980"]);
        // Las décadas no dejan huecos.
        let y: Vec<_> = years().into_iter().flatten().skip(3).collect();
        assert!(y.windows(2).all(|w| w[0].0 == w[1].1 + 1), "{y:?}");
    }
}
