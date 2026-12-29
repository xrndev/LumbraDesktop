//! Sagas de cine en el orden en que se estrenaron, según Wikidata.
use crate::{Error, Result, http};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const URL: &str = "https://query.wikidata.org/sparql";
/// Las que se proponen en el inicio.
pub const KNOWN: [&str; 36] = [
    "Q642878", "Q22092344", "Q216930", "Q190214", "Q2484680", "Q1576873", "Q17862144", "Q194318", "Q2006869", "Q1356213", "Q98018448", "Q1210827",
    "Q106544377", "Q109300883", "Q12859908", "Q18636789", "Q91558", "Q11885031", "Q74331", "Q3225260", "Q143039478", "Q98063049", "Q2073466", "Q731663",
    "Q29387886", "Q2316015", "Q61946928", "Q943532", "Q98114628", "Q2081372", "Q98120630", "Q652599", "Q1078084", "Q868683", "Q3275141", "Q370180",
];
/// Solo estas clases: hay videojuegos y cortos que también llevan ficha en IMDb.
const KINDS: &str = "wd:Q11424 wd:Q29168811 wd:Q202866 wd:Q229390 wd:Q20650540 wd:Q506240 wd:Q5398426 wd:Q1259759 wd:Q581714";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Part { pub id: String, pub series: bool, pub name: String, pub year: String }
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Saga { pub id: String, pub name: String, pub parts: Vec<Part> }

pub fn poster(imdb: &str) -> String { format!("https://images.metahub.space/poster/medium/{imdb}/img") }
fn is_id(s: &str, start: &str) -> bool { s.strip_prefix(start).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) }

