//! Servidor mínimo en la red local para que una tele lea el vídeo que se le envía.
//! Solo sirve ese vídeo, en una ruta imposible de adivinar, y se cierra al soltarlo.
use crate::{Error, Result};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
pub enum Origin { File(PathBuf), Url(String, Vec<(String, String)>) }

pub struct Share { pub url: String, task: tokio::task::JoinHandle<()> }
impl Drop for Share { fn drop(&mut self) { self.task.abort() } }

/// Tipo del contenido según la extensión.
pub fn mime(name: &str) -> &'static str {
    let path = name.split(['?', '#']).next().unwrap_or("");
    match path.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
        "mp4" | "m4v" | "mov" => "video/mp4", "webm" => "video/webm", "avi" => "video/x-msvideo", "ts" | "m2ts" => "video/mp2t", _ => "video/x-matroska",
    }
}

impl Share {
    pub async fn start(client: reqwest::Client, ip: Ipv4Addr, origin: Origin, mime: &'static str) -> Result<Self> {
        let io = |e: std::io::Error| Error::Storage(e.to_string());
        let mut key = [0u8; 16];
        getrandom::fill(&mut key).map_err(|e| Error::Storage(e.to_string()))?;
        let listener = TcpListener::bind((ip, 0)).await.map_err(io)?;
        let path = format!("/{}", crate::download::hex(&key));
        let url = format!("http://{}{path}", listener.local_addr().map_err(io)?);
        let shared = Arc::new((client, origin, path, mime));
        let task = tokio::spawn(async move {
            // Al cerrar el servidor se cortan también las conexiones abiertas.
            let mut open = tokio::task::JoinSet::new();
            loop {
                while open.try_join_next().is_some() {}
                let Ok((s, _)) = listener.accept().await else { tokio::time::sleep(Duration::from_millis(200)).await; continue };
                if open.len() >= 16 { continue }
                let shared = shared.clone();
                open.spawn(async move { let _ = answer(s, &shared.0, &shared.1, &shared.2, shared.3).await; });
            }
        });
        Ok(Self { url, task })
    }
}

/// "bytes=5-" o "bytes=5-9", dentro del tamaño. Nada si no se pide un tramo válido.
fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = value.trim().strip_prefix("bytes=")?.split_once('-')?;
    let last = size.checked_sub(1)?;
    if a.is_empty() { return Some((size.saturating_sub(b.parse().ok()?), last)) }
    let a: u64 = a.parse().ok()?;
    let b = if b.is_empty() { last } else { b.parse::<u64>().ok()?.min(last) };
    (a <= b).then_some((a, b))
}

async fn answer(mut s: TcpStream, client: &reqwest::Client, origin: &Origin, path: &str, mime: &str) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut buf = [0u8; 2048];
    let read = async {
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = s.read(&mut buf).await?;
            if n == 0 || head.len() > 16_384 { return Err(std::io::Error::from(std::io::ErrorKind::InvalidData)) }
            head.extend_from_slice(&buf[..n]);
        }
        Ok(())
    };
    tokio::time::timeout(Duration::from_secs(10), read).await??;
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let (method, asked) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    if asked != path { return s.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await }
    if !matches!(method, "GET" | "HEAD") { return s.write_all(b"HTTP/1.1 405 Method Not Allowed\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await }
    let wanted = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("range")).map(|(_, v)| v.trim().to_string()));
    // DLNA.ORG_OP=01: se puede saltar por bytes.
    let common = format!("content-type: {mime}\r\naccept-ranges: bytes\r\ntransferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: DLNA.ORG_OP=01;DLNA.ORG_CI=0\r\nconnection: close\r\n");
    match origin {
        Origin::File(p) => {
            let mut f = tokio::fs::File::open(p).await?;
            let size = f.metadata().await?.len();
            let part = wanted.as_deref().and_then(|w| range(w, size));
            let (a, len) = part.map_or((0, size), |(a, b)| (a, b - a + 1));
            let status = part.map_or("200 OK\r\n".into(), |(a, b)| format!("206 Partial Content\r\ncontent-range: bytes {a}-{b}/{size}\r\n"));
            s.write_all(format!("HTTP/1.1 {status}content-length: {len}\r\n{common}\r\n").as_bytes()).await?;
            if method == "HEAD" { return Ok(()) }
            f.seek(std::io::SeekFrom::Start(a)).await?;
            tokio::io::copy(&mut f.take(len), &mut s).await?;
        }
        Origin::Url(url, headers) => {
            // Siempre GET: muchos servidores no responden bien a HEAD.
            let mut q = client.get(url).timeout(Duration::from_secs(6 * 3600)).header("accept-encoding", "identity");
            for (k, v) in headers { q = q.header(k, v) }
            if let Some(w) = &wanted { q = q.header("range", w) }
            let Ok(mut r) = q.send().await else { return s.write_all(b"HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await };
            let mut out = format!("HTTP/1.1 {} X\r\n{common}", r.status().as_u16());
            for k in ["content-length", "content-range"] { if let Some(v) = r.headers().get(k).and_then(|v| v.to_str().ok()) { out += &format!("{k}: {v}\r\n") } }
            s.write_all(format!("{out}\r\n").as_bytes()).await?;
            if method == "HEAD" { return Ok(()) }
            while let Ok(Some(c)) = r.chunk().await { s.write_all(&c).await? }
        }
    }
    s.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn serves_ranges_only_at_the_secret_path() {
        let path = std::env::temp_dir().join(format!("lumbra-red-{}.mkv", std::process::id()));
        std::fs::write(&path, b"0123456789").unwrap();
        let c = crate::http::client().unwrap();
        let file = Share::start(c.clone(), Ipv4Addr::LOCALHOST, Origin::File(path.clone()), mime("a.mkv")).await.unwrap();
        // Otro servidor delante del primero, como cuando el vídeo viene de internet.
        let web = Share::start(c.clone(), Ipv4Addr::LOCALHOST, Origin::Url(file.url.clone(), vec![]), mime("a.mp4?x=1")).await.unwrap();
        for u in [&file.url, &web.url] {
            assert_eq!(c.get(u).send().await.unwrap().text().await.unwrap(), "0123456789");
            let r = c.get(u).header("range", "bytes=3-5").send().await.unwrap();
            assert_eq!((r.status().as_u16(), r.headers()["content-range"].to_str().unwrap().to_string()), (206, "bytes 3-5/10".into()));
            assert_eq!(r.text().await.unwrap(), "345");
        }
        let base = file.url.rsplit_once('/').unwrap().0.to_string();
        assert_eq!(c.get(format!("{base}/otra")).send().await.unwrap().status().as_u16(), 404);
        drop((file, web));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(c.get(base).send().await.is_err());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn ranges() {
        assert_eq!([range("bytes=0-", 10), range("bytes=-3", 10), range("bytes=2-99", 10), range("bytes=10-", 10), range("x", 10), range("bytes=0-", 0)], [Some((0, 9)), Some((7, 9)), Some((2, 9)), None, None, None]);
    }
}
