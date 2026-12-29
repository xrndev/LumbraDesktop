//! Addons para elegir: la lista pública de la comunidad de Stremio.
use crate::addon::normalize_url;
use crate::{Result, http};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const URL: &str = "https://api.strem.io/addonscollection.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub url: String, pub name: String, pub about: String,
    /// Da fuentes, subtítulos o catálogos.
    pub streams: bool, pub subtitles: bool, pub catalogs: bool,
    /// Hay que rellenar su página antes de poder usarlo.
    pub setup: bool,
}
impl Offer {
    /// Página en la que se configura.
    pub fn page(&self) -> String { format!("{}/configure", self.url.trim_end_matches("/manifest.json")) }
}

pub async fn list(client: &reqwest::Client) -> Result<Vec<Offer>> { list_at(client, URL).await }
async fn list_at(client: &reqwest::Client, url: &str) -> Result<Vec<Offer>> {
    let v: Value = serde_json::from_slice(&http::read_limited(client.get(url).send().await?.error_for_status()?, 8 << 20).await?)?;
    let mut out: Vec<Offer> = v.as_array().into_iter().flatten().filter_map(|a| {
        let m = &a["manifest"];
        let hint = |k: &str| m["behaviorHints"][k] == true;
        let url = normalize_url(a["transportUrl"].as_str()?).ok().filter(|u| u.starts_with("https://"))?;
        let clean = |k: &str, n: usize| m[k].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(n).collect::<String>();
        let name = clean("name", 60);
        let adult = hint("adult") || ["porn", "hentai", "xxx", "18+", "nsfw", "adult content"].iter().any(|w| format!("{name} {}", clean("description", 400)).to_lowercase().contains(w));
        if name.is_empty() || adult { return None }
        // Un recurso es un nombre suelto o un objeto con "name".
        let gives = |r: &str| m["resources"].as_array().into_iter().flatten().any(|x| x == r || x["name"] == r);
        Some(Offer { url, name, about: clean("description", 260), streams: gives("stream"), subtitles: gives("subtitles"), catalogs: gives("catalog") || m["catalogs"].as_array().is_some_and(|c| !c.is_empty()), setup: hint("configurationRequired") })
    }).collect();
    let mut seen = std::collections::HashSet::new();
    out.retain(|o| seen.insert(o.url.clone()));
    Ok(out)
}
fn plain(s: &str) -> String { s.chars().map(crate::lang::fold).collect() }
/// Los que contienen todas las palabras, sin distinguir tildes ni mayúsculas. `what`: 1 fuentes, 2 subtítulos, 3 catálogos.
pub fn find<'a>(all: &'a [Offer], text: &str, what: i32) -> Vec<&'a Offer> {
    let words: Vec<String> = plain(text).split_whitespace().map(Into::into).collect();
    all.iter().filter(|o| match what { 1 => o.streams, 2 => o.subtitles, 3 => o.catalogs, _ => true })
        .filter(|o| { let all = plain(&format!("{} {}", o.name, o.about)); words.iter().all(|w| all.contains(w.as_str())) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_what_can_be_offered() {
        let body = r#"[{"transportUrl":"https://a.org/manifest.json","manifest":{"name":"Subtítulos  Uno","description":"Para\ntodos","resources":["subtitles"]}},
            {"transportUrl":"https://b.org/manifest.json","manifest":{"name":"Fuentes","resources":[{"name":"stream","types":["movie"]}],"behaviorHints":{"configurationRequired":true}}},
            {"transportUrl":"https://c.org/manifest.json","manifest":{"name":"X","behaviorHints":{"adult":true}}},{"transportUrl":"https://a.org/manifest.json","manifest":{"name":"Repetido"}},{"transportUrl":"file:///x","manifest":{"name":"Y"}}]"#;
        let (base, _) = http::mock::serve(move |_, _| (200, body.into())).await;
        let v = list_at(&http::client().unwrap(), &base).await.unwrap();
        assert_eq!(v.iter().map(|o| (o.name.as_str(), o.streams, o.subtitles, o.setup)).collect::<Vec<_>>(), [("Subtítulos Uno", false, true, false), ("Fuentes", true, false, true)]);
        assert_eq!(v[1].page(), "https://b.org/configure");
        assert_eq!((find(&v, "subtitulos TODOS", 0).len(), find(&v, "", 1).len(), find(&v, "nada", 0).len()), (1, 1, 0));
    }
}
