//! Cabeceras, resúmenes y créditos: de los capítulos del archivo o de bases de datos públicas.
use crate::{Error, Result, http};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind { Recap, Intro, Credits }
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment { pub kind: Kind, pub start: f64, pub end: f64 }

/// Tramos marcados en los capítulos, como título e inicio en segundos.
pub fn from_chapters(chapters: &[(String, f64)], duration: f64) -> Vec<Segment> {
    let kind = |t: &str| {
        let t = t.trim().to_lowercase();
        let any = |w: &[&str]| w.iter().any(|w| t == *w || t.starts_with(&format!("{w} ")) || t.ends_with(&format!(" {w}")));
        // Antes que la cabecera: "Générique de fin" también empieza por "générique".
        if any(&["générique de fin"]) { return Some(Kind::Credits) }
        if any(&["recap", "previously", "resumen", "anteriormente", "résumé", "rückblick", "riassunto", "resumo"]) { Some(Kind::Recap) }
        else if any(&["intro", "opening", "op", "cabecera", "introducción", "introduction", "opening credits", "générique", "vorspann", "sigla", "abertura", "title sequence", "main titles"]) { Some(Kind::Intro) }
        else if any(&["credits", "end credits", "ending", "ed", "outro", "créditos", "closing credits", "abspann", "titoli di coda"]) { Some(Kind::Credits) }
        else { None }
    };
    let found = chapters.iter().enumerate().filter_map(|(i, (t, start))| {
        Some(Segment { kind: kind(t)?, start: *start, end: chapters.get(i + 1).map_or(duration, |c| c.1) })
    }).collect();
    sane(found, duration)
}

/// Descarta tiempos imposibles: los datos los envían usuarios y pueden ser de otra versión del vídeo.
pub fn sane(found: Vec<Segment>, duration: f64) -> Vec<Segment> {
    found.into_iter().filter_map(|mut s| {
        if duration > 0.0 { s.end = s.end.min(duration) }
        let length = s.end - s.start;
        let ok = s.start >= 0.0 && length >= 5.0 && match s.kind {
            Kind::Credits => duration <= 0.0 || s.start > duration * 0.5,
            _ => length <= 300.0 && (duration <= 0.0 || s.start < duration * 0.5),
        };
        ok.then_some(s)
    }).collect()
}

/// Añade a `found` los tipos de tramo que le falten.
pub fn complete(mut found: Vec<Segment>, more: Vec<Segment>) -> Vec<Segment> {
    let missing: Vec<Segment> = more.into_iter().filter(|m| !found.iter().any(|f| f.kind == m.kind)).collect();
    found.extend(missing);
    found
}

