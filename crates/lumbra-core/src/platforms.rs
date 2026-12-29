//! Catálogos de las plataformas de pago, con datos públicos de JustWatch para cada país.
use crate::addon::Meta;
use crate::{Error, Result, http};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Código en JustWatch, nombre y países donde está. Sin países, en todos; con "-" delante, en todos menos esos.
/// El orden es el de importancia: las primeras que haya en el país son las que se ven de entrada.
pub const PLATFORMS: [(&str, &str, &str); 54] = [
    ("nfx", "Netflix", ""), ("mxx", "HBO Max", "-CA IN JP KR ZA"), ("jhs", "JioHotstar", "IN"), ("hlu", "Hulu", "US JP"), ("sst", "SkyShowtime", "ES PT NL PL SE NO DK FI CZ HU RO BG HR SI SK RS"),
    ("crv", "Crave", "CA"), ("stn", "Stan", "AU"), ("unx", "U-NEXT", "JP"), ("atp", "Apple TV", ""), ("prv", "Prime Video", "-US GB DE AT JP"), ("amp", "Prime Video", "US GB DE AT JP"), ("dnp", "Disney+", "-IN"),
    ("mp9", "Movistar Plus+", "ES"), ("fil", "Filmin", "ES PT"), ("flx", "FlixOlé", "ES"), ("rtv", "RTVE Play", "ES"), ("atr", "Atresplayer", "ES"),
    ("pct", "Peacock", "US"), ("ppe", "Paramount+", "US"), ("pmp", "Paramount+", "GB IE FR DE AT CH IT BR MX AR CL CO PE CA AU"), ("acp", "AMC+", "US CA AU NZ"), ("tbv", "Tubi", "US GB MX CA AU"),
    ("bbc", "BBC iPlayer", "GB"), ("itv", "ITVX", "GB"), ("al4", "Channel 4", "GB IE"), ("myf", "5", "GB"),
    ("cpd", "Canal+", "FR AT CH NL CZ"), ("art", "Arte", "ES GB IE FR DE AT CH IT PL"), ("sxp", "M6+", "FR"),
    ("jyn", "Joyn", "DE AT"), ("sko", "WOW", "DE AT"), ("rps", "RTL+", "DE AT"), ("dem", "ARD Mediathek", "DE"),
    ("ntv", "Now", "GB IE IT"), ("msp", "Mediaset Infinity", "IT"), ("rai", "RaiPlay", "IT"), ("tvi", "Timvision", "IT"),
    ("rtp", "RTP Play", "PT"), ("gop", "Globoplay", "BR"), ("lke", "Looke", "BR"), ("vix", "ViX", "US MX AR CL CO PE"), ("mvp", "Movistar TV", "AR CL CO PE"), ("dtg", "DGO", "MX AR CL CO PE"),
    ("vip", "Viaplay", "NL SE NO DK FI"), ("vil", "Videoland", "NL"), ("npo", "NPO Start", "NL"), ("plp", "Player", "PL"), ("cpr", "Canal+", "PL"),
    ("exn", "Exxen", "TR"), ("snl", "SonyLIV", "IN"), ("zee", "ZEE5", "IN AU"), ("aba", "ABEMA", "JP"), ("mbi", "MUBI", ""), ("cru", "Crunchyroll", "-JP"),
];
/// Puestos en `PLATFORMS` de las que hay en un país.
pub fn available(country: &str) -> impl Iterator<Item = usize> {
    (0..PLATFORMS.len()).filter(move |i| { let c = PLATFORMS[*i].2; c.is_empty() || match c.strip_prefix('-') { Some(no) => !no.split(' ').any(|x| x == country), None => c.split(' ').any(|x| x == country) } })
}
/// Las que se ven si el usuario no elige otras.
pub fn defaults(country: &str) -> Vec<String> { available(country).take(4).map(|i| PLATFORMS[i].0.into()).collect() }
pub fn position(code: &str) -> Option<usize> { PLATFORMS.iter().position(|p| p.0 == code) }

/// Filas de cada plataforma, en el orden en que las devuelve `fetch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind { Week, New, Series, Movies }
impl Kind { pub const ALL: [Self; 4] = [Self::Week, Self::New, Self::Series, Self::Movies]; }

