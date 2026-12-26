//! Descargas a disco: ficheros de la aplicación, con su huella SHA-256, y vídeos, que se pueden interrumpir y continuar.
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

/// Descarga `url` en `path`. El fichero solo aparece con ese nombre si su huella es la esperada.
pub async fn file(client: &reqwest::Client, url: &str, sha256: &str, path: &Path, progress: impl Fn(u64)) -> Result<()> {
    let io = |e: std::io::Error| Error::Storage(e.to_string());
    let part = path.with_extension("descarga");
    let get = async {
        let mut r = client.get(url).timeout(Duration::from_secs(3600)).send().await?;
        if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
        let mut out = tokio::fs::File::create(&part).await.map_err(io)?;
        let (mut hash, mut size) = (Sha256::new(), 0);
        while let Some(chunk) = r.chunk().await? {
            size += chunk.len() as u64;
            if size > 2 << 30 { return Err(Error::TooLarge) }
            hash.update(&chunk);
            out.write_all(&chunk).await.map_err(io)?;
            progress(size);
        }
        out.flush().await.map_err(io)?;
        if hex(&hash.finalize()) != sha256.to_lowercase() { return Err(Error::Data("la descarga no coincide con la original".into())) }
        Ok(())
    };
    let r = get.await;
    if r.is_err() { let _ = tokio::fs::remove_file(&part).await; return r }
    tokio::fs::rename(&part, path).await.map_err(io)
}

/// Fichero a medias de una descarga.
pub fn partial(path: &Path) -> PathBuf { let mut p = path.as_os_str().to_owned(); p.push(".parte"); p.into() }

/// Descarga un vídeo y continúa donde se quedó si el servidor lo permite. Devuelve su tamaño.
/// `progress` recibe lo bajado y el total, si se conoce. Soltar el futuro la pausa.
pub async fn video(client: &reqwest::Client, url: &str, headers: &[(String, String)], path: &Path, progress: impl Fn(u64, u64)) -> Result<u64> {
    let io = |e: std::io::Error| Error::Storage(e.to_string());
    let part = partial(path);
    // Lo último escrito al pausar puede estar aún de camino al disco.
    if part.exists() { tokio::time::sleep(Duration::from_millis(300)).await }
    let mut done = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
    let mut failures = 0;
    loop {
        let start = done;
        let mut q = client.get(url).timeout(Duration::from_secs(48 * 3600)).header("accept-encoding", "identity");
        for (k, v) in headers { q = q.header(k, v) }
        if done > 0 { q = q.header("range", format!("bytes={done}-")) }
        let step = async {
            let mut r = q.send().await?;
            let status = r.status().as_u16();
            let range = r.headers().get("content-range").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let whole = range.rsplit('/').next().and_then(|t| t.parse::<u64>().ok());
            // 416: ya estaba entero.
            if status == 416 && done > 0 && whole == Some(done) { return Ok(done) }
            if !r.status().is_success() { return Err(Error::Status(status)) }
            let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
            if kind.starts_with("text/") || kind.contains("mpegurl") || kind.contains("json") || kind.contains("dash+xml") { return Err(Error::NoVideo) }
            // Sin soporte de tramos hay que empezar de nuevo.
            let follow = status == 206 && range.starts_with(&format!("bytes {done}-"));
            if status == 206 && !follow { return Err(Error::Data("tramo inesperado".into())) }
            if !follow { done = 0 }
            let total = whole.filter(|_| follow).or_else(|| r.content_length().map(|n| n + done)).unwrap_or(0);
            let mut out = tokio::fs::OpenOptions::new().create(true).write(true).append(follow).truncate(!follow).open(&part).await.map_err(io)?;
            progress(done, total);
            // Un servidor que deja de enviar no debe bloquear la cola para siempre.
            while let Some(c) = tokio::time::timeout(Duration::from_secs(60), r.chunk()).await.map_err(|_| Error::Timeout)?? {
                out.write_all(&c).await.map_err(io)?;
                done += c.len() as u64;
                progress(done, total);
            }
            out.flush().await.map_err(io)?;
            if total > 0 && done < total { return Err(Error::Network("conexión cortada".into())) }
            Ok(done)
        }.await;
        match step {
            Ok(n) if n > 0 => { tokio::fs::rename(&part, path).await.map_err(io)?; return Ok(n) }
            Ok(_) => return Err(Error::NoVideo),
            Err(Error::Network(_) | Error::Timeout) if failures < 5 => {
                failures = if done > start { 1 } else { failures + 1 };
                tokio::time::sleep(Duration::from_secs(2 * failures)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn resumes_video() {
        let dir = std::env::temp_dir().join(format!("lumbra-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("origen.mkv"), b"0123456789").unwrap();
        let c = crate::http::client().unwrap();
        let s = crate::share::Share::start(c.clone(), std::net::Ipv4Addr::LOCALHOST, crate::share::Origin::File(dir.join("origen.mkv")), "video/x-matroska").await.unwrap();
        let path = dir.join("copia.mkv");
        std::fs::write(partial(&path), b"0123").unwrap();
        let seen = std::sync::Mutex::new(vec![]);
        assert_eq!(video(&c, &s.url, &[], &path, |a, b| seen.lock().unwrap().push((a, b))).await.unwrap(), 10);
        assert_eq!((std::fs::read(&path).unwrap(), partial(&path).exists(), seen.lock().unwrap()[0]), (b"0123456789".to_vec(), false, (4, 10)));
        // Una página de error no es un vídeo, y un servidor sin tramos obliga a empezar de cero.
        let (base, _) = crate::http::mock::serve(|_, _| (200, "hola".into())).await;
        std::fs::write(partial(&path), b"zz").unwrap();
        assert_eq!(video(&c, &base, &[], &path, |_, _| {}).await.unwrap(), 4);
        assert_eq!(std::fs::read(&path).unwrap(), b"hola");
        let (bad, _) = crate::http::mock::serve(|_, _| (404, "".into())).await;
        assert!(matches!(video(&c, &bad, &[], &path, |_, _| {}).await, Err(Error::Status(404))));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[tokio::test]
    async fn checks_hash() {
        let (base, _) = crate::http::mock::serve(|_, _| (200, "hola".into())).await;
        let c = crate::http::client().unwrap();
        let path = std::env::temp_dir().join(format!("lumbra-descarga-{}", std::process::id()));
        assert!(file(&c, &base, "00", &path, |_| {}).await.is_err());
        assert!(!path.exists() && !path.with_extension("descarga").exists());
        file(&c, &base, "B221D9DBB083A7F33428D7C2A3C3198AE925614D70210E28716CCAA7CD4DDB79", &path, |_| {}).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hola");
        std::fs::remove_file(path).unwrap();
    }
}