/// Tiempos de un episodio en TheIntroDB, completados con los de IntroDB: a menudo cada una tiene solo una parte.
pub async fn fetch(client: &reqwest::Client, imdb: &str, tmdb: Option<u64>, season: u32, episode: u32, duration: f64) -> Result<Vec<Segment>> {
    fetch_at(client, "https://api.theintrodb.org/v2/media", "https://api.introdb.app/segments", imdb, tmdb, (season, episode), duration).await
}
async fn fetch_at(client: &reqwest::Client, first: &str, second: &str, imdb: &str, tmdb: Option<u64>, (season, episode): (u32, u32), duration: f64) -> Result<Vec<Segment>> {
    let get = async |url: &str, key: &str, id: String| -> Result<Value> {
        let r = client.get(url).query(&[(key, id), ("season", season.to_string()), ("episode", episode.to_string())]).send().await?;
        if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
        Ok(serde_json::from_slice(&http::read_limited(r, 256 << 10).await?)?)
    };
    let read = |v: &Value| {
        let mut out = Vec::new();
        for (name, kind) in [("recap", Kind::Recap), ("intro", Kind::Intro), ("credits", Kind::Credits), ("outro", Kind::Credits)] {
            // Un sitio manda una lista y el otro un solo tramo.
            let one = std::slice::from_ref(&v[name]);
            for s in v[name].as_array().map_or(one, |a| a.as_slice()).iter().filter(|s| s.is_object()) {
                let ms = |k: &str| s[k].as_f64().map(|v| v / 1000.0);
                let (start, end) = (ms("start_ms"), ms("end_ms"));
                if start.is_none() && end.is_none() { continue }
                out.push(Segment { kind, start: start.unwrap_or(0.0), end: end.unwrap_or(f64::MAX) });
            }
        }
        out
    };
    let one = async { match tmdb { Some(id) => get(first, "tmdb_id", id.to_string()).await.map(|v| read(&v)), None => Ok(vec![]) } };
    let two = async { if imdb.starts_with("tt") { get(second, "imdb_id", imdb.into()).await.map(|v| read(&v)) } else { Ok(vec![]) } };
    let (one, two) = futures_util::future::join(one, two).await;
    // Se limpian antes de juntarlos: un tramo vacío no debe tapar el bueno de la otra.
    let clean = |r: &Result<Vec<Segment>>| sane(r.as_ref().cloned().unwrap_or_default(), duration);
    let found = complete(clean(&one), clean(&two));
    match two { Err(e) if found.is_empty() && !matches!(e, Error::Status(404)) => Err(e), _ => Ok(found) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chapters() {
        let c = |t: &str, s| (t.to_string(), s);
        let got = from_chapters(&[c("Previously on", 0.0), c("Chapter 2", 40.0), c("Opening", 100.0), c("Part A", 190.0), c("End Credits", 1300.0)], 1400.0);
        assert_eq!(got, [Segment { kind: Kind::Recap, start: 0.0, end: 40.0 }, Segment { kind: Kind::Intro, start: 100.0, end: 190.0 }, Segment { kind: Kind::Credits, start: 1300.0, end: 1400.0 }]);
        // "Operación" no es "op", y una cabecera de diez minutos no es creíble.
        assert!(from_chapters(&[c("Operación", 0.0), c("Intro", 60.0)], 700.0).is_empty());
    }
    #[tokio::test]
    async fn joins_both() {
        // La primera manda un resumen vacío y créditos al principio, que no valen; la segunda tiene los buenos.
        let (a, _) = http::mock::serve(|_, _| (200, r#"{"intro":[{"start_ms":90000,"end_ms":150000}],"recap":[{"start_ms":0,"end_ms":0}],"credits":[{"start_ms":0,"end_ms":null}]}"#.into())).await;
        let (b, _) = http::mock::serve(|_, _| (200, r#"{"intro":{"start_ms":1000,"end_ms":9000},"recap":{"start_ms":2000,"end_ms":80000}}"#.into())).await;
        let got = fetch_at(&http::client().unwrap(), &a, &b, "tt1", Some(5), (1, 2), 3000.0).await.unwrap();
        assert_eq!(got, [Segment { kind: Kind::Intro, start: 90.0, end: 150.0 }, Segment { kind: Kind::Recap, start: 2.0, end: 80.0 }]);
    }
    #[tokio::test]
    async fn falls_back() {
        let (a, _) = http::mock::serve(|_, _| (404, "{}".into())).await;
        let (b, log) = http::mock::serve(|_, _| (200, r#"{"intro":null,"outro":{"start_ms":3631500,"end_ms":3699500}}"#.into())).await;
        let c = http::client().unwrap();
        assert_eq!(fetch_at(&c, &a, &b, "tt1", Some(5), (1, 2), 0.0).await.unwrap(), [Segment { kind: Kind::Credits, start: 3631.5, end: 3699.5 }]);
        assert!(log.lock().unwrap()[0].contains("imdb_id=tt1&season=1&episode=2"));
        let (a, _) = http::mock::serve(|_, _| (200, r#"{"intro":[{"start_ms":null,"end_ms":90000}],"credits":[{"start_ms":3630210,"end_ms":null}]}"#.into())).await;
        let got = fetch_at(&c, &a, &b, "tt1", Some(5), (1, 2), 3700.0).await.unwrap();
        assert_eq!(got.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), [(0.0, 90.0), (3630.21, 3700.0)]);
    }
}