const URL: &str = "https://apis.justwatch.com/graphql";
const QUERY: &str = r#"query L($c: Country!, $l: Language!, $p: [String!]) {
  weekMovies: streamingCharts(country: $c, first: 10, filter: {packages: $p, objectType: MOVIE, category: WEEKLY_POPULARITY_SAME_CONTENT_TYPE}) { edges { node { ...T } } }
  weekShows: streamingCharts(country: $c, first: 10, filter: {packages: $p, objectType: SHOW, category: WEEKLY_POPULARITY_SAME_CONTENT_TYPE}) { edges { node { ...T } } }
  new: newTitles(country: $c, first: 60, filter: {packages: $p}) { edges { node { ...T ... on Season { show { ...T } } } } }
  shows: popularTitles(country: $c, first: 40, sortBy: POPULAR, filter: {packages: $p, objectTypes: [SHOW]}) { edges { node { ...T } } }
  movies: popularTitles(country: $c, first: 40, sortBy: POPULAR, filter: {packages: $p, objectTypes: [MOVIE]}) { edges { node { ...T } } }
}
fragment T on MovieOrShow { objectType content(country: $c, language: $l) { title shortDescription originalReleaseYear posterUrl scoring { imdbScore } backdrops { backdropUrl } externalIds { imdbId tmdbId } } }"#;
const BROWSE: &str = r#"query B($c: Country!, $l: Language!, $f: TitleFilter, $s: PopularTitlesSorting!, $a: String) {
  popularTitles(country: $c, first: 60, after: $a, sortBy: $s, filter: $f) { pageInfo { endCursor hasNextPage } edges { node {
    objectType content(country: $c, language: $l) { title shortDescription originalReleaseYear posterUrl ageCertification scoring { imdbScore } backdrops { backdropUrl } externalIds { imdbId tmdbId } } } } }
}"#;

const FIND: &str = r#"query F($c: Country!, $l: Language!, $f: TitleFilter) {
  popularTitles(country: $c, first: 10, filter: $f) { edges { node { id content(country: $c, language: $l) { externalIds { imdbId } } } } }
}"#;
const DETAILS: &str = r#"query D($i: ID!, $c: Country!, $l: Language!) { node(id: $i) {
  ... on MovieOrShow { content(country: $c, language: $l) { shortDescription scoring { imdbScore } credits { role name characterName } genres { shortName translation(language: $l) } }
    similarTitlesV2(country: $c, first: 30) { edges { node { objectType content(country: $c, language: $l) { title shortDescription originalReleaseYear posterUrl ageCertification scoring { imdbScore } genres { shortName } backdrops { backdropUrl } externalIds { imdbId tmdbId } } } } } }
  ... on Show { seasons { episodes { content(country: $c, language: $l) { title shortDescription seasonNumber episodeNumber } } } }
} }"#;

