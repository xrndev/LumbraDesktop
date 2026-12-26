//! Cliente del protocolo de addons de Stremio.
use crate::filter::Candidate;
use crate::release::{self, Release};
use crate::{Error, Result, http};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

/// Addons de serie: metadatos, subtítulos y cine de dominio público. Las demás fuentes las añade cada usuario.
pub const DEFAULT_ADDONS: [&str; 3] = [
    "https://v3-cinemeta.strem.io/manifest.json",
    "https://opensubtitles-v3.strem.io/manifest.json",
    "https://caching.stremio.net/publicdomainmovies.now.sh/manifest.json",
];
const MAX_BODY: usize = 24 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(default)] pub version: String,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub types: Vec<String>,
    #[serde(default)] pub id_prefixes: Option<Vec<String>>,
    #[serde(default)] pub resources: Vec<Resource>,
    #[serde(default)] pub catalogs: Vec<Catalog>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Resource {
    Name(String),
    #[serde(rename_all = "camelCase")]
    Full { name: String, #[serde(default)] types: Option<Vec<String>>, #[serde(default)] id_prefixes: Option<Vec<String>> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    #[serde(rename = "type")] pub kind: String,
    pub id: String,
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub extra: Vec<Extra>,
    #[serde(default, rename = "extraRequired")] pub extra_required: Vec<String>,
    #[serde(default, rename = "extraSupported")] pub extra_supported: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extra {
    pub name: String,
    #[serde(default)] pub is_required: bool,
    #[serde(default)] pub options: Option<Vec<Value>>,
}
impl Catalog {
    pub fn supports(&self, extra: &str) -> bool {
        self.extra.iter().any(|e| e.name == extra) || self.extra_supported.iter().any(|e| e == extra)
    }
    /// Se puede mostrar en el inicio sin pedir nada más.
    pub fn is_browsable(&self) -> bool {
        self.extra_required.is_empty() && !self.extra.iter().any(|e| e.is_required)
    }
}

