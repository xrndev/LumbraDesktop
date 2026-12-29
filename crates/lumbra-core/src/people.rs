//! Actores: sus fotos y el resto de su cine y sus series. Con los datos abiertos de Wikidata y, para las series, de TVmaze.
use crate::addon::Meta;
use crate::{Error, Result, http};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Person { pub name: String, pub works: Vec<Work> }
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Work { pub id: String, pub name: String, pub year: String, pub series: bool }
impl Work {
    pub fn meta(&self) -> Meta {
        Meta {
            id: self.id.clone(), kind: if self.series { "series" } else { "movie" }.into(), name: self.name.clone(), release_info: Some(self.year.clone()).filter(|y| !y.is_empty()),
            poster: Some(format!("https://images.metahub.space/poster/medium/{}/img", self.id)), background: Some(format!("https://images.metahub.space/background/medium/{}/img", self.id)), ..Default::default()
        }
    }
}

// Clases de Wikidata. Lo que no es ni cine ni serie (galas, videojuegos, episodios sueltos) se descarta.
const FILM: [&str; 14] = ["Q11424", "Q24869", "Q506240", "Q202866", "Q29168811", "Q20650540", "Q93204", "Q24862", "Q229390", "Q17517379", "Q18011172", "Q226730", "Q31235", "Q52162262"];
const SERIES: [&str; 10] = ["Q5398426", "Q1259759", "Q581714", "Q117467246", "Q63952888", "Q526877", "Q15416", "Q3464665", "Q21664088", "Q1667921"];

/// La persona más conocida que encaja con `q`. Nada si no es el nombre de nadie del cine.
pub async fn find(client: &reqwest::Client, q: &str, language: &str) -> Result<Option<Person>> {
    find_at(client, "https://www.wikidata.org/w/api.php", "https://query.wikidata.org/sparql", q, language).await
}
async fn ask(client: &reqwest::Client, url: &str, query: &[(&str, &str)]) -> Result<Value> {
    let r = client.get(url).query(query).header("accept", "application/json").send().await?;
    if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
    Ok(serde_json::from_slice(&http::read_limited(r, 4 << 20).await?)?)
}
async fn find_at(client: &reqwest::Client, search: &str, query: &str, q: &str, language: &str) -> Result<Option<Person>> {
    let language = if language.len() == 2 && language.bytes().all(|b| b.is_ascii_lowercase()) { language } else { "en" };
    let v = ask(client, search, &[("action", "wbsearchentities"), ("format", "json"), ("type", "item"), ("limit", "15"), ("language", language), ("uselang", language), ("search", q)]).await?;
    let names: HashMap<&str, &str> = v["search"].as_array().into_iter().flatten()
        .filter_map(|e| Some((e["id"].as_str().filter(|i| i.starts_with('Q') && i[1..].bytes().all(|b| b.is_ascii_digit()))?, e["label"].as_str()?))).collect();
    if names.is_empty() { return Ok(None) }
    let ids = names.keys().map(|i| format!("wd:{i}")).collect::<Vec<_>>().join(" ");
    let sparql = format!(r#"SELECT ?p ?f ?i ?n (SAMPLE(?a) AS ?own) (SAMPLE(?b) AS ?other) (GROUP_CONCAT(DISTINCT STRAFTER(STR(?t),"entity/")) AS ?ts) (MIN(?d) AS ?y) WHERE {{
        VALUES ?p {{ {ids} }} {{ ?f wdt:P161 ?p }} UNION {{ ?f wdt:P57 ?p }} ?f wdt:P345 ?i; wikibase:sitelinks ?n; wdt:P31 ?t.
        OPTIONAL {{ ?f wdt:P577|wdt:P580 ?d }} OPTIONAL {{ ?f rdfs:label ?a FILTER(LANG(?a)="{language}") }} OPTIONAL {{ ?f rdfs:label ?b FILTER(LANG(?b)="en" || LANG(?b)="mul") }}
        }} GROUP BY ?p ?f ?i ?n ORDER BY DESC(?n) LIMIT 150"#);
    let v = ask(client, query, &[("format", "json"), ("query", &sparql)]).await?;
    let mut all: HashMap<&str, (u64, Vec<Work>)> = HashMap::new();
    for b in v["results"]["bindings"].as_array().into_iter().flatten() {
        let s = |k: &str| b[k]["value"].as_str().filter(|s| !s.is_empty());
        let (Some(person), Some(id), Some(name)) = (s("p").and_then(|p| p.rsplit('/').next()), s("i").filter(|i| i.starts_with("tt")), s("own").or(s("other"))) else { continue };
        let types: Vec<&str> = s("ts").unwrap_or("").split(' ').collect();
        let series = types.iter().any(|t| SERIES.contains(t));
        if !series && !types.iter().any(|t| FILM.contains(t)) { continue }
        let one = all.entry(person).or_default();
        // Cuántas Wikipedias hablan de sus obras: así se elige a la persona más conocida.
        one.0 += s("n").and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        if one.1.len() < 40 && !one.1.iter().any(|w| w.id == id) { one.1.push(Work { id: id.into(), name: name.into(), year: s("y").and_then(|y| y.get(..4)).unwrap_or("").into(), series }) }
    }
    Ok(all.into_iter().max_by_key(|(_, p)| p.0).and_then(|(id, p)| Some(Person { name: (*names.get(id)?).into(), works: p.1 })))
}

