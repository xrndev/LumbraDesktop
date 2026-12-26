//! Real-Debrid, TorBox, Premiumize y AllDebrid: de un torrent en caché a un enlace directo.
use crate::{Error, Result, http};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Service { RealDebrid, TorBox, Premiumize, AllDebrid }
impl Service {
    pub const ALL: [Self; 4] = [Self::RealDebrid, Self::TorBox, Self::Premiumize, Self::AllDebrid];
    pub fn name(self) -> &'static str {
        match self { Self::RealDebrid => "Real-Debrid", Self::TorBox => "TorBox", Self::Premiumize => "Premiumize", Self::AllDebrid => "AllDebrid" }
    }
    pub fn code(self) -> &'static str {
        match self { Self::RealDebrid => "RD", Self::TorBox => "TB", Self::Premiumize => "PM", Self::AllDebrid => "AD" }
    }
    /// Real-Debrid y AllDebrid retiraron la consulta de caché de sus API.
    pub fn can_check_cache(self) -> bool { matches!(self, Self::TorBox | Self::Premiumize) }
    fn base(self) -> &'static str {
        match self {
            Self::RealDebrid => "https://api.real-debrid.com/rest/1.0",
            Self::TorBox => "https://api.torbox.app/v1/api",
            Self::Premiumize => "https://www.premiumize.me/api",
            Self::AllDebrid => "https://api.alldebrid.com",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Torrent {
    pub hash: String,
    pub trackers: Vec<String>,
    pub file_index: Option<u32>,
    pub filename: Option<String>,
    /// Temporada y episodio, si es una serie.
    pub episode: Option<(u32, u32)>,
}
impl Torrent {
    pub fn magnet(&self) -> String {
        let mut m = format!("magnet:?xt=urn:btih:{}", self.hash.to_lowercase());
        for t in self.trackers.iter().filter_map(|t| t.strip_prefix("tracker:").or(t.contains("://").then_some(t))) {
            m.push_str("&tr=");
            m.extend(reqwest::Url::parse_with_params("http://x", [("t", t)]).ok().and_then(|u| u.query().map(|q| q[2..].to_string())));
        }
        m
    }
}

#[derive(Debug, Clone)]
struct File { id: String, name: String, size: u64, link: Option<String> }

fn is_video(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "mkv" | "mp4" | "avi" | "m4v" | "mov" | "ts" | "m2ts" | "webm" | "wmv" | "mpg" | "mpeg")
}

/// `S01E02`, `1x02` o `s1.e2` en el nombre.
pub fn matches_episode(name: &str, season: u32, episode: u32) -> bool {
    let b = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase().into_bytes();
    let num = |mut i: usize| {
        let start = i;
        let mut n = 0u32;
        while i < b.len() && b[i].is_ascii_digit() && i - start < 4 { n = n * 10 + u32::from(b[i] - b'0'); i += 1; }
        (i > start).then_some((n, i))
    };
    (0..b.len()).any(|i| {
        if i > 0 && b[i - 1].is_ascii_alphanumeric() { return false }
        let (from, x) = if b[i] == b's' { (i + 1, false) } else { (i, true) };
        let Some((s, mut j)) = num(from) else { return false };
        if s != season { return false }
        if x {
            return b.get(j) == Some(&b'x') && num(j + 1).is_some_and(|(e, _)| e == episode);
        }
        while matches!(b.get(j), Some(b' ' | b'.' | b'_' | b'-')) { j += 1 }
        b.get(j) == Some(&b'e') && num(j + 1).is_some_and(|(e, _)| e == episode)
    })
}

fn choose<'a>(files: &'a [File], t: &Torrent) -> Option<&'a File> {
    let base = |n: &str| n.rsplit(['/', '\\']).next().unwrap_or(n).to_lowercase();
    let videos: Vec<&File> = files.iter().filter(|f| is_video(&f.name)).collect();
    if let Some(name) = &t.filename
        && let Some(f) = videos.iter().find(|f| base(&f.name) == base(name)) { return Some(f) }
    if let Some((s, e)) = t.episode {
        if let Some(f) = videos.iter().filter(|f| matches_episode(&f.name, s, e)).max_by_key(|f| f.size) { return Some(f) }
        // Mejor avisar que reproducir otro episodio.
        return if videos.len() == 1 { Some(videos[0]) } else { None };
    }
    videos.into_iter().max_by_key(|f| f.size)
}

fn size(v: &Value) -> u64 { v.as_u64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0) }
fn string(v: &Value) -> String { v.as_str().map(Into::into).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() }) }

#[derive(Clone)]
pub struct Client { http: reqwest::Client, service: Service, key: String, base: String }

