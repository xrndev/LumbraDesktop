//! Banderas de los idiomas de una fuente: dibujos de circle-flags (MIT) en `banderas`, con el nombre de `Lang::label`.
use crate::Flag;
use lumbra_core::lang::Lang;
use slint::{Image, ModelRc};
use std::cell::RefCell;
use std::collections::HashMap;

macro_rules! drawings { ($($n:literal)*) => { &[$(($n, include_bytes!(concat!("../banderas/", $n, ".svg")))),*] } }
const DRAWINGS: &[(&str, &[u8])] = drawings!("es" "lat" "en" "pt" "pt-br" "fr" "it" "de" "ja" "ko" "zh" "ru" "hi" "ar" "tr" "pl" "nl" "sv" "da" "no" "fi" "is" "el" "cs" "sk" "hu" "ro" "bg"
    "hr" "sr" "sl" "bs" "mk" "sq" "uk" "lt" "lv" "et" "he" "fa" "th" "vi" "id" "ms" "tl" "ta" "te" "ml" "kn" "bn" "mr" "pa" "ur" "ca" "eu" "gl");
/// Las que caben sin tapar lo demás; del resto se dice cuántas son.
const MAX: usize = 6;

/// El español sin aclarar lleva la de España.
fn drawing(l: Lang) -> Option<&'static [u8]> {
    let n = if l == Lang::EspanolSinConfirmar { Lang::Castellano } else { l }.label().to_lowercase();
    DRAWINGS.iter().find(|d| d.0 == n).map(|d| d.1)
}

/// «Multi» no tiene bandera: sale con sus letras.
pub fn flag(l: Lang, preferred: &[Lang]) -> Flag {
    thread_local!(static READY: RefCell<HashMap<Lang, Image>> = RefCell::default());
    let image = READY.with(|r| r.borrow_mut().entry(l).or_insert_with(|| drawing(l).and_then(|d| Image::load_from_svg_data(d).ok()).unwrap_or_default()).clone());
    // El punyabí comparte bandera con el hindi.
    let text = if drawing(l).is_none() || l == Lang::Punjabi { l.label() } else { "" };
    Flag { image, text: text.into(), name: l.name().into(), mine: preferred.contains(&l) }
}
/// La de una pista, que ya lleva escrito el idioma: solo si tiene dibujo.
pub fn mark(l: Option<Lang>) -> ModelRc<Flag> { crate::app::model(l.filter(|l| drawing(*l).is_some()).map(|l| Flag { text: "".into(), ..flag(l, &[]) }).into_iter().collect()) }
/// Primero los idiomas preferidos.
pub fn flags(list: &[Lang], preferred: &[Lang]) -> ModelRc<Flag> {
    // La de España sale una sola vez.
    let mut all: Vec<Lang> = list.iter().copied().filter(|l| *l != Lang::EspanolSinConfirmar || !list.contains(&Lang::Castellano)).collect();
    all.sort_by_key(|l| preferred.iter().position(|p| p == l).unwrap_or(usize::MAX));
    let mut out: Vec<Flag> = all.iter().take(MAX).map(|l| flag(*l, preferred)).collect();
    if all.len() > MAX { out.push(Flag { text: format!("+{}", all.len() - MAX).into(), ..Default::default() }) }
    crate::app::model(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_language_has_its_flag() {
        for l in Lang::all() { assert!(drawing(l).is_some(), "{}", l.label()) }
        assert!(drawing(Lang::Multi).is_none());
        assert_eq!(drawing(Lang::EspanolSinConfirmar), drawing(Lang::Castellano));
        use slint::Model;
        let count = |v: &[Lang]| flags(v, &[]).row_count();
        assert_eq!((count(&[Lang::Castellano, Lang::EspanolSinConfirmar]), count(&[Lang::EspanolSinConfirmar]), count(&[Lang::Latino, Lang::Castellano])), (1, 1, 2));
        assert_ne!(drawing(Lang::Castellano), drawing(Lang::Latino));
        assert!(Image::load_from_svg_data(drawing(Lang::Latino).unwrap()).is_ok());
    }
}