// ---- Reparto ----
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Actor { pub name: String, pub role: String, pub photo: Option<String> }

/// Actores de una obra con su foto. `known`: nombres y personajes que ya se saben, en su orden.
pub async fn cast(client: &reqwest::Client, store: &crate::store::Store, imdb: &str, series: bool, known: &[(String, String)]) -> Result<Vec<Actor>> {
    let key = format!("faces:{imdb}");
    let saved = store.cached(&key)?.and_then(|(b, age)| Some((serde_json::from_str::<Vec<Actor>>(&b).ok()?, age)));
    if let Some((v, age)) = &saved && *age < if v.is_empty() { 86_400 } else { 30 * 86_400 } { return Ok(merge(known, v)) }
    let r = faces(client, "https://api.tvmaze.com", "https://query.wikidata.org/sparql", imdb, series).await;
    match r {
        Ok(v) => { store.save_cache(&key, &serde_json::to_string(&v)?)?; Ok(merge(known, &v)) }
        Err(e) => match saved { Some((v, _)) => Ok(merge(known, &v)), None if known.is_empty() => Err(e), None => Ok(merge(known, &[])) },
    }
}
fn plain(name: &str) -> String { name.chars().map(crate::lang::fold).filter(|c| c.is_alphanumeric()).collect() }
/// Manda el orden de `known`; si no se sabe nada, vale lo encontrado con las fotos.
fn merge(known: &[(String, String)], found: &[Actor]) -> Vec<Actor> {
    if known.is_empty() { return found.iter().take(crate::platforms::CAST).cloned().collect() }
    known.iter().map(|(name, role)| {
        let same = found.iter().find(|f| plain(&f.name) == plain(name));
        Actor { name: name.clone(), role: if role.is_empty() { same.map(|s| s.role.clone()).unwrap_or_default() } else { role.clone() }, photo: same.and_then(|s| s.photo.clone()) }
    }).collect()
}
async fn faces(client: &reqwest::Client, maze: &str, query: &str, imdb: &str, series: bool) -> Result<Vec<Actor>> {
    if !imdb.starts_with("tt") || !imdb[2..].bytes().all(|b| b.is_ascii_digit()) { return Ok(vec![]) }
    let (a, b) = futures_util::future::join(async { if series { from_maze(client, maze, imdb).await } else { Ok(vec![]) } }, from_wikidata(client, query, imdb)).await;
    let failed = a.is_err() || b.is_err();
    let (mut out, other) = (a.unwrap_or_default(), b.unwrap_or_default());
    // Con un servicio caído y nada del otro no se guarda un reparto vacío.
    if failed && out.is_empty() && other.is_empty() { return Err(Error::NoVideo) }
    for o in other {
        match out.iter_mut().find(|x| plain(&x.name) == plain(&o.name)) { Some(x) => if x.photo.is_none() { x.photo = o.photo }, None => out.push(o) }
    }
    Ok(out)
}
async fn from_maze(client: &reqwest::Client, base: &str, imdb: &str) -> Result<Vec<Actor>> {
    let show = match ask(client, &format!("{base}/lookup/shows"), &[("imdb", imdb)]).await { Err(Error::Status(404)) => return Ok(vec![]), r => r? };
    let Some(id) = show["id"].as_u64() else { return Ok(vec![]) };
    let v = ask(client, &format!("{base}/shows/{id}/cast"), &[]).await?;
    let mut out: Vec<Actor> = Vec::new();
    for c in v.as_array().into_iter().flatten() {
        let Some(name) = c["person"]["name"].as_str() else { continue };
        if out.iter().any(|a| a.name == name) { continue }
        out.push(Actor { name: name.into(), role: c["character"]["name"].as_str().unwrap_or("").into(), photo: c["person"]["image"]["medium"].as_str().filter(|u| u.starts_with("https://")).map(Into::into) });
    }
    Ok(out)
}
async fn from_wikidata(client: &reqwest::Client, query: &str, imdb: &str) -> Result<Vec<Actor>> {
    // Los nombres propios van a veces sin idioma ("mul").
    let sparql = format!(r#"SELECT ?p (SAMPLE(?n) AS ?name) (SAMPLE(?m) AS ?mul) (SAMPLE(?i) AS ?image) WHERE {{ ?f wdt:P345 "{imdb}"; wdt:P161 ?p. OPTIONAL {{ ?p rdfs:label ?n FILTER(LANG(?n)="en") }} OPTIONAL {{ ?p rdfs:label ?m FILTER(LANG(?m)="mul") }} OPTIONAL {{ ?p wdt:P18 ?i }} }} GROUP BY ?p LIMIT 60"#);
    let v = ask(client, query, &[("format", "json"), ("query", &sparql)]).await?;
    Ok(v["results"]["bindings"].as_array().into_iter().flatten().filter_map(|b| {
        let s = |k: &str| b[k]["value"].as_str().filter(|s| !s.is_empty());
        let photo = s("image").and_then(|i| i.split_once("/Special:FilePath/")).map(|(_, n)| format!("https://commons.wikimedia.org/wiki/Special:FilePath/{n}?width=250"));
        Some(Actor { name: s("name").or(s("mul"))?.into(), role: String::new(), photo })
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cast_with_photos() {
        let (maze, _) = http::mock::serve(|path, _| (200, if path.contains("lookup") { r#"{"id":7}"#.into() } else {
            r#"[{"person":{"name":"Ana Pérez","image":{"medium":"https://m/ana.jpg"}},"character":{"name":"Lía"}},{"person":{"name":"Bo Li","image":null},"character":{"name":"Rey"}}]"#.into() })).await;
        let (wiki, _) = http::mock::serve(|_, _| (200, r#"{"results":{"bindings":[{"name":{"value":"Bo Li"},"image":{"value":"http://commons.wikimedia.org/wiki/Special:FilePath/Bo%20Li.jpg"}},{"mul":{"value":"Cam"}}]}}"#.into())).await;
        let c = http::client().unwrap();
        let v = faces(&c, &maze, &wiki, "tt1", true).await.unwrap();
        assert_eq!(v.iter().map(|a| (a.name.as_str(), a.photo.as_deref())).collect::<Vec<_>>(), [("Ana Pérez", Some("https://m/ana.jpg")), ("Bo Li", Some("https://commons.wikimedia.org/wiki/Special:FilePath/Bo%20Li.jpg?width=250")), ("Cam", None)]);
        // Manda el orden de quien sabe el personaje, aunque escriba el nombre sin tildes.
        let m = merge(&[("Bo Li".into(), "Jefe".into()), ("Ana Perez".into(), String::new()), ("Zoe".into(), String::new())], &v);
        assert_eq!(m.iter().map(|a| (a.name.as_str(), a.role.as_str(), a.photo.is_some())).collect::<Vec<_>>(), [("Bo Li", "Jefe", true), ("Ana Perez", "Lía", true), ("Zoe", "", false)]);
        assert_eq!(merge(&[], &v).len(), 3);
        assert!(faces(&c, &maze, &wiki, "tt1\" }", true).await.unwrap().is_empty());
    }
    #[tokio::test]
    async fn best_known() {
        let (search, _) = http::mock::serve(|_, _| (200, r#"{"search":[{"id":"Q1","label":"Ana Poco"},{"id":"Q2","label":"Ana Mucho"},{"id":"Q3) }","label":"x"}]}"#.into())).await;
        let row = |p: &str, id: &str, n: u32, t: &str| serde_json::json!({ "p": { "value": format!("http://www.wikidata.org/entity/{p}") }, "i": { "value": id }, "n": { "value": n.to_string() }, "own": { "value": id }, "ts": { "value": t }, "y": { "value": "2012-10-23T00:00:00Z" } });
        let body = serde_json::json!({ "results": { "bindings": [row("Q2", "tt1", 50, "Q11424"), row("Q1", "tt2", 9, "Q11424"), row("Q2", "tt3", 8, "Q5398426 Q1"), row("Q2", "tt4", 7, "Q7889"), row("Q2", "nm5", 7, "Q11424")] } }).to_string();
        let (query, log) = http::mock::serve(move |_, _| (200, body.clone())).await;
        let p = find_at(&http::client().unwrap(), &search, &query, "ana", "es").await.unwrap().unwrap();
        assert_eq!((p.name.as_str(), p.works.iter().map(|w| (w.id.as_str(), w.series, w.year.as_str())).collect::<Vec<_>>()), ("Ana Mucho", vec![("tt1", false, "2012"), ("tt3", true, "2012")]));
        // Nada de lo que llega del buscador se cuela en la consulta.
        assert!(!log.lock().unwrap()[0].contains("Q3"));
        let (none, _) = http::mock::serve(|_, _| (200, r#"{"search":[]}"#.into())).await;
        assert_eq!(find_at(&http::client().unwrap(), &none, &query, "zzz", "es").await.unwrap(), None);
    }
}
