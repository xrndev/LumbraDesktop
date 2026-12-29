//! Sagas de cine: la fila del inicio y el botón de la ficha.
use crate::app::{App, Feed};
use crate::browse::Browsing;
use crate::shelf::{Card, Row};
use crate::{Page, settings};
use lumbra_core::sagas::{self, Saga};
use lumbra_core::{Error, time};
use std::rc::Rc;

/// Tipo de las carátulas que abren una saga en vez de una obra.
pub const KIND: &str = "saga";
const AGE: i64 = 20 * 86_400;

fn today() -> String { time::iso(time::now())[..10].into() }
/// En Wikidata muchos nombres empiezan en minúscula.
fn capital(s: &str) -> String { let mut c = s.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect()) }
pub fn cards(s: &Saga) -> Vec<Card> {
    s.parts.iter().map(|p| Card { id: p.id.clone(), kind: if p.series { "series" } else { "movie" }.into(), name: p.name.clone(), year: p.year.clone(), poster: Some(sagas::poster(&p.id)), ..Default::default() }).collect()
}

impl App {
    pub fn load_sagas(self: &Rc<Self>, slot: usize, epoch: u64, f: Feed) {
        let stored = self.store.cached(&f.key).ok().flatten().and_then(|(b, age)| Some((serde_json::from_str::<Vec<Saga>>(&b).ok()?, age)));
        let fresh = stored.as_ref().is_some_and(|s| s.1 < AGE);
        if let Some((v, _)) = stored { self.fill_sagas(slot, epoch, &f.title, v) }
        if fresh { return }
        let (http, store, language) = (self.http.clone(), self.store.clone(), settings::region(&self.st.borrow().settings.language).1);
        self.task(async move {
            let v = sagas::known(&http, language, &today()).await?;
            if !v.is_empty() { store.save_cache(&f.key, &serde_json::to_string(&v)?)?; }
            Ok::<_, Error>((v, f.title))
        }, move |a, r| match r { Ok((v, title)) => a.fill_sagas(slot, epoch, &title, v), Err(e) => note!("sagas: {e}") });
    }
    fn fill_sagas(self: &Rc<Self>, slot: usize, epoch: u64, title: &str, v: Vec<Saga>) {
        let cards = v.iter().map(|s| Card { id: s.id.clone(), kind: KIND.into(), name: capital(&s.name), label: Some(format!("{} · {}", capital(&s.name), s.parts.len())), poster: s.parts.first().map(|p| sagas::poster(&p.id)), ..Default::default() }).collect();
        self.st.borrow_mut().sagas = v;
        self.put_row(slot, epoch, Row::new(title, cards));
    }
    pub fn open_saga(self: &Rc<Self>, id: &str) {
        let Some((name, cards)) = self.st.borrow().sagas.iter().find(|s| s.id == id).map(|s| (capital(&s.name), cards(s))) else { return };
        self.start_browse(Browsing::fixed(name, cards.into_iter().map(|c| self.rated(c)).collect()));
        self.show(Page::Browse);
    }
    /// ¿Es parte de una saga la película de la ficha?
    pub fn find_saga(self: &Rc<Self>, epoch: u64) {
        let (id, language) = {
            let st = self.st.borrow();
            let Some(o) = st.open.as_ref().filter(|o| !st.kids && o.meta.kind == "movie" && o.meta.id.starts_with("tt")) else { return };
            (o.meta.id.clone(), settings::region(&st.settings.language).1)
        };
        let (http, store) = (self.http.clone(), self.store.clone());
        self.task(async move {
            let key = format!("saga:{language}:{id}");
            if let Some((b, age)) = store.cached(&key)? && age < AGE && let Ok(s) = serde_json::from_str::<Saga>(&b) { return Ok(s) }
            let s = sagas::of(&http, &id, language, &today()).await?;
            store.save_cache(&key, &serde_json::to_string(&s)?)?;
            Ok::<_, Error>(s)
        }, move |a, r| match r {
            Ok(s) if s.parts.len() > 1 => {
                { let st = &mut *a.st.borrow_mut(); if st.detail_epoch != epoch { return } let Some(o) = &mut st.open else { return }; o.saga = Saga { name: capital(&s.name), ..s }; }
                if a.page() == Page::Details { a.show_extras() }
            }
            Ok(_) => {}
            Err(e) => note!("saga: {e}"),
        });
    }
}
