//! Episodios recién estrenados de las series que sigue el usuario, con datos de Cinemeta.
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