impl Manifest {
    pub fn provides(&self, resource: &str, kind: &str, id: &str) -> bool {
        let prefix = |p: &Option<Vec<String>>| p.as_ref().is_none_or(|p| p.is_empty() || p.iter().any(|p| id.starts_with(p.as_str())));
        self.resources.iter().any(|r| match r {
            Resource::Name(n) => n == resource && self.types.iter().any(|t| t == kind) && prefix(&self.id_prefixes),
            Resource::Full { name, types, id_prefixes } => {
                name == resource
                    && types.as_ref().unwrap_or(&self.types).iter().any(|t| t == kind)
                    && prefix(if id_prefixes.is_some() { id_prefixes } else { &self.id_prefixes })
            }
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub id: String,
    #[serde(rename = "type", default)] pub kind: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub background: Option<String>,
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub description: Option<String>,
    #[serde(default, deserialize_with = "text")] pub release_info: Option<String>,
    #[serde(default, deserialize_with = "text")] pub imdb_rating: Option<String>,
    #[serde(default, deserialize_with = "text")] pub runtime: Option<String>,
    #[serde(default, deserialize_with = "list")] pub genres: Vec<String>,
    #[serde(default, deserialize_with = "list")] pub cast: Vec<String>,
    #[serde(default, deserialize_with = "items")] pub videos: Vec<Video>,
    /// Id de TMDB, si el addon lo conoce.
    #[serde(default, rename = "moviedb_id")] pub tmdb_id: Option<u64>,
    /// Ids de YouTube.
    #[serde(default, deserialize_with = "trailers")] pub trailers: Vec<String>,
    /// Países separados por comas, en inglés.
    #[serde(default, deserialize_with = "text")] pub country: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Video {
    pub id: String,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub season: Option<u32>,
    #[serde(default)] pub episode: Option<u32>,
    #[serde(default)] pub released: Option<String>,
    #[serde(default)] pub thumbnail: Option<String>,
    #[serde(default)] pub overview: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub url: Option<String>,
    #[serde(default)] pub external_url: Option<String>,
    #[serde(default)] pub yt_id: Option<String>,
    #[serde(default)] pub info_hash: Option<String>,
    #[serde(default)] pub file_idx: Option<u32>,
    #[serde(default)] pub sources: Vec<String>,
    #[serde(default)] pub subtitles: Vec<Subtitle>,
    #[serde(default)] pub behavior_hints: Hints,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hints {
    pub filename: Option<String>,
    pub video_size: Option<u64>,
    pub binge_group: Option<String>,
    pub proxy_headers: ProxyHeaders,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyHeaders { pub request: HashMap<String, String> }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Subtitle {
    #[serde(default, deserialize_with = "text")] pub id: Option<String>,
    pub url: String,
    #[serde(default)] pub lang: String,
}

/// Siglas que usan los addons para cada servicio debrid.
const DEBRID: [&str; 8] = ["RD", "TB", "PM", "AD", "DL", "OC", "ED", "PKP"];

/// Fuente lista para filtrar y mostrar.
#[derive(Debug, Clone)]
pub struct Found {
    /// Addon o plugin que la ha encontrado, sin el servicio debrid.
    pub origin: String,
    /// Web de la que sale el torrent, si el addon lo dice.
    pub tracker: Option<String>,
    /// Servicio debrid que la sirve: "TB", "RD"…
    pub debrid: Option<&'static str>,
    pub stream: Stream,
    pub release: Release,
    pub cached: Option<bool>,
}
impl Found {
    pub fn new(origin: &str, stream: Stream, title: &str) -> Self {
        let text = [&stream.behavior_hints.filename, &stream.name, &stream.title, &stream.description]
            .into_iter().flatten().map(String::as_str).collect::<Vec<_>>().join("\n");
        let mut release = release::parse(&text, title);
        release.size = stream.behavior_hints.video_size.filter(|s| *s > 0).or(release.size);
        // Los addons con debrid marcan así lo que ya tienen en caché.
        let label = format!("{}\n{}", stream.name.as_deref().unwrap_or(""), stream.title.as_deref().unwrap_or(""));
        let cached = if label.contains('⚡') || DEBRID.iter().any(|t| label.contains(&format!("[{t}+]"))) { Some(true) }
            else if label.contains('⏳') || label.contains("download]") { Some(false) }
            else { None };
        let name = stream.name.as_deref().unwrap_or("");
        let debrid = DEBRID.into_iter().find(|t| name.match_indices(t).any(|(i, _)| {
            let rest = name[i + t.len()..].trim_start();
            // "[TB+]", "[TB download]", "[TB⚡]" o "TB ⚡️".
            name[..i].ends_with('[') && !name[i + t.len()..].starts_with(char::is_alphanumeric)
                || !name[..i].ends_with(char::is_alphanumeric) && (rest.starts_with('⚡') || rest.starts_with('⏳'))
        }));
        let tracker = label.split("⚙️").nth(1).and_then(|t| t.lines().next()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        // Los addons añaden el servicio a su nombre: "Torrentio TB".
        let origin = DEBRID.iter().find_map(|t| origin.strip_suffix(t)?.strip_suffix(' ')).unwrap_or(origin).trim();
        Self { origin: origin.into(), tracker, debrid, stream, release, cached }
    }
}
impl Candidate for Found {
    fn release(&self) -> &Release { &self.release }
    fn cached(&self) -> Option<bool> { self.cached }
}

fn text<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) if !s.is_empty() => Some(s),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}
fn list<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(v) => v.into_iter().filter_map(|v| v.as_str().map(Into::into)).collect(),
        Value::String(s) => s.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        _ => vec![],
    })
}
fn trailers<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<String>, D::Error> {
    let ok = |s: &str| s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    // De la red llegan como objetos; guardados, como texto.
    Ok(match Value::deserialize(d)? { Value::Array(v) => v.iter().filter_map(|v| v["source"].as_str().or(v.as_str())).filter(|s| ok(s)).map(Into::into).collect(), _ => vec![] })
}
/// Descarta los elementos mal formados en lugar de perder la lista entera.
fn items<'de, D: serde::Deserializer<'de>, T: DeserializeOwned>(d: D) -> std::result::Result<Vec<T>, D::Error> {
    Ok(lenient(Value::deserialize(d)?))
}
fn lenient<T: DeserializeOwned>(v: Value) -> Vec<T> {
    match v {
        Value::Array(v) => v.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(),
        _ => vec![],
    }
}

