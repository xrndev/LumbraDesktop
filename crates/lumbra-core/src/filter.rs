//! Filtros y orden de las fuentes según las preferencias del usuario.
use crate::lang::Lang;
use crate::release::{Codec, Hdr, Release, Resolution, Source};
use serde::{Deserialize, Serialize};
use std::cmp::{Ordering, Reverse};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortKey { Cached, Language, Resolution, Source, Hdr, Audio, Size, Seeders }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Por orden de preferencia.
    pub languages: Vec<Lang>,
    /// Oculta las fuentes que declaran idioma y no tienen ninguno de los preferidos.
    pub only_preferred: bool,
    /// Oculta las fuentes cuyos idiomas conocidos están todos en esta lista.
    pub blocked_languages: Vec<Lang>,
    pub min_resolution: Resolution,
    pub max_resolution: Resolution,
    pub blocked_codecs: Vec<Codec>,
    pub allow_cam: bool,
    pub allow_dolby_vision: bool,
    pub max_size: Option<u64>,
    pub only_cached: bool,
    pub sort: Vec<SortKey>,
}
impl Default for Preferences {
    fn default() -> Self {
        use SortKey::{Audio, Cached, Language, Seeders, Size};
        Self {
            languages: vec![], only_preferred: false, blocked_languages: vec![],
            min_resolution: Resolution::Unknown, max_resolution: Resolution::P2160,
            blocked_codecs: vec![], allow_cam: false, allow_dolby_vision: true,
            max_size: None, only_cached: false,
            sort: [Cached, Language, SortKey::Resolution, SortKey::Source, SortKey::Hdr, Audio, Size, Seeders].into(),
        }
    }
}

/// Lo que se necesita saber de una fuente para filtrarla.
pub trait Candidate {
    fn release(&self) -> &Release;
    /// `None` si el servicio no permite saberlo.
    fn cached(&self) -> Option<bool>;
}

impl Preferences {
    pub fn accepts(&self, c: &impl Candidate) -> bool {
        let r = c.release();
        let audio = &r.languages.audio;
        let known = audio.iter().any(|l| *l != Lang::Multi);
        !(self.only_cached && c.cached() == Some(false)
            || !self.allow_cam && r.source == Source::Cam
            || r.resolution != Resolution::Unknown && (r.resolution < self.min_resolution || r.resolution > self.max_resolution)
            || r.codec.is_some_and(|x| self.blocked_codecs.contains(&x))
            // Con HDR10 de respaldo la fuente se ve bien sin Dolby Vision.
            || !self.allow_dolby_vision && r.hdr == [Hdr::DolbyVision]
            || self.max_size.zip(r.size).is_some_and(|(max, s)| s > max)
            || self.only_preferred && known && !audio.iter().any(|l| self.languages.contains(l) || *l == Lang::EspanolSinConfirmar && self.wants_spanish())
            || known && audio.iter().filter(|l| **l != Lang::Multi).all(|l| self.blocked_languages.contains(l)))
    }

    fn wants_spanish(&self) -> bool { self.languages.iter().any(|l| matches!(l, Lang::Castellano | Lang::Latino)) }

    /// 0 es el idioma preferido. "ES?" va detrás de los preferidos si se pide alguna variante de español.
    fn language_rank(&self, r: &Release) -> usize {
        let n = self.languages.len();
        r.languages.audio.iter().map(|l| match self.languages.iter().position(|p| p == l) {
            Some(i) => i,
            None if *l == Lang::EspanolSinConfirmar && self.wants_spanish() => n,
            None if *l == Lang::Multi => n + 1,
            None => n + 3,
        }).min().unwrap_or(n + 2)
    }

    fn compare(&self, a: &impl Candidate, b: &impl Candidate) -> Ordering {
        let (x, y) = (a.release(), b.release());
        // De mayor a menor en todo salvo el idioma.
        fn desc<T: Ord>(a: T, b: T) -> Ordering { b.cmp(&a) }
        let cached = |c: Option<bool>| match c { Some(true) => 2, None => 1, Some(false) => 0 };
        self.sort.iter().map(|k| match k {
            SortKey::Cached => desc(cached(a.cached()), cached(b.cached())),
            SortKey::Language => self.language_rank(x).cmp(&self.language_rank(y)),
            SortKey::Resolution => desc(x.resolution, y.resolution),
            SortKey::Source => desc(x.source, y.source),
            SortKey::Hdr => desc(x.hdr.iter().max(), y.hdr.iter().max()),
            SortKey::Audio => desc(x.audio.iter().max(), y.audio.iter().max()),
            SortKey::Size => desc(x.size, y.size),
            SortKey::Seeders => Reverse(x.seeders).cmp(&Reverse(y.seeders)),
        }).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
    }

    pub fn apply<C: Candidate>(&self, mut items: Vec<C>) -> Vec<C> {
        items.retain(|c| self.accepts(c));
        items.sort_by(|a, b| self.compare(a, b));
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::parse;

    struct S(&'static str, Release, Option<bool>);
    impl Candidate for S {
        fn release(&self) -> &Release { &self.1 }
        fn cached(&self) -> Option<bool> { self.2 }
    }
    fn run(p: &Preferences, items: &[(&'static str, Option<bool>)]) -> Vec<&'static str> {
        p.apply(items.iter().map(|(t, c)| S(t, parse(t, ""), *c)).collect()).iter().map(|s| s.0).collect()
    }

    #[test]
    fn castellano_before_unconfirmed_before_latino() {
        let p = Preferences { languages: vec![Lang::Castellano], ..Default::default() };
        let got = run(&p, &[("A 2160p Latino", None), ("B 1080p Spanish", None), ("C 720p Castellano", None), ("D 2160p", None)]);
        assert_eq!(got, ["C 720p Castellano", "B 1080p Spanish", "D 2160p", "A 2160p Latino"]);
    }

    #[test]
    fn only_preferred_separates_variants() {
        let only = |l| Preferences { languages: vec![l], only_preferred: true, ..Default::default() };
        let items = [("A Latino", None), ("B Castellano", None), ("C Castellano Latino", None), ("D Spanish", None), ("E ENG", None)];
        assert_eq!(run(&only(Lang::Castellano), &items), ["B Castellano", "C Castellano Latino", "D Spanish"]);
        assert_eq!(run(&only(Lang::Latino), &items), ["A Latino", "C Castellano Latino", "D Spanish"]);
    }

    #[test]
    fn blocked_language_keeps_mixed() {
        let p = Preferences { blocked_languages: vec![Lang::Latino], ..Default::default() };
        assert_eq!(run(&p, &[("A Latino", None), ("B DUAL Latino", None), ("C Latino ENG", None)]), ["C Latino ENG"]);
    }

    #[test]
    fn quality_limits() {
        let p = Preferences { max_resolution: Resolution::P1080, max_size: Some(10 << 30), only_cached: true, ..Default::default() };
        let got = run(&p, &[("A 2160p", Some(true)), ("B 1080p 20 GB", Some(true)), ("C 1080p 5 GB", Some(true)), ("D 720p", Some(false)), ("E 720p", None), ("F 1080p HDCAM", Some(true))]);
        assert_eq!(got, ["C 1080p 5 GB", "E 720p"]);
    }
}
