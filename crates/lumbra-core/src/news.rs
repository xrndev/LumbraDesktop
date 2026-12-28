//! Episodios recién estrenados de las series que sigue el usuario, con datos de Cinemeta.
use crate::store::Store;
use crate::{Error, Result, http, time};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Aired { pub series: String, pub name: String, pub poster: Option<String>, pub season: u32, pub episode: u32, pub at: i64 }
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
                if at <= now { out.push(Aired { series: id.clone(), name: s("name").unwrap_or_default(), poster: s("poster"), season, episode, at }) }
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
        let a = |n| Aired { series: "tt1".into(), name: "X".into(), poster: None, season: 1, episode: n, at: time::now() - 100 + i64::from(n) };
        let first = [a(2), a(1)];
        assert!(untold(&s, 1, &recent(&s, 1, &first)).is_empty());
        let then = [a(3), a(2), a(1)];
        assert_eq!(untold(&s, 1, &recent(&s, 1, &then)).iter().map(|e| e.episode).collect::<Vec<_>>(), [3]);
        assert!(untold(&s, 1, &recent(&s, 1, &then)).is_empty());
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
