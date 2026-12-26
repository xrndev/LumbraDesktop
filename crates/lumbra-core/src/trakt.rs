//! Sincronización de lo visto con Trakt. Cada usuario usa su propia aplicación de Trakt.
use crate::{Error, Result, http, time};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Token { pub access: String, pub refresh: String, pub expires: i64 }
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceCode { pub device: String, pub user: String, pub url: String, pub interval: u64, pub expires: i64 }
/// Algo visto. `episode` es temporada y número.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen { pub imdb: String, pub title: String, pub episode: Option<(u32, u32)>, pub at: i64 }

pub struct Client { http: reqwest::Client, base: String, id: String, secret: String }
impl Client {
    pub fn new(http: reqwest::Client, id: &str, secret: &str) -> Self { Self { http, base: "https://api.trakt.tv".into(), id: id.into(), secret: secret.into() } }

    async fn send(&self, path: &str, token: Option<&str>, body: Option<Value>) -> Result<(u16, Value)> {
        let url = format!("{}{path}", self.base);
        let mut q = if let Some(b) = &body { self.http.post(url).json(b) } else { self.http.get(url) };
        q = q.header("trakt-api-version", "2").header("trakt-api-key", &self.id);
        if let Some(t) = token { q = q.bearer_auth(t) }
        let r = q.send().await?;
        let status = r.status().as_u16();
        Ok((status, serde_json::from_slice(&http::read_limited(r, 32 << 20).await?).unwrap_or(Value::Null)))
    }
    /// Código que el usuario escribe en la web de Trakt.
    pub async fn start(&self) -> Result<DeviceCode> {
        let (status, v) = self.send("/oauth/device/code", None, Some(json!({ "client_id": self.id }))).await?;
        match status { 200 => {} 401 | 403 => return Err(Error::Unauthorized), s => return Err(Error::Status(s)) }
        let s = |k: &str| v[k].as_str().map(String::from).ok_or(Error::Data("respuesta de Trakt".into()));
        Ok(DeviceCode { device: s("device_code")?, user: s("user_code")?, url: s("verification_url")?, interval: v["interval"].as_u64().unwrap_or(5).max(1), expires: time::now() + v["expires_in"].as_i64().unwrap_or(600) })
    }
    /// Nada mientras el usuario no haya aceptado.
    pub async fn poll(&self, code: &DeviceCode) -> Result<Option<Token>> {
        let (status, v) = self.send("/oauth/device/token", None, Some(json!({ "code": code.device, "client_id": self.id, "client_secret": self.secret }))).await?;
        match status { 200 => token(&v).map(Some), 400 | 429 => Ok(None), 401 | 403 | 404 => Err(Error::Unauthorized), 410 | 418 => Err(Error::Timeout), s => Err(Error::Status(s)) }
    }
    pub async fn refresh(&self, old: &Token) -> Result<Token> {
        let (status, v) = self.send("/oauth/token", None, Some(json!({ "refresh_token": old.refresh, "client_id": self.id, "client_secret": self.secret, "redirect_uri": "urn:ietf:wg:oauth:2.0:oob", "grant_type": "refresh_token" }))).await?;
        match status { 200 => token(&v), 400 | 401 | 403 => Err(Error::Unauthorized), s => Err(Error::Status(s)) }
    }
    /// Añade al historial de Trakt.
    pub async fn push(&self, t: &Token, seen: &[Seen]) -> Result<()> {
        let mut movies = Vec::new();
        let mut shows = Vec::new();
        for s in seen.iter().filter(|s| s.imdb.starts_with("tt")) {
            let at = time::iso(s.at);
            match s.episode {
                None => movies.push(json!({ "watched_at": at, "ids": { "imdb": s.imdb } })),
                Some((season, n)) => shows.push(json!({ "ids": { "imdb": s.imdb }, "seasons": [{ "number": season, "episodes": [{ "number": n, "watched_at": at }] }] })),
            }
        }
        if movies.is_empty() && shows.is_empty() { return Ok(()) }
        match self.send("/sync/history", Some(&t.access), Some(json!({ "movies": movies, "shows": shows }))).await?.0 { 200..=299 => Ok(()), 401 | 403 => Err(Error::Unauthorized), s => Err(Error::Status(s)) }
    }
    /// Todo lo visto en la cuenta.
    pub async fn pull(&self, t: &Token) -> Result<Vec<Seen>> {
        let get = async |path: &str| match self.send(path, Some(&t.access), None).await? { (200, v) => Ok(v), (401 | 403, _) => Err(Error::Unauthorized), (s, _) => Err(Error::Status(s)) };
        let when = |v: &Value| v["last_watched_at"].as_str().and_then(time::parse).unwrap_or(0);
        let mut out = Vec::new();
        for m in get("/sync/watched/movies").await?.as_array().into_iter().flatten() {
            let Some(id) = m["movie"]["ids"]["imdb"].as_str() else { continue };
            out.push(Seen { imdb: id.into(), title: m["movie"]["title"].as_str().unwrap_or("").into(), episode: None, at: when(m) });
        }
        for s in get("/sync/watched/shows").await?.as_array().into_iter().flatten() {
            let Some(id) = s["show"]["ids"]["imdb"].as_str() else { continue };
            for season in s["seasons"].as_array().into_iter().flatten() {
                for e in season["episodes"].as_array().into_iter().flatten() {
                    let (Some(a), Some(b)) = (season["number"].as_u64(), e["number"].as_u64()) else { continue };
                    out.push(Seen { imdb: id.into(), title: s["show"]["title"].as_str().unwrap_or("").into(), episode: Some((a as u32, b as u32)), at: when(e) });
                }
            }
        }
        Ok(out)
    }
}
fn token(v: &Value) -> Result<Token> {
    let s = |k: &str| v[k].as_str().map(String::from).ok_or(Error::Data("respuesta de Trakt".into()));
    Ok(Token { access: s("access_token")?, refresh: s("refresh_token")?, expires: v["created_at"].as_i64().unwrap_or_else(time::now) + v["expires_in"].as_i64().unwrap_or(86_400) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn device_flow_and_sync() {
        let tries = std::sync::atomic::AtomicU32::new(0);
        let (base, log) = http::mock::serve(move |line, _| match line {
            "POST /oauth/device/code" => (200, r#"{"device_code":"d","user_code":"ABCD","verification_url":"https://trakt.tv/activate","expires_in":600,"interval":5}"#.into()),
            "POST /oauth/device/token" => if tries.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 { (400, "".into()) } else { (200, r#"{"access_token":"a","refresh_token":"r","expires_in":100,"created_at":1000}"#.into()) },
            "POST /sync/history" => (201, "{}".into()),
            "GET /sync/watched/movies" => (200, r#"[{"last_watched_at":"2026-01-01T00:00:00.000Z","movie":{"title":"M","ids":{"imdb":"tt1"}}},{"movie":{"ids":{"imdb":null}}}]"#.into()),
            "GET /sync/watched/shows" => (200, r#"[{"show":{"title":"S","ids":{"imdb":"tt2"}},"seasons":[{"number":1,"episodes":[{"number":3,"last_watched_at":"2026-01-02T00:00:00.000Z"}]}]}]"#.into()),
            _ => (401, "".into()),
        }).await;
        let mut c = Client::new(http::client().unwrap(), "id", "sec");
        c.base = base;
        let code = c.start().await.unwrap();
        assert_eq!(code.user, "ABCD");
        assert!(c.poll(&code).await.unwrap().is_none());
        let t = c.poll(&code).await.unwrap().unwrap();
        assert_eq!((t.access.as_str(), t.expires), ("a", 1100));
        assert!(matches!(c.refresh(&t).await, Err(Error::Unauthorized)));
        c.push(&t, &[Seen { imdb: "tt2".into(), title: "".into(), episode: Some((1, 3)), at: 0 }]).await.unwrap();
        assert!(log.lock().unwrap().last().unwrap().contains(r#""number":3,"watched_at":"1970-01-01T00:00:00.000Z""#));
        let seen = c.pull(&t).await.unwrap();
        assert_eq!(seen.iter().map(|s| (s.imdb.as_str(), s.episode)).collect::<Vec<_>>(), [("tt1", None), ("tt2", Some((1, 3)))]);
    }
}