/// Usa el nombre alternativo de un campo cuando falta el oficial. No vale `alias` de serde:
/// Cinemeta manda los dos a la vez y serde lo rechaza por duplicado.
fn unalias(v: &mut Value, names: &[(&str, &str)]) {
    let Some(o) = v.as_object_mut() else { return };
    for (official, other) in names {
        if o.get(*official).is_none_or(Value::is_null) && let Some(x) = o.remove(*other) { o.insert((*official).into(), x); }
    }
}
fn tidy_meta(v: &mut Value) {
    unalias(v, &[("genres", "genre"), ("releaseInfo", "year")]);
    for x in v["videos"].as_array_mut().into_iter().flatten() { unalias(x, &[("title", "name"), ("episode", "number"), ("overview", "description")]) }
}

fn encode(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { o.push(b as char) } else { o.push_str(&format!("%{b:02X}")) }
        o
    })
}

/// Acepta `stremio://`, una URL sin `manifest.json` o un dominio.
pub fn normalize_url(input: &str) -> Result<String> {
    let s = input.trim();
    let s = match s.split_once("://") {
        Some(("stremio", rest)) => format!("https://{rest}"),
        Some(("http" | "https", _)) => s.to_string(),
        Some(_) => return Err(Error::Data("dirección no válida".into())),
        None => format!("https://{s}"),
    };
    let s = s.trim_end_matches('/');
    let url = if s.ends_with("/manifest.json") { s.to_string() } else { format!("{s}/manifest.json") };
    reqwest::Url::parse(&url).map_err(|_| Error::Data("dirección no válida".into()))?;
    Ok(url)
}

#[derive(Clone)]
pub struct Client { http: reqwest::Client }

impl Client {
    pub fn new(http: reqwest::Client) -> Self { Self { http } }

    async fn json(&self, url: &str) -> Result<Value> {
        let r = self.http.get(url).send().await?;
        if !r.status().is_success() {
            return Err(Error::Status(r.status().as_u16()));
        }
        Ok(serde_json::from_slice(&http::read_limited(r, MAX_BODY).await?)?)
    }
    async fn resource(&self, manifest_url: &str, path: &str) -> Result<Value> {
        self.json(&format!("{}/{path}.json", manifest_url.trim_end_matches("/manifest.json"))).await
    }

