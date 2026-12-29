//! Episodios recién estrenados de las series que sigue el usuario, con datos de Cinemeta.
use crate::store::Store;
use crate::{Error, Result, http, time};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Aired { pub series: String, pub name: String, pub poster: Option<String>, pub season: u32, pub episode: u32, pub at: i64,
    #[serde(default)] pub title: String }
impl Aired { pub fn video(&self) -> String { format!("{}:{}:{}", self.series, self.season, self.episode) } }

/// Últimos episodios emitidos de cada serie. `ids` son de IMDb; los demás se ignoran.
pub async fn fetch(client: &reqwest::Client, ids: &[String]) -> Result<Vec<Aired>> {
    fetch_at(client, "https://v3-cinemeta.strem.io", ids, time::now()).await
}
/// Los de las últimas tres semanas que el perfil no ha visto, solo el último de cada serie.
pub fn recent<'a>(store: &Store, profile: i64, aired: &'a [Aired]) -> Vec<&'a Aired> {
    let since = time::now() - 21 * 86_400;
    let mut seen = std::collections::HashSet::new();
    // Llegan del más reciente al más antiguo.
    aired.iter().filter(|e| e.at > since && seen.insert(e.series.clone()) && !store.progress(profile, &e.video()).ok().flatten().is_some_and(|p| p.watched)).collect()
}
/// De esos, los que aún no se habían avisado; quedan apuntados. Nada la primera vez, para no avisar de golpe de todo lo atrasado.
pub fn untold<'a>(store: &Store, profile: i64, recent: &[&'a Aired]) -> Vec<&'a Aired> {
    let told: Option<Vec<String>> = store.setting(profile, "told-episodes").ok().flatten();
    let fresh: Vec<&Aired> = recent.iter().copied().filter(|e| told.as_ref().is_some_and(|t| !t.contains(&e.video()))).collect();
    if told.is_none() || !fresh.is_empty() { let _ = store.set_setting(profile, "told-episodes", &recent.iter().map(|e| e.video()).collect::<Vec<_>>()); }
    fresh
}
/// Título y detalle de los avisos de todos los perfiles. Los que tienen PIN se quedan fuera: el aviso lo vería cualquiera.
pub async fn unseen(store: &Store, client: &reqwest::Client) -> Result<Vec<(String, String)>> {
    let profiles = store.profiles()?;
    let mut out = Vec::new();
    for p in profiles.iter().filter(|p| !p.locked) {
        let followed = store.followed(p.id)?;
        if followed.is_empty() { continue }
        let aired = fetch(client, &followed.iter().map(|i| i.id.clone()).collect::<Vec<_>>()).await?;
        for e in untold(store, p.id, &recent(store, p.id, &aired)) {
            let name = followed.iter().find(|i| i.id == e.series).map_or(e.name.clone(), |i| i.name.clone());
            let who = if profiles.len() > 1 && !p.name.is_empty() { format!(" · {}", p.name) } else { String::new() };
            out.push((name, format!("{}×{:02}{who}", e.season, e.episode)));
        }
    }
    Ok(out)
}
/// Horas que valen las fechas guardadas de una serie: menos si tiene algo anunciado.
const SOON_AGE: [i64; 2] = [20 * 3600, 4 * 86_400];
/// Episodios anunciados de las series que se siguen, del más próximo al más lejano, desde `since`. Las fechas de cada serie se guardan.
pub async fn upcoming(client: &reqwest::Client, store: &Store, ids: &[String], since: i64) -> Result<Vec<Aired>> {
    upcoming_at(client, "https://v3-cinemeta.strem.io", store, ids, since).await
}
async fn upcoming_at(client: &reqwest::Client, base: &str, store: &Store, ids: &[String], since: i64) -> Result<Vec<Aired>> {
    use futures_util::StreamExt;
    let one = |id: String| async move {
        let key = format!("soon:{id}");
        let saved = store.cached(&key).ok().flatten().and_then(|(b, age)| Some((serde_json::from_str::<Vec<Aired>>(&b).ok()?, age)));
        if let Some((v, age)) = &saved && *age < SOON_AGE[usize::from(v.is_empty())] { return Ok(v.clone()) }
        let got = async {
            let r = client.get(format!("{base}/meta/series/{id}.json")).send().await?;
            if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
            let v: Value = serde_json::from_slice(&http::read_limited(r, 16 << 20).await?)?;
            Ok::<_, Error>(announced(&v["meta"], &id, since))
        }.await;
        match got {
            Ok(v) => { store.save_cache(&key, &serde_json::to_string(&v)?)?; Ok(v) }
            Err(e) => saved.map(|s| s.0).ok_or(e),
        }
    };
    let ids: Vec<String> = ids.iter().filter(|i| i.starts_with("tt") && i[2..].bytes().all(|b| b.is_ascii_digit())).cloned().collect();
    let total = ids.len();
    let found: Vec<Result<Vec<Aired>>> = futures_util::stream::iter(ids.into_iter().map(one)).buffer_unordered(6).collect().await;
    // Que falle una serie no esconde las demás; si fallan todas, no hay red.
    let failed = found.iter().filter(|r| r.is_err()).count();
    if total > 0 && failed == total { return Err(found.into_iter().find_map(std::result::Result::err).unwrap_or(Error::Timeout)) }
    let mut out: Vec<Aired> = found.into_iter().flatten().flatten().filter(|a| a.at >= since).collect();
    out.sort_by(|a, b| (a.at, &a.name, a.season, a.episode).cmp(&(b.at, &b.name, b.season, b.episode)));
    Ok(out)
}
fn announced(m: &Value, id: &str, since: i64) -> Vec<Aired> {
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(String::from);
    m["videos"].as_array().into_iter().flatten().filter_map(|e| {
        let n = |v: &Value| v.as_u64().map(|n| n as u32);
        Some(Aired {
            series: id.into(), name: text(&m["name"])?, poster: text(&m["poster"]), season: n(&e["season"]).filter(|s| *s > 0)?, episode: n(&e["number"]).or(n(&e["episode"]))?,
            at: e["released"].as_str().or(e["firstAired"].as_str()).and_then(time::parse).filter(|t| *t >= since)?, title: text(&e["name"]).or(text(&e["title"])).unwrap_or_default(),
        })
    }).collect()
}
async fn fetch_at(client: &reqwest::Client, base: &str, ids: &[String], now: i64) -> Result<Vec<Aired>> {
    let ids: Vec<&str> = ids.iter().map(String::as_str).filter(|i| i.starts_with("tt") && i[2..].bytes().all(|b| b.is_ascii_digit())).collect();
    let mut out = Vec::new();
    for some in ids.chunks(40) {
        let r = client.get(format!("{base}/catalog/series/last-videos/lastVideosIds={}.json", some.join(","))).send().await?;
        if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
        let v: Value = serde_json::from_slice(&http::read_limited(r, 8 << 20).await?)?;
        for m in v["metasDetailed"].as_array().into_iter().flatten() {
            let s = |k: &str| m[k].as_str().filter(|s| !s.is_empty()).map(String::from);
            let Some(id) = s("id").or(s("imdb_id")).filter(|i| some.contains(&i.as_str())) else { continue };
            for e in m["videos"].as_array().into_iter().flatten() {
                let n = |v: &Value| v.as_u64().map(|n| n as u32);
                let when = e["released"].as_str().or(e["firstAired"].as_str()).and_then(time::parse);
                let (Some(season), Some(episode), Some(at)) = (n(&e["season"]).filter(|s| *s > 0), n(&e["number"]).or(n(&e["episode"])), when) else { continue };
                if at <= now { out.push(Aired { series: id.clone(), name: s("name").unwrap_or_default(), poster: s("poster"), season, episode, at, title: String::new() }) }
            }
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.at));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tells_once() {
        let s = Store::in_memory().unwrap();
        let a = |n| Aired { series: "tt1".into(), name: "X".into(), poster: None, season: 1, episode: n, at: time::now() - 100 + i64::from(n), title: String::new() };
        let first = [a(2), a(1)];
        assert!(untold(&s, 1, &recent(&s, 1, &first)).is_empty());
        let then = [a(3), a(2), a(1)];
        assert_eq!(untold(&s, 1, &recent(&s, 1, &then)).iter().map(|e| e.episode).collect::<Vec<_>>(), [3]);
        assert!(untold(&s, 1, &recent(&s, 1, &then)).is_empty());
    }
    #[tokio::test]
    async fn announces() {
        let (base, log) = http::mock::serve(|path, _| if path.contains("tt2") { (500, String::new()) } else { (200, r#"{"meta":{"name":"X","videos":[
            {"season":1,"number":1,"released":"2026-01-01T00:00:00.000Z"},{"season":1,"number":3,"released":"2026-03-08T00:00:00.000Z"},
            {"season":1,"number":2,"name":"Dos","released":"2026-03-01T00:00:00.000Z"},{"season":0,"number":1,"released":"2026-03-01T00:00:00.000Z"},{"season":1,"number":4}]}}"#.into()) }).await;
        let (s, c, now) = (Store::in_memory().unwrap(), http::client().unwrap(), time::parse("2026-02-01").unwrap());
        let ids = ["tt1".to_string(), "tt2".into(), "kitsu:1".into()];
        for _ in 0..2 {
            let got = upcoming_at(&c, &base, &s, &ids, now).await.unwrap();
            assert_eq!(got.iter().map(|a| (a.video(), a.title.as_str())).collect::<Vec<_>>(), [("tt1:1:2".to_string(), "Dos"), ("tt1:1:3".to_string(), "")]);
        }
        // La segunda vez solo se repite la que falló.
        assert_eq!(log.lock().unwrap().len(), 3);
        assert!(upcoming_at(&c, &base, &s, &ids[1..], now).await.is_err());
    }
    #[tokio::test]
    async fn only_aired() {
        let (base, log) = http::mock::serve(|_, _| (200, r#"{"metasDetailed":[{"id":"tt1","name":"X","videos":[
            {"season":1,"number":1,"firstAired":"2026-01-01T00:00:00.000Z"},{"season":1,"number":2,"firstAired":"2026-01-08T00:00:00.000Z"},
            {"season":1,"number":3,"firstAired":"2027-01-01T00:00:00.000Z"},{"season":0,"number":1,"firstAired":"2026-01-01T00:00:00.000Z"},{"season":1}]}]}"#.into())).await;
        let ids = ["tt1".to_string(), "../x".into(), "kitsu:1".into()];
        let got = fetch_at(&http::client().unwrap(), &base, &ids, time::parse("2026-02-01").unwrap()).await.unwrap();
        assert_eq!(got.iter().map(Aired::video).collect::<Vec<_>>(), ["tt1:1:2", "tt1:1:1"]);
        assert!(log.lock().unwrap()[0].contains("lastVideosIds=tt1.json"));
    }
}