/// Lo que falta en la ficha de los addons, en el idioma del usuario.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Details {
    pub overview: String,
    /// Temporada, número, título y sinopsis.
    pub episodes: Vec<(u32, u32, String, String)>,
    pub similar: Vec<Similar>,
    /// Código y nombre.
    #[serde(default)] pub genres: Vec<(String, String)>,
    /// Nota de IMDb.
    #[serde(default)] pub rating: Option<String>,
    /// Actores y sus personajes, los principales primero.
    #[serde(default)] pub cast: Vec<(String, String)>,
}
/// Actores que se guardan de cada obra.
pub const CAST: usize = 24;
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Similar { pub id: String, pub kind: String, pub name: String, pub poster: Option<String>, pub background: Option<String>, pub year: String, pub overview: String, pub kids: bool,
    /// Códigos de sus géneros.
    #[serde(default)] pub genres: Vec<String>, #[serde(default)] pub rating: Option<String> }
impl Similar {
    pub fn meta(&self) -> Meta { Meta { id: self.id.clone(), kind: self.kind.clone(), name: self.name.clone(), poster: self.poster.clone(), background: self.background.clone(), description: Some(self.overview.clone()), release_info: Some(self.year.clone()), imdb_rating: self.rating.clone(), ..Default::default() } }
}

/// Se busca por título y se confirma con el id de IMDb.
pub async fn details(client: &reqwest::Client, imdb: &str, names: &[&str], series: bool, country: &str, language: &str) -> Result<Details> {
    details_at(client, URL, imdb, names, series, country, language).await
}
async fn details_at(client: &reqwest::Client, url: &str, imdb: &str, names: &[&str], series: bool, country: &str, language: &str) -> Result<Details> {
    let mut id = None;
    for name in names.iter().enumerate().filter(|(i, n)| !n.is_empty() && !names[..*i].contains(n)).map(|(_, n)| n) {
        let f = json!({ "searchQuery": name, "objectTypes": [if series { "SHOW" } else { "MOVIE" }] });
        let v = post(client, url, &json!({ "query": FIND, "variables": { "c": country, "l": language, "f": f } })).await?;
        id = v["data"]["popularTitles"]["edges"].as_array().into_iter().flatten().find(|e| e["node"]["content"]["externalIds"]["imdbId"] == imdb).and_then(|e| e["node"]["id"].as_str().map(String::from));
        if id.is_some() { break }
    }
    let v = post(client, url, &json!({ "query": DETAILS, "variables": { "i": id.ok_or(Error::NoVideo)?, "c": country, "l": language } })).await?;
    let node = &v["data"]["node"];
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_string();
    let episodes = node["seasons"].as_array().into_iter().flatten().flat_map(|s| s["episodes"].as_array().into_iter().flatten()).filter_map(|e| {
        let c = &e["content"];
        Some((c["seasonNumber"].as_u64()? as u32, c["episodeNumber"].as_u64()? as u32, text(&c["title"]), text(&c["shortDescription"])))
    }).collect();
    let similar = node["similarTitlesV2"]["edges"].as_array().into_iter().flatten().filter_map(|e| {
        let m = title(&e["node"])?;
        Some(Similar { genres: e["node"]["content"]["genres"].as_array().into_iter().flatten().filter_map(|g| g["shortName"].as_str().map(Into::into)).collect(), kids: suitable(e["node"]["content"]["ageCertification"].as_str().unwrap_or(""), country), id: m.id, kind: m.kind, name: m.name, rating: m.imdb_rating, poster: m.poster, background: m.background, year: m.release_info.unwrap_or_default(), overview: m.description.unwrap_or_default() })
    }).collect();
    let genres = node["content"]["genres"].as_array().into_iter().flatten().filter_map(|g| Some((g["shortName"].as_str()?.into(), g["translation"].as_str()?.into()))).collect();
    let mut cast: Vec<(String, String)> = Vec::new();
    for c in node["content"]["credits"].as_array().into_iter().flatten().filter(|c| c["role"] == "ACTOR") {
        let name = text(&c["name"]);
        if !name.is_empty() && cast.len() < CAST && !cast.iter().any(|x| x.0 == name) { cast.push((name, text(&c["characterName"]))) }
    }
    Ok(Details { overview: text(&node["content"]["shortDescription"]), episodes, similar, genres, rating: score(&node["content"]), cast })
}

/// Semana y media: las series en emisión van sumando episodios.
const AGE: i64 = 7 * 86_400;
/// Lo mismo, pero lo ya pedido hace poco se lee del disco.
pub async fn saved_details(client: &reqwest::Client, store: &crate::store::Store, imdb: &str, names: &[&str], series: bool, country: &str, language: &str) -> Result<Details> {
    let key = format!("details:{country}:{language}:{imdb}");
    let saved = store.cached(&key)?.and_then(|(b, age)| Some((serde_json::from_str::<Details>(&b).ok()?, age)));
    // Las guardadas por versiones anteriores no tienen géneros o reparto.
    if let Some((d, age)) = &saved && *age < if d.genres.is_empty() || d.cast.is_empty() { 86_400 } else { AGE } { return Ok(d.clone()) }
    match details(client, imdb, names, series, country, language).await {
        Ok(d) => {
            store.save_cache(&key, &serde_json::to_string(&d)?)?;
            if let Some(r) = &d.rating { store.save_cache(&format!("rating:{imdb}"), r)? }
            Ok(d)
        }
        // Lo guardado, aunque sea viejo, es mejor que nada.
        Err(e) => saved.map(|s| s.0).ok_or(e),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort { #[default] Popular, Score, Newest }

/// Lo que se pide al explorar el catálogo. Lo que falta no filtra.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    pub codes: Vec<String>, pub series: Option<bool>, pub genre: Option<String>, pub years: Option<(u32, u32)>,
    pub score: Option<u8>, pub sort: Sort, pub query: Option<String>,
    /// Solo cine y series para niños.
    pub kids: bool,
}

/// Una página del catálogo y por dónde seguir.
pub async fn browse(client: &reqwest::Client, f: &Filter, country: &str, language: &str, after: Option<&str>) -> Result<(Vec<Meta>, Option<String>)> {
    browse_at(client, URL, f, country, language, after).await
}
async fn browse_at(client: &reqwest::Client, url: &str, f: &Filter, country: &str, language: &str, after: Option<&str>) -> Result<(Vec<Meta>, Option<String>)> {
    let mut filter = json!({ "objectTypes": match f.series { Some(true) => vec!["SHOW"], Some(false) => vec!["MOVIE"], None => vec!["SHOW", "MOVIE"] } });
    if !f.codes.is_empty() { filter["packages"] = json!(f.codes) }
    if f.kids { filter["genres"] = json!(f.genre.as_ref().map_or(vec!["fml", "ani"], |g| vec![g.as_str()])) } else if let Some(g) = &f.genre { filter["genres"] = json!([g]) }
    if let Some((min, max)) = f.years { filter["releaseYear"] = json!({ "min": min, "max": max }) }
    if let Some(s) = f.score { filter["imdbScore"] = json!({ "min": s }) }
    if let Some(q) = &f.query { filter["searchQuery"] = json!(q) }
    let sort = match f.sort { Sort::Popular => "POPULAR", Sort::Score => "IMDB_SCORE", Sort::Newest => "RELEASE_YEAR" };
    let v = post(client, url, &json!({ "query": BROWSE, "variables": { "c": country, "l": language, "f": filter, "s": sort, "a": after } })).await?;
    let page = &v["data"]["popularTitles"];
    if page.is_null() && let Some(e) = v["errors"][0]["message"].as_str() { return Err(Error::Service(e.into())) }
    let mut seen = HashSet::new();
    let found = page["edges"].as_array().into_iter().flatten()
        .filter(|e| !f.kids || suitable(e["node"]["content"]["ageCertification"].as_str().unwrap_or(""), country))
        .filter_map(|e| title(&e["node"])).filter(|m| seen.insert(m.id.clone())).collect();
    let info = &page["pageInfo"];
    Ok((found, info["endCursor"].as_str().filter(|_| info["hasNextPage"] == true).map(Into::into)))
}
/// Edad recomendada para el modo infantil. Sin calificación, no pasa.
fn suitable(age: &str, country: &str) -> bool {
    match age {
        "TP" | "APTA" | "AL" | "ATP" | "0" | "6" | "7" | "U" | "T" | "L" | "TV-Y" | "TV-Y7" | "TV-G" => true,
        "G" => country == "US",
        // "Apta" en España; en otros países es para adultos.
        "A" => country == "ES",
        _ => false,
    }
}
/// Géneros, como código y nombre en el idioma pedido.
pub async fn genres(client: &reqwest::Client, language: &str) -> Result<Vec<(String, String)>> {
    let v = post(client, URL, &json!({ "query": "query G($l: Language!) { genres { shortName translation(language: $l) } }", "variables": { "l": language } })).await?;
    let mut out: Vec<(String, String)> = v["data"]["genres"].as_array().into_iter().flatten().filter_map(|g| Some((g["shortName"].as_str()?.into(), g["translation"].as_str()?.into()))).collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(out)
}
async fn post(client: &reqwest::Client, url: &str, body: &Value) -> Result<Value> {
    let r = client.post(url).json(body).send().await?;
    if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
    Ok(serde_json::from_slice(&http::read_limited(r, 4 << 20).await?)?)
}

/// Las cuatro filas de una plataforma. `country` es como `ES` y `language` como `es`.
pub async fn fetch(client: &reqwest::Client, code: &str, country: &str, language: &str) -> Result<[Vec<Meta>; 4]> {
    fetch_at(client, URL, code, country, language).await
}

async fn fetch_at(client: &reqwest::Client, url: &str, code: &str, country: &str, language: &str) -> Result<[Vec<Meta>; 4]> {
    let v = post(client, url, &json!({ "query": QUERY, "variables": { "c": country, "l": language, "p": [code] } })).await?;
    let row = |k: &str| {
        let mut seen = HashSet::new();
        v["data"][k]["edges"].as_array().into_iter().flatten().filter_map(|e| title(&e["node"])).filter(|m| seen.insert(m.id.clone())).collect::<Vec<_>>()
    };
    // El ranking va por separado para películas y series: se alternan por puesto.
    let (mut movies, mut shows) = (row("weekMovies").into_iter(), row("weekShows").into_iter());
    let mut week = Vec::new();
    loop {
        let pair = [shows.next(), movies.next()];
        if pair.iter().all(Option::is_none) { break }
        week.extend(pair.into_iter().flatten());
    }
    let out = [week, row("new"), row("shows"), row("movies")];
    if out.iter().all(Vec::is_empty) && let Some(e) = v["errors"][0]["message"].as_str() { return Err(Error::Service(e.into())) }
    Ok(out)
}

fn score(content: &Value) -> Option<String> { content["scoring"]["imdbScore"].as_f64().filter(|n| *n > 0.0).map(|n| format!("{n:.1}")) }
fn title(node: &Value) -> Option<Meta> {
    // Las novedades de una serie llegan como temporada.
    let t = if node["show"].is_object() { &node["show"] } else { node };
    let c = &t["content"];
    let s = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(String::from);
    let image = |v: &Value, size: &str| s(v).filter(|p| p.starts_with('/')).map(|p| format!("https://images.justwatch.com{}", p.replace("{profile}", size).replace("{format}", "jpg")));
    Some(Meta {
        // Sin id de IMDb ningún addon encontraría la obra.
        id: s(&c["externalIds"]["imdbId"]).filter(|i| i.starts_with("tt"))?,
        kind: if t["objectType"] == "SHOW" { "series" } else { "movie" }.into(),
        name: s(&c["title"])?,
        poster: image(&c["posterUrl"], "s332"),
        background: image(&c["backdrops"][0]["backdropUrl"], "s1440"),
        description: s(&c["shortDescription"]),
        release_info: c["originalReleaseYear"].as_u64().map(|y| y.to_string()),
        imdb_rating: score(c),
        tmdb_id: c["externalIds"]["tmdbId"].as_str().and_then(|i| i.parse().ok()),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn by_country() {
        let codes: HashSet<_> = PLATFORMS.iter().map(|p| p.0).collect();
        assert_eq!(codes.len(), PLATFORMS.len());
        assert_eq!([defaults("ES"), defaults("US"), defaults("IN"), defaults("XX")], [["nfx", "mxx", "sst", "atp"], ["nfx", "mxx", "hlu", "atp"], ["nfx", "jhs", "atp", "prv"], ["nfx", "mxx", "atp", "prv"]].map(|v| v.map(String::from).to_vec()));
        // Nunca dos veces el mismo nombre en un país.
        for c in ["ES", "US", "GB", "DE", "FR", "IT", "BR", "MX", "NL", "PL", "JP", "IN", "AU", "CA", "XX"] {
            let names: Vec<_> = available(c).map(|i| PLATFORMS[i].1).collect();
            assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len(), "{c}");
        }
    }
    fn node(kind: &str, id: &str) -> Value {
        json!({ "objectType": kind, "content": { "title": id, "originalReleaseYear": 2026, "posterUrl": "/poster/1/{profile}/x.{format}", "backdrops": [], "externalIds": { "imdbId": id, "tmdbId": "7" } } })
    }
    #[tokio::test]
    async fn builds_rows() {
        let edges = |v: Vec<Value>| json!({ "edges": v.into_iter().map(|n| json!({ "node": n })).collect::<Vec<_>>() });
        let body = json!({ "data": {
            "weekMovies": edges(vec![node("MOVIE", "tt1"), node("MOVIE", "tt2")]), "weekShows": edges(vec![node("SHOW", "tt3")]),
            // Dos temporadas de la misma serie son una sola ficha; sin IMDb se descarta.
            "new": edges(vec![json!({ "show": node("SHOW", "tt4") }), json!({ "show": node("SHOW", "tt4") }), node("MOVIE", "")]),
            "shows": null, "movies": edges(vec![]) } }).to_string();
        let (base, _) = http::mock::serve(move |_, _| (200, body.clone())).await;
        let r = fetch_at(&http::client().unwrap(), &base, "nfx", "ES", "es").await.unwrap();
        let ids = |i: usize| r[i].iter().map(|m| m.id.as_str()).collect::<Vec<_>>();
        assert_eq!((ids(0), ids(1), ids(2)), (vec!["tt3", "tt1", "tt2"], vec!["tt4"], vec![]));
        assert_eq!((r[0][0].kind.as_str(), r[0][1].kind.as_str(), r[0][0].tmdb_id), ("series", "movie", Some(7)));
        assert_eq!(r[0][0].poster.as_deref(), Some("https://images.justwatch.com/poster/1/s332/x.jpg"));
    }
    #[tokio::test]
    async fn details_are_confirmed_by_id() {
        let (base, log) = http::mock::serve(|_, body| (200, if body.contains("query F") {
            json!({ "data": { "popularTitles": { "edges": [{ "node": { "id": "ts1", "content": { "externalIds": { "imdbId": "tt9" } } } }, { "node": { "id": "ts2", "content": { "externalIds": { "imdbId": if body.contains("Original") { "tt5" } else { "tt8" } } } } }] } } })
        } else {
            json!({ "data": { "node": { "content": { "shortDescription": " Hola ", "scoring": { "imdbScore": 8.0 }, "credits": [{ "role": "DIRECTOR", "name": "Dina" }, { "role": "ACTOR", "name": "Ana", "characterName": "Lía" }, { "role": "ACTOR", "name": "Ana", "characterName": "Otra" }, { "role": "ACTOR", "name": "Bea", "characterName": null }] }, "similarTitlesV2": { "edges": [{ "node": node("SHOW", "tt3") }, { "node": node("SHOW", "") }] },
                "seasons": [{ "episodes": [{ "content": { "title": "Piloto", "shortDescription": null, "seasonNumber": 1, "episodeNumber": 1 } }, { "content": null }] }] } } })
        }.to_string())).await;
        let c = http::client().unwrap();
        let d = details_at(&c, &base, "tt5", &["Traducido", "Traducido", "Original"], true, "ES", "es").await.unwrap();
        assert_eq!((d.overview.as_str(), d.episodes, d.similar.len()), ("Hola", vec![(1, 1, "Piloto".to_string(), String::new())], 1));
        assert_eq!((d.rating.as_deref(), d.cast), (Some("8.0"), vec![("Ana".to_string(), "Lía".to_string()), ("Bea".to_string(), String::new())]));
        // Dos búsquedas, sin repetir el título, y la ficha.
        assert_eq!(log.lock().unwrap().len(), 3);
        assert!(log.lock().unwrap()[2].contains(r#""i":"ts2""#));
        assert!(details_at(&c, &base, "tt7", &["X"], true, "ES", "es").await.is_err());
    }
    #[tokio::test]
    async fn browses_for_kids() {
        let with = |id: &str, age: &str| { let mut n = node("MOVIE", id); n["content"]["ageCertification"] = json!(age); json!({ "node": n }) };
        let body = json!({ "data": { "popularTitles": { "pageInfo": { "endCursor": "Mw==", "hasNextPage": true }, "edges": [with("tt1", "TP"), with("tt2", "16"), with("tt3", ""), with("tt4", "A")] } } }).to_string();
        let (base, log) = http::mock::serve(move |_, _| (200, body.clone())).await;
        let f = Filter { codes: vec!["nfx".into()], series: Some(false), years: Some((1990, 1999)), score: Some(7), kids: true, ..Default::default() };
        let c = http::client().unwrap();
        let (found, next) = browse_at(&c, &base, &f, "ES", "es", None).await.unwrap();
        assert_eq!((found.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), next.as_deref()), (vec!["tt1", "tt4"], Some("Mw==")));
        assert_eq!(browse_at(&c, &base, &f, "IN", "en", next.as_deref()).await.unwrap().0.len(), 1);
        let sent = log.lock().unwrap()[0].clone();
        assert!(sent.contains(r#""genres":["fml","ani"]"#) && sent.contains(r#""releaseYear":{"max":1999,"min":1990}"#) && sent.contains(r#""imdbScore":{"min":7}"#));
    }
    #[tokio::test]
    async fn reports_service_errors() {
        let (base, _) = http::mock::serve(|_, _| (200, r#"{"data":null,"errors":[{"message":"no"}]}"#.into())).await;
        assert!(matches!(fetch_at(&http::client().unwrap(), &base, "nfx", "ES", "es").await, Err(Error::Service(_))));
    }
}
