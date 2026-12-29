//! «Seguir viendo» para el widget de Android y la portada de Android TV: se deja escrito en la carpeta `widget` de los datos, y Java lo pinta.
use crate::{Page, app::App};
use crate::shelf::Card;
use slint::ComponentHandle;
use std::rc::Rc;

const SIZE: (u32, u32) = (240, 360);
const MAX: u32 = 4;

/// Sin saltos ni tabuladores, que separan los datos.
fn clean(s: &str) -> String { s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect() }
/// Lo que se pasa de vuelta al pulsar: perfil, obra, tipo, carátula y título.
fn line(profile: i64, c: &Card) -> String { format!("{profile}\t{}\t{}\t{}\t{}", clean(&c.id), clean(&c.kind), clean(c.poster.as_deref().unwrap_or("")), clean(&c.name)) }
fn parse(s: &str) -> Option<(i64, Card)> {
    let mut p = s.splitn(5, '\t');
    let profile = p.next()?.parse().ok()?;
    let (id, kind, poster, name) = (p.next()?, p.next()?, p.next()?, p.next()?);
    Some((profile, Card { id: id.into(), kind: kind.into(), poster: Some(poster.to_string()).filter(|p| !p.is_empty()), name: name.into(), ..Default::default() }))
}

impl App {
    pub fn write_widget(self: &Rc<Self>) {
        if crate::device::DEVICE.get().is_none() && !cfg!(feature = "guion") { return }
        let profile = self.st.borrow().profile;
        // Lo de un perfil con PIN no se enseña fuera de la aplicación.
        let secret = self.store.profiles().unwrap_or_default().iter().any(|p| p.id == profile && p.locked);
        let seen = if secret { vec![] } else { self.store.continue_watching(profile, MAX).unwrap_or_default() };
        let all: Vec<Card> = seen.iter().map(crate::app::from_progress).collect();
        let t = self.ui.global::<crate::Str>();
        let mut text = format!("{}\n{}\n", clean(&t.get_continue_watching()), clean(&t.get_widget_empty()));
        let ms = |s: f64| (s * 1000.0) as i64;
        for (c, p) in all.iter().zip(&seen) { text += &format!("{}\t{}\t{}\t{}\t{}\n", (c.progress * 100.0) as i32, if p.watched { 0 } else { ms(p.position) }, ms(p.duration), clean(&c.name), line(profile, c)) }
        if *self.widget.borrow() == text { return }
        self.widget.replace(text.clone());
        let (dir, images) = (self.dir.join("widget"), self.images());
        self.task(async move {
            tokio::fs::create_dir_all(&dir).await?;
            for (i, c) in all.iter().enumerate() {
                let path = dir.join(format!("{i}.jpg"));
                let Some(b) = images.load(c.poster.as_deref().unwrap_or(""), SIZE.0, SIZE.1).await.ok() else { let _ = tokio::fs::remove_file(&path).await; continue };
                let mut jpg = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 88).encode(b.as_bytes(), b.width(), b.height(), image::ExtendedColorType::Rgb8).map_err(std::io::Error::other)?;
                tokio::fs::write(&path, jpg).await?;
            }
            tokio::fs::write(dir.join("lista.txt"), text).await
        }, |_, r: std::io::Result<()>| match r { Ok(()) => crate::device::widget(), Err(e) => note!("widget: {e}") });
    }
    /// Lo pulsado en el widget, en el perfil de quien lo estaba viendo.
    pub fn open_wanted(self: &Rc<Self>) {
        let Some((profile, card)) = crate::device::wanted().and_then(|l| parse(&l)) else { return };
        if !self.store.profiles().unwrap_or_default().iter().any(|p| p.id == profile && !p.locked) { return }
        if self.page() == Page::Player { self.close_player() }
        let other = { let st = self.st.borrow(); st.profile != profile || st.locked };
        if other { self.enter(profile) }
        self.open_item(card);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let c = Card { id: "tt1".into(), kind: "series".into(), name: "Uno\ty dos".into(), ..Default::default() };
        let (p, back) = parse(&line(3, &c)).unwrap();
        assert_eq!((p, back.id.as_str(), back.kind.as_str(), back.poster, back.name.as_str()), (3, "tt1", "series", None, "Uno y dos"));
        assert!(parse("x\ttt1").is_none());
    }
}
