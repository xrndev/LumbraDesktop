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
        if any(&["recap", "previously", "resumen"]) { Some(Kind::Recap) }
        else if any(&["intro", "opening", "op", "cabecera", "opening credits", "title sequence", "main titles"]) { Some(Kind::Intro) }
        else if any(&["credits", "end credits", "ending", "ed", "outro", "créditos", "closing credits"]) { Some(Kind::Credits) }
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

/// Tiempos de un episodio en TheIntroDB y, si no lo tiene, en IntroDB.
pub async fn fetch(client: &reqwest::Client, imdb: &str, tmdb: Option<u64>, season: u32, episode: u32) -> Result<Vec<Segment>> {
    fetch_at(client, "https://api.theintrodb.org/v2/media", "https://api.introdb.app/segments", imdb, tmdb, season, episode).await
}
async fn fetch_at(client: &reqwest::Client, first: &str, second: &str, imdb: &str, tmdb: Option<u64>, season: u32, episode: u32) -> Result<Vec<Segment>> {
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
    if let Some(id) = tmdb && let Ok(v) = get(first, "tmdb_id", id.to_string()).await {
        let found = read(&v);
        if !found.is_empty() { return Ok(found) }
    }
    if !imdb.starts_with("tt") { return Ok(vec![]) }
    match get(second, "imdb_id", imdb.into()).await { Ok(v) => Ok(read(&v)), Err(Error::Status(404)) => Ok(vec![]), Err(e) => Err(e) }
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
    async fn falls_back() {
        let (a, _) = http::mock::serve(|_, _| (404, "{}".into())).await;
        let (b, log) = http::mock::serve(|_, _| (200, r#"{"intro":null,"outro":{"start_ms":3631500,"end_ms":3699500}}"#.into())).await;
        let c = http::client().unwrap();
        assert_eq!(fetch_at(&c, &a, &b, "tt1", Some(5), 1, 2).await.unwrap(), [Segment { kind: Kind::Credits, start: 3631.5, end: 3699.5 }]);
        assert!(log.lock().unwrap()[0].contains("imdb_id=tt1&season=1&episode=2"));
        let (a, _) = http::mock::serve(|_, _| (200, r#"{"intro":[{"start_ms":null,"end_ms":90000}],"credits":[{"start_ms":3630210,"end_ms":null}]}"#.into())).await;
        let got = sane(fetch_at(&c, &a, &b, "tt1", Some(5), 1, 2).await.unwrap(), 3700.0);
        assert_eq!(got.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), [(0.0, 90.0), (3630.21, 3700.0)]);
    }
}