    pub async fn manifest(&self, url: &str) -> Result<Manifest> {
        Ok(serde_json::from_value(self.json(url).await?)?)
    }
    pub async fn catalog(&self, url: &str, kind: &str, id: &str, extra: &[(&str, &str)]) -> Result<Vec<Meta>> {
        let mut path = format!("catalog/{}/{}", encode(kind), encode(id));
        if !extra.is_empty() {
            path.push('/');
            path.push_str(&extra.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&"));
        }
        let mut metas = self.resource(url, &path).await?["metas"].take();
        metas.as_array_mut().into_iter().flatten().filter(|m| m.is_object()).for_each(tidy_meta);
        Ok(lenient(metas))
    }
    pub async fn meta(&self, url: &str, kind: &str, id: &str) -> Result<Meta> {
        let mut v = self.resource(url, &format!("meta/{}/{}", encode(kind), encode(id))).await?;
        let mut m = v["meta"].take();
        if !m.is_object() { return Err(Error::Data("ficha vacía".into())) }
        tidy_meta(&mut m);
        Ok(serde_json::from_value(m)?)
    }
    pub async fn streams(&self, url: &str, kind: &str, id: &str) -> Result<Vec<Stream>> {
        Ok(lenient(self.resource(url, &format!("stream/{}/{}", encode(kind), encode(id))).await?["streams"].take()))
    }
    pub async fn subtitles(&self, url: &str, kind: &str, id: &str) -> Result<Vec<Subtitle>> {
        Ok(lenient(self.resource(url, &format!("subtitles/{}/{}", encode(kind), encode(id))).await?["subtitles"].take()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::mock;

    #[test]
    fn urls() {
        assert_eq!(normalize_url("stremio://a.b/x/manifest.json").unwrap(), "https://a.b/x/manifest.json");
        assert_eq!(normalize_url(" a.b/ ").unwrap(), "https://a.b/manifest.json");
        assert!(normalize_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn debrid_label_and_origin() {
        let f = |addon: &str, name: &str| {
            let f = Found::new(addon, Stream { name: Some(name.into()), title: Some("X 1080p\n👤 5 💾 2 GB ⚙️ ThePirateBay".into()), ..Default::default() }, "");
            (f.origin, f.tracker.unwrap(), f.debrid, f.cached)
        };
        let t = "ThePirateBay".to_string();
        assert_eq!(f("Torrentio TB", "[TB+] Torrentio\n4k DV"), ("Torrentio".into(), t.clone(), Some("TB"), Some(true)));
        assert_eq!(f("Torrentio TB", "[TB download] Torrentio\n4k"), ("Torrentio".into(), t.clone(), Some("TB"), Some(false)));
        assert_eq!(f("Comet", "[RD⚡] Comet 2160p"), ("Comet".into(), t.clone(), Some("RD"), Some(true)));
        assert_eq!(f("Torrentio", "Torrentio\n1080p HDTB"), ("Torrentio".into(), t, None, None));
    }

    #[test]
    fn manifest_resources() {
        let m: Manifest = serde_json::from_str(r#"{"id":"a","name":"A","types":["movie"],"idPrefixes":["tt"],
            "resources":["catalog",{"name":"stream","types":["series"],"idPrefixes":["kitsu:"]}],
            "catalogs":[{"type":"movie","id":"s","extra":[{"name":"search","isRequired":true}]}]}"#).unwrap();
        assert!(m.provides("catalog", "movie", "tt1"));
        assert!(m.provides("stream", "series", "kitsu:1"));
        assert!(!m.provides("stream", "series", "tt1") && !m.provides("stream", "movie", "kitsu:1"));
        assert!(m.catalogs[0].supports("search") && !m.catalogs[0].is_browsable());
    }

    #[tokio::test]
    async fn cinemeta_shape() {
        let (base, _) = mock::serve(|_, _| (200, r#"{"meta":{"id":"tt0903747","type":"series","name":"Breaking Bad","genre":["Crime"],"genres":["Crime","Drama"],"year":"2008-2013",
            "releaseInfo":"2008-2013","imdbRating":"9.5","director":null,"moviedb_id":1396,"videos":[{"id":"tt0903747:1:1","name":"Pilot","season":1,"number":1,"episode":1,"overview":"a","description":"a"},
            {"id":"x:1:2","name":"Dos","season":1,"number":2}]}}"#.into())).await;
        let m = Client::new(http::client().unwrap()).meta(&format!("{base}/manifest.json"), "series", "tt0903747").await.unwrap();
        assert_eq!((m.genres.len(), m.videos.len(), m.tmdb_id), (2, 2, Some(1396)));
        assert_eq!((m.videos[0].title.as_deref(), m.videos[1].episode), (Some("Pilot"), Some(2)));
        // Lo que se guarda en caché se vuelve a leer igual.
        let again: Meta = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!((again.videos.len(), again.tmdb_id, again.genres), (2, Some(1396), m.genres));
    }

    #[tokio::test]
    async fn tolerant_and_encoded() {
        let (base, log) = mock::serve(|line, _| (200, if line.contains("/catalog/") {
            r#"{"metas":[{"id":"tt1","type":"movie","name":"Uno","releaseInfo":2020,"genre":"Drama, Comedia"},{"sin":"id"},7]}"#.into()
        } else {
            r#"{"streams":[{"url":"http://x/v.mkv","name":"[RD+] A 1080p","behaviorHints":{"filename":"Uno.2020.Latino.1080p.mkv","videoSize":1000}},{"infoHash":5}]}"#.into()
        })).await;
        let (c, url) = (Client::new(http::client().unwrap()), format!("{base}/cfg/manifest.json"));
        let metas = c.catalog(&url, "movie", "top", &[("search", "año & más")]).await.unwrap();
        assert_eq!((metas.len(), metas[0].release_info.as_deref(), metas[0].genres.len()), (1, Some("2020"), 2));
        let streams = c.streams(&url, "series", "tt1:1:2").await.unwrap();
        let f = Found::new("A", streams[0].clone(), "Uno");
        assert_eq!((streams.len(), f.cached, f.release.size), (1, Some(true), Some(1000)));
        assert_eq!(f.release.languages.audio, [crate::lang::Lang::Latino]);
        let log = log.lock().unwrap();
        assert!(log[0].contains("/cfg/catalog/movie/top/search=a%C3%B1o%20%26%20m%C3%A1s.json"), "{}", log[0]);
        assert!(log[1].contains("/cfg/stream/series/tt1%3A1%3A2.json"));
    }
}