impl Client {
    pub fn new(http: reqwest::Client, service: Service, key: &str) -> Self {
        Self { http, service, key: key.trim().into(), base: service.base().into() }
    }

    async fn send(&self, r: reqwest::RequestBuilder) -> Result<Value> {
        let r = r.bearer_auth(&self.key).send().await?;
        let status = r.status().as_u16();
        let body = http::read_limited(r, 16 << 20).await?;
        if matches!(status, 401 | 403) { return Err(Error::Unauthorized) }
        let v: Value = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap_or(Value::Null) };
        if v["status"] == "error" || v["success"] == false {
            let code = string(&v["error"]["code"]);
            if code.starts_with("AUTH_") { return Err(Error::Unauthorized) }
            let detail = [&v["error"]["message"], &v["message"], &v["detail"], &v["error"]].into_iter().find_map(Value::as_str);
            return Err(Error::Service(detail.unwrap_or("error desconocido").into()));
        }
        if !(200..300).contains(&status) { return Err(Error::Status(status)) }
        Ok(v)
    }
    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.send(self.http.get(format!("{}{path}", self.base)).query(query)).await
    }
    async fn post(&self, path: &str, form: &[(&str, &str)]) -> Result<Value> {
        self.send(self.http.post(format!("{}{path}", self.base)).form(form)).await
    }

    /// Comprueba la clave.
    pub async fn check_key(&self) -> Result<()> {
        self.get(match self.service {
            Service::RealDebrid => "/user",
            Service::TorBox => "/user/me",
            Service::Premiumize => "/account/info",
            Service::AllDebrid => "/v4/user",
        }, &[]).await.map(drop)
    }

    /// Hashes en caché, o `None` si el servicio no permite consultarlo.
    pub async fn cached(&self, hashes: &[String]) -> Result<Option<HashSet<String>>> {
        if !self.service.can_check_cache() { return Ok(None) }
        let mut found = HashSet::new();
        for chunk in hashes.chunks(100) {
            if self.service == Service::TorBox {
                let v = self.send(self.http.post(format!("{}/torrents/checkcached?format=object", self.base)).json(&json!({ "hashes": chunk }))).await?;
                found.extend(v["data"].as_object().into_iter().flatten().map(|(k, _)| k.to_lowercase()));
            } else {
                let form: Vec<_> = chunk.iter().map(|h| ("items[]", h.as_str())).collect();
                let v = self.post("/cache/check", &form).await?;
                let hits = v["response"].as_array().cloned().unwrap_or_default();
                found.extend(chunk.iter().zip(hits).filter(|(_, hit)| *hit == true).map(|(h, _)| h.to_lowercase()));
            }
        }
        Ok(Some(found))
    }

    /// Enlace directo al vídeo. `NotCached` si el servicio tendría que descargarlo antes.
    pub async fn resolve(&self, t: &Torrent) -> Result<String> {
        match self.service {
            Service::RealDebrid => self.real_debrid(t).await,
            Service::TorBox => self.torbox(t).await,
            Service::Premiumize => {
                let v = self.post("/transfer/directdl", &[("src", &t.magnet())]).await.map_err(|e| if matches!(e, Error::Service(_)) { Error::NotCached } else { e })?;
                let files: Vec<File> = v["content"].as_array().into_iter().flatten().map(|f| File {
                    id: String::new(), name: string(&f["path"]), size: size(&f["size"]), link: f["link"].as_str().map(Into::into),
                }).collect();
                choose(&files, t).and_then(|f| f.link.clone()).ok_or(Error::NoVideo)
            }
            Service::AllDebrid => self.all_debrid(t).await,
        }
    }

    async fn real_debrid(&self, t: &Torrent) -> Result<String> {
        let id = string(&self.post("/torrents/addMagnet", &[("magnet", &t.magnet())]).await?["id"]);
        if id.is_empty() { return Err(Error::Data("Real-Debrid no devolvió el torrent".into())) }
        let found = self.real_debrid_added(t, &id).await;
        if found.is_err() {
            // No dejar descargas a medias en la cuenta del usuario.
            let _ = self.send(self.http.delete(format!("{}/torrents/delete/{id}", self.base))).await;
        }
        found
    }
    async fn real_debrid_added(&self, t: &Torrent, id: &str) -> Result<String> {
        let path = format!("/torrents/info/{id}");
        let mut selected = false;
        for _ in 0..8 {
            let info = self.get(&path, &[]).await?;
            match info["status"].as_str().unwrap_or("") {
                "waiting_files_selection" if !selected => {
                    let files: Vec<File> = info["files"].as_array().into_iter().flatten().map(|f| File {
                        id: string(&f["id"]), name: string(&f["path"]), size: size(&f["bytes"]), link: None,
                    }).collect();
                    let file = choose(&files, t).ok_or(Error::NoVideo)?;
                    self.post(&format!("/torrents/selectFiles/{id}"), &[("files", &file.id)]).await?;
                    selected = true;
                    continue;
                }
                "downloaded" => {
                    let link = info["links"][0].as_str().ok_or(Error::NoVideo)?;
                    let v = self.post("/unrestrict/link", &[("link", link)]).await?;
                    return v["download"].as_str().map(Into::into).ok_or(Error::NoVideo);
                }
                "magnet_conversion" | "waiting_files_selection" => {}
                "magnet_error" | "error" | "virus" | "dead" => return Err(Error::Service("Real-Debrid ha rechazado el torrent".into())),
                _ => return Err(Error::NotCached),
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        Err(Error::NotCached)
    }

    async fn torbox(&self, t: &Torrent) -> Result<String> {
        let form = reqwest::multipart::Form::new().text("magnet", t.magnet()).text("add_only_if_cached", "true").text("allow_zip", "false");
        let v = self.send(self.http.post(format!("{}/torrents/createtorrent", self.base)).multipart(form)).await
            .map_err(|e| if matches!(e, Error::Service(_)) { Error::NotCached } else { e })?;
        let id = string(&v["data"]["torrent_id"]);
        if id.is_empty() { return Err(Error::NotCached) }
        let v = self.get("/torrents/mylist", &[("id", &id), ("bypass_cache", "true")]).await?;
        let files: Vec<File> = v["data"]["files"].as_array().into_iter().flatten().map(|f| File {
            id: string(&f["id"]), name: string(&f["name"]), size: size(&f["size"]), link: None,
        }).collect();
        let file = choose(&files, t).ok_or(Error::NoVideo)?;
        let v = self.get("/torrents/requestdl", &[("token", &self.key), ("torrent_id", &id), ("file_id", &file.id)]).await?;
        v["data"].as_str().map(Into::into).ok_or(Error::NoVideo)
    }

    async fn all_debrid(&self, t: &Torrent) -> Result<String> {
        fn walk(v: &Value, out: &mut Vec<File>) {
            for f in v.as_array().into_iter().flatten() {
                if f["e"].is_array() { walk(&f["e"], out) } else {
                    out.push(File { id: String::new(), name: string(&f["n"]), size: size(&f["s"]), link: f["l"].as_str().map(Into::into) });
                }
            }
        }
        let v = self.post("/v4/magnet/upload", &[("magnets[]", &t.magnet())]).await?;
        let magnet = &v["data"]["magnets"][0];
        let id = string(&magnet["id"]);
        if id.is_empty() { return Err(Error::Service("AllDebrid ha rechazado el torrent".into())) }
        if magnet["ready"] != true {
            let _ = self.post("/v4/magnet/delete", &[("id", &id)]).await;
            return Err(Error::NotCached);
        }
        let v = self.post("/v4/magnet/files", &[("id[]", &id)]).await?;
        let mut files = Vec::new();
        walk(&v["data"]["magnets"][0]["files"], &mut files);
        let link = choose(&files, t).and_then(|f| f.link.clone()).ok_or(Error::NoVideo)?;
        let v = self.post("/v4/link/unlock", &[("link", &link)]).await?;
        v["data"]["link"].as_str().map(Into::into).ok_or(Error::NoVideo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{client, mock};

    fn at(service: Service, base: &str) -> Client { Client { base: base.into(), ..Client::new(client().unwrap(), service, " k ") } }
    fn show() -> Torrent { Torrent { hash: "ABC".into(), episode: Some((1, 2)), ..Default::default() } }

    #[test]
    fn episodes() {
        for n in ["Show.S01E02.mkv", "show 1x02.mkv", "S1.E2.mp4", "a/Show s01e02v2.mkv"] { assert!(matches_episode(n, 1, 2), "{n}"); }
        for n in ["Show.S01E20.mkv", "Show.S11E02.mkv", "Show 1920x1080.mkv", "S02E01.mkv", "S01E02/extra.mkv"] { assert!(!matches_episode(n, 1, 2), "{n}"); }
    }

    #[test]
    fn never_plays_another_episode() {
        let f = |n: &str, size| File { id: n.into(), name: n.into(), size, link: None };
        let files = [f("S01E01.mkv", 9), f("S01E02.mkv", 5), f("S01E02.nfo", 99)];
        assert_eq!(choose(&files, &show()).unwrap().id, "S01E02.mkv");
        assert!(choose(&files, &Torrent { episode: Some((1, 7)), ..Default::default() }).is_none());
        assert_eq!(choose(&files, &Torrent::default()).unwrap().id, "S01E01.mkv");
    }

    #[test]
    fn magnet_trackers() {
        let t = Torrent { hash: "ABC".into(), trackers: vec!["tracker:udp://a.b:1/x".into(), "dht:abc".into()], ..Default::default() };
        assert_eq!(t.magnet(), "magnet:?xt=urn:btih:abc&tr=udp%3A%2F%2Fa.b%3A1%2Fx");
    }

    #[tokio::test]
    async fn real_debrid_flow() {
        let selected = std::sync::atomic::AtomicBool::new(false);
        let (base, log) = mock::serve(move |l, _| (200, match l {
            l if l.contains("addMagnet") => r#"{"id":"T1"}"#,
            l if l.contains("selectFiles") => { selected.store(true, std::sync::atomic::Ordering::SeqCst); "" }
            l if l.contains("info") && selected.load(std::sync::atomic::Ordering::SeqCst) => r#"{"status":"downloaded","links":["https://rd/l"]}"#,
            l if l.contains("info") => r#"{"status":"waiting_files_selection","files":[{"id":1,"path":"/S01E01.mkv","bytes":9},{"id":2,"path":"/S01E02.mkv","bytes":5}]}"#,
            _ => r#"{"download":"https://cdn/v.mkv"}"#,
        }.into())).await;
        assert_eq!(at(Service::RealDebrid, &base).resolve(&show()).await.unwrap(), "https://cdn/v.mkv");
        assert!(log.lock().unwrap().iter().any(|l| l.contains("selectFiles/T1 files=2")));
    }

    #[tokio::test]
    async fn real_debrid_cleans_up_when_not_cached() {
        let (base, log) = mock::serve(|l, _| (200, if l.contains("addMagnet") { r#"{"id":"T1"}"# } else { r#"{"status":"queued"}"# }.into())).await;
        assert!(matches!(at(Service::RealDebrid, &base).resolve(&show()).await, Err(Error::NotCached)));
        assert!(log.lock().unwrap().iter().any(|l| l.starts_with("DELETE /torrents/delete/T1")));
    }

    #[tokio::test]
    async fn torbox_flow_and_cache() {
        let (base, _) = mock::serve(|l, _| (200, match l {
            l if l.contains("checkcached") => r#"{"success":true,"data":{"AA":{"name":"x"}}}"#,
            l if l.contains("createtorrent") => r#"{"success":true,"data":{"torrent_id":7}}"#,
            l if l.contains("mylist") => r#"{"success":true,"data":{"files":[{"id":0,"name":"p/S01E02.mkv","size":5}]}}"#,
            l if l.contains("torrent_id=7&file_id=0") => r#"{"success":true,"data":"https://tb/v"}"#,
            _ => r#"{"success":false,"detail":"?"}"#,
        }.into())).await;
        let c = at(Service::TorBox, &base);
        assert_eq!(c.cached(&["aa".into(), "bb".into()]).await.unwrap().unwrap(), HashSet::from(["aa".to_string()]));
        assert_eq!(c.resolve(&show()).await.unwrap(), "https://tb/v");
    }

    #[tokio::test]
    async fn premiumize_and_alldebrid() {
        let (base, _) = mock::serve(|l, _| (200, match l {
            l if l.contains("cache/check") => r#"{"status":"success","response":[false,true]}"#,
            l if l.contains("directdl") => r#"{"status":"success","content":[{"path":"a/S01E02.mkv","size":"5","link":"https://pm/v"}]}"#,
            l if l.contains("upload") => r#"{"status":"success","data":{"magnets":[{"id":3,"ready":true}]}}"#,
            l if l.contains("files") => r#"{"status":"success","data":{"magnets":[{"files":[{"n":"d","e":[{"n":"S01E02.mkv","s":5,"l":"https://ad/l"}]}]}]}}"#,
            _ => r#"{"status":"success","data":{"link":"https://ad/v"}}"#,
        }.into())).await;
        let pm = at(Service::Premiumize, &base);
        assert_eq!(pm.cached(&["a".into(), "b".into()]).await.unwrap().unwrap(), HashSet::from(["b".to_string()]));
        assert_eq!(pm.resolve(&show()).await.unwrap(), "https://pm/v");
        assert_eq!(at(Service::AllDebrid, &base).resolve(&show()).await.unwrap(), "https://ad/v");
    }

    #[tokio::test]
    async fn bad_key() {
        let (base, _) = mock::serve(|l, _| if l.contains("/v4/") { (200, r#"{"status":"error","error":{"code":"AUTH_BAD_APIKEY","message":"x"}}"#.into()) } else { (401, "{}".into()) }).await;
        for s in Service::ALL { assert!(matches!(at(s, &base).check_key().await, Err(Error::Unauthorized)), "{s:?}"); }
    }
}
