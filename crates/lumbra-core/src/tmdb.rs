//! Fichas localizadas de TMDB a partir de un id de IMDb. Necesita la clave gratuita del usuario.
use crate::{Error, Result, http};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Localized { pub id: String, pub title: String, pub overview: String }

pub async fn find(client: &reqwest::Client, key: &str, imdb: &str, series: bool, language: &str) -> Result<Localized> {
    find_at(client, "https://api.themoviedb.org/3", key, imdb, series, language).await
}

async fn find_at(client: &reqwest::Client, base: &str, key: &str, imdb: &str, series: bool, language: &str) -> Result<Localized> {
    if !imdb.starts_with("tt") || !imdb.bytes().all(|b| b.is_ascii_alphanumeric()) { return Err(Error::NoVideo) }
    let q = client.get(format!("{base}/find/{imdb}")).query(&[("external_source", "imdb_id"), ("language", language)]);
    // Las claves v4 son un token largo; las v3 van en la consulta.
    let q = if key.len() > 40 { q.bearer_auth(key) } else { q.query(&[("api_key", key)]) };
    let r = q.send().await?;
    match r.status().as_u16() { 200 => {} 401 => return Err(Error::Unauthorized), s => return Err(Error::Status(s)) }
    let v: Value = serde_json::from_slice(&http::read_limited(r, 1 << 20).await?)?;
    let (list, name) = if series { ("tv_results", "name") } else { ("movie_results", "title") };
    let hit = &v[list][0];
    let s = |k: &str| hit[k].as_str().unwrap_or("").to_string();
    Ok(Localized { id: hit["id"].as_u64().ok_or(Error::NoVideo)?.to_string(), title: s(name), overview: s("overview") })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn finds_localized() {
        let (base, log) = http::mock::serve(|_, _| (200, r#"{"movie_results":[{"id":603,"title":"Matrix","overview":"Hola"}],"tv_results":[]}"#.into())).await;
        let c = http::client().unwrap();
        assert_eq!(find_at(&c, &base, "k", "tt0133093", false, "es-ES").await.unwrap(), Localized { id: "603".into(), title: "Matrix".into(), overview: "Hola".into() });
        assert!(find_at(&c, &base, "k", "tt0133093", true, "es-ES").await.is_err());
        assert!(find_at(&c, &base, "k", "../x", false, "es-ES").await.is_err());
        assert!(log.lock().unwrap()[0].contains("language=es-ES&api_key=k"));
    }
}
