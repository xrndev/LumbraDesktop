//! Descargas a disco: ficheros de la aplicación, con su huella SHA-256, y vídeos, que se pueden interrumpir y continuar.
use crate::store::Store;
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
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

/// Lo que va pasando en la cola.
pub enum Report<'a> { Working { title: &'a str, done: u64, total: u64, speed: i64 }, Waiting { title: &'a str }, Done { title: &'a str, size: u64 }, Failed { title: &'a str } }

/// Descarga una tras otra las pendientes hasta que no quede ninguna. En Android la lleva un servicio aparte, así que
/// las órdenes de pausar, quitar o cambiar de fuente llegan por la base de datos.
pub async fn work(store: &Store, client: &reqwest::Client, allowed: impl Fn() -> bool, report: impl Fn(Report)) -> Result<()> {
    while let Some(o) = store.offline(None)?.into_iter().find(|o| o.pending()) {
        let title = o.title.as_str();
        if !allowed() {
            store.beat_offline(o.id, o.done, o.total, -1)?;
            report(Report::Waiting { title });
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        }
        let path = Path::new(&o.path);
        let (done, total) = (AtomicU64::new(o.done), AtomicU64::new(o.total));
        let result = {
            let job = async {
                if let Some(d) = path.parent() { tokio::fs::create_dir_all(d).await.map_err(|e| Error::Storage(e.to_string()))? }
                video(client, &o.url, &o.headers, path, |d, t| { done.store(d, Relaxed); total.store(t, Relaxed) }).await
            };
            tokio::pin!(job);
            let mut clock = tokio::time::interval(Duration::from_secs(1));
            let (mut last, mut speed) = (None::<u64>, 0.0);
            loop {
                tokio::select! {
                    r = &mut job => break Some(r),
                    _ = clock.tick() => {
                        let (d, t) = (done.load(Relaxed), total.load(Relaxed));
                        let now = last.map_or(0.0, |l| d.saturating_sub(l) as f64);
                        speed = if speed == 0.0 { now } else { speed * 0.7 + now * 0.3 };
                        last = Some(d);
                        let same = store.beat_offline(o.id, d, t, speed as i64)?.is_some_and(|n| n.pending() && n.url == o.url && n.path == o.path);
                        if !same || !allowed() { break None }
                        report(Report::Working { title, done: d, total: t, speed: speed as i64 });
                    }
                }
            }
        };
        match result {
            Some(Ok(size)) => if store.finish_offline(o.id, size)? { report(Report::Done { title, size }) } else { let _ = tokio::fs::remove_file(path).await; },
            Some(Err(e)) => {
                // Los enlaces caducan: hay que volver a elegir la fuente.
                let code = match e { Error::Status(401 | 403 | 404 | 410) => "enlace".into(), Error::NoVideo => "formato".into(), e => e.to_string() };
                store.fail_offline(o.id, &code)?;
                report(Report::Failed { title });
            }
            // Quitada o con otra fuente: lo que hubiera a medias no sirve.
            None => if store.offline(None)?.iter().all(|n| n.id != o.id || n.path != o.path) { let _ = tokio::fs::remove_file(partial(path)).await; },
        }
    }
    Ok(())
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
    async fn queue() {
        use crate::store::Offline;
        let dir = std::env::temp_dir().join(format!("lumbra-cola-{}", std::process::id()));
        let (good, _) = crate::http::mock::serve(|_, _| (200, "hola".into())).await;
        let (bad, _) = crate::http::mock::serve(|_, _| (404, "".into())).await;
        let s = Store::in_memory().unwrap();
        for (v, url) in [("a", &good), ("b", &bad), ("c", &good), ("d", &good)] { s.add_offline(&Offline { profile: 1, video: v.into(), title: v.into(), url: url.clone(), path: dir.join(v).to_string_lossy().into(), ..Default::default() }).unwrap(); }
        s.pause_offline(3, true).unwrap();
        let log = std::sync::Mutex::new(String::new());
        // El wifi tarda en llegar una vez.
        let tries = AtomicU64::new(0);
        work(&s, &crate::http::client().unwrap(), || tries.fetch_add(1, Relaxed) > 0, |r| match r {
            Report::Waiting { .. } => log.lock().unwrap().push('w'), Report::Done { title, size: 4 } => log.lock().unwrap().push_str(title), Report::Failed { .. } => log.lock().unwrap().push('x'), _ => {}
        }).await.unwrap();
        assert_eq!(*log.lock().unwrap(), "waxd");
        let all = s.offline(None).unwrap();
        assert_eq!(all.iter().map(|o| (o.ready, o.paused, o.error.as_deref())).collect::<Vec<_>>(), [(true, false, None), (false, false, Some("enlace")), (false, true, None), (true, false, None)]);
        assert!(all[0].url.is_empty() && !all[0].active());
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