/// Las que se proponen, con sus títulos en `language`.
pub async fn known(client: &reqwest::Client, language: &str, today: &str) -> Result<Vec<Saga>> {
    let list = KNOWN.map(|q| format!("wd:{q}")).join(" ");
    let mut v = ask(client, URL, &format!("VALUES ?s {{ {list} }}"), language, today).await?;
    v.sort_by_key(|s| KNOWN.iter().position(|k| *k == s.id));
    Ok(v)
}
/// La más larga de las sagas a las que pertenece una película. Vacía si va suelta.
pub async fn of(client: &reqwest::Client, imdb: &str, language: &str, today: &str) -> Result<Saga> { of_at(client, URL, imdb, language, today).await }
async fn of_at(client: &reqwest::Client, url: &str, imdb: &str, language: &str, today: &str) -> Result<Saga> {
    if !is_id(imdb, "tt") { return Ok(Saga::default()) }
    let v = ask(client, url, &format!("?f wdt:P345 \"{imdb}\"; wdt:P179 ?s ."), language, today).await?;
    // Las listas de un estudio no son una historia: pasan de cuarenta títulos.
    Ok(v.into_iter().filter(|s| s.parts.len() <= 45 && s.parts.iter().any(|p| p.id == imdb)).max_by_key(|s| s.parts.len()).unwrap_or_default())
}
async fn ask(client: &reqwest::Client, url: &str, which: &str, language: &str, today: &str) -> Result<Vec<Saga>> {
    let l: String = language.chars().filter(char::is_ascii_alphabetic).take(3).collect();
    let name = |v: &str, out: &str| ["en", "mul", &l].iter().enumerate().map(|(i, l)| format!("OPTIONAL {{ {v} rdfs:label {out}{i} FILTER(LANG({out}{i})=\"{l}\") }} ")).collect::<String>();
    // El uno de enero suele querer decir que solo se sabe el año: detrás de las que tienen fecha.
    let q = format!("SELECT ?s ?id (SAMPLE(?c) AS ?kind) (MIN(?d) AS ?when) {} WHERE {{ {which} ?i wdt:P179 ?s; wdt:P345 ?id; wdt:P31 ?c; wdt:P577|wdt:P580 ?x . BIND(IF(MONTH(?x) = 1 && DAY(?x) = 1, STRDT(CONCAT(STR(YEAR(?x)), \"-12-31T00:00:00Z\"), xsd:dateTime), ?x) AS ?d) VALUES ?c {{ {KINDS} }} {}{}}} GROUP BY ?s ?id ORDER BY ?when",
        (0..3).map(|i| format!("(SAMPLE(?n{i}) AS ?name{i}) (SAMPLE(?t{i}) AS ?title{i}) ")).collect::<String>(), name("?i", "?n"), name("?s", "?t"));
    let r = client.post(url).header("Accept", "application/sparql-results+json").form(&[("query", &q)]).timeout(std::time::Duration::from_secs(50)).send().await?;
    if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
    let v: Value = serde_json::from_slice(&http::read_limited(r, 8 << 20).await?)?;
    let mut out: Vec<Saga> = Vec::new();
    for b in v["results"]["bindings"].as_array().into_iter().flatten() {
        let s = |k: &str| b[k]["value"].as_str().unwrap_or("");
        let local = |k: &str| [2, 1, 0].iter().map(|i| s(&format!("{k}{i}")).to_string()).find(|n| !n.is_empty());
        let (saga, id, when) = (s("s").rsplit('/').next().unwrap_or(""), s("id"), s("when"));
        let Some(name) = local("name") else { continue };
        // Sin estrenar no hay nada que ver.
        if !is_id(saga, "Q") || !is_id(id, "tt") || when.get(..10).is_none_or(|d| d > today) { continue }
        let part = Part { id: id.into(), series: ["Q5398426", "Q1259759", "Q581714"].iter().any(|k| s("kind").ends_with(&format!("/{k}"))), name, year: when[..4].into() };
        match out.iter_mut().find(|s| s.id == saga) {
            Some(s) => s.parts.push(part),
            None => out.push(Saga { id: saga.into(), name: local("title").unwrap_or_default(), parts: vec![part] }),
        }
    }
    out.retain(|s| s.parts.len() > 1 && !s.name.is_empty());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn in_order_and_already_out() {
        let row = |s: &str, id: &str, n: &str, d: &str, k: &str| serde_json::json!({ "s": { "value": format!("http://www.wikidata.org/entity/{s}") }, "id": { "value": id }, "name0": { "value": n }, "title0": { "value": "Saga" }, "title2": { "value": format!("La {s}") }, "when": { "value": d }, "kind": { "value": format!("http://www.wikidata.org/entity/{k}") } });
        let body = serde_json::json!({ "results": { "bindings": [row("Q1", "tt1", "Uno", "1999-01-01T00:00:00Z", "Q11424"), row("Q2", "tt1", "Uno", "1999-01-01T00:00:00Z", "Q11424"), row("Q1", "tt2", "Dos", "2003-05-01T00:00:00Z", "Q5398426"), row("Q1", "tt3", "Tres", "2999-01-01T00:00:00Z", "Q11424")] } }).to_string();
        let (base, _) = http::mock::serve(move |_, _| (200, body.clone())).await;
        let s = of_at(&http::client().unwrap(), &base, "tt1", "es", "2026-01-01").await.unwrap();
        assert_eq!((s.name.as_str(), s.parts.iter().map(|p| (p.id.as_str(), p.year.as_str(), p.series)).collect::<Vec<_>>()), ("La Q1", vec![("tt1", "1999", false), ("tt2", "2003", true)]));
        assert_eq!(of_at(&http::client().unwrap(), "http://127.0.0.1:1", "tt1\" }", "es", "2026-01-01").await.unwrap(), Saga::default());
    }
    #[tokio::test]
    #[ignore = "usa internet"]
    async fn for_real() {
        let c = http::client().unwrap();
        let v = known(&c, "es", "2026-12-29").await.unwrap();
        for s in &v { println!("{} {} {}: {}", s.id, s.name, s.parts.len(), s.parts.iter().take(4).map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")) }
        assert!(v.len() > 30);
        assert_eq!(of(&c, "tt0076759", "es", "2026-12-29").await.unwrap().parts[0].id, "tt0076759");
    }
}
