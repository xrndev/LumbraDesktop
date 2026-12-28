//! Clientes HTTP y lectura con límite de tamaño.
use crate::{Error, Result};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

const AGENT: &str = concat!("Lumbra/", env!("CARGO_PKG_VERSION"));

fn builder() -> reqwest::ClientBuilder {
    let b = reqwest::Client::builder();
    #[cfg(target_os = "android")]
    let b = b.tls_certs_only(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().filter_map(|c| reqwest::Certificate::from_der(c).ok()));
    b
        .user_agent(AGENT)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .pool_idle_timeout(Duration::from_secs(60))
}

pub fn client() -> Result<reqwest::Client> {
    Ok(builder().build()?)
}

/// Direcciones de la red local o del propio equipo, vedadas a los plugins.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified() || v.is_broadcast() || v.is_multicast()
                || o[0] == 0 || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v4) => is_private(v4.into()),
            None => v.is_loopback() || v.is_unspecified() || v.is_multicast() || matches!(v.segments()[0] & 0xffc0, 0xfe80 | 0xfec0) || v.segments()[0] & 0xfe00 == 0xfc00,
        },
    }
}

pub fn is_public_url(url: &reqwest::Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = url.host_str() else { return false };
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => !is_private(ip),
        Err(_) => true, // Los nombres se comprueban al resolverlos.
    }
}

struct PublicOnly;
impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0)).await?.filter(|a| !is_private(a.ip())).collect();
            if found.is_empty() {
                return Err("dirección no permitida".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Cliente para código de terceros: no alcanza la red local ni siquiera con redirecciones o DNS.
pub fn sandboxed_client() -> Result<reqwest::Client> {
    Ok(builder()
        .no_proxy()
        .dns_resolver(Arc::new(PublicOnly))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() > 8 || !is_public_url(a.url()) { a.stop() } else { a.follow() }
        }))
        .build()?)
}

pub async fn read_limited(mut r: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    if r.content_length().is_some_and(|n| n > max as u64) {
        return Err(Error::TooLarge);
    }
    let mut out = Vec::new();
    while let Some(chunk) = r.chunk().await? {
        if out.len() + chunk.len() > max {
            return Err(Error::TooLarge);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod mock {
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Servidor mínimo: `reply` recibe "MÉTODO /ruta" y el cuerpo, y devuelve estado y JSON.
    pub async fn serve(reply: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let (log, reply) = (Arc::new(Mutex::new(Vec::new())), Arc::new(reply));
        let seen = log.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let (reply, seen) = (reply.clone(), seen.clone());
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let (head, body) = loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 { return }
                        buf.extend_from_slice(&tmp[..n]);
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        if let Some((h, b)) = text.split_once("\r\n\r\n") {
                            let need = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").and_then(|v| v.parse::<usize>().ok())).unwrap_or(0);
                            if b.len() >= need { break (h.to_string(), b.to_string()) }
                        }
                    };
                    let line = head.lines().next().unwrap().trim_end_matches(" HTTP/1.1").to_string();
                    let (status, json) = reply(&line, &body);
                    seen.lock().unwrap().push(format!("{line} {body}"));
                    let _ = s.write_all(format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{json}", json.len()).as_bytes()).await;
                });
            }
        });
        (base, log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ranges() {
        for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fe80::1", "fd00::1", "::ffff:192.168.1.1"] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "2606:4700::1111"] { assert!(!is_private(ip.parse().unwrap()), "{ip}"); }
    }

    #[tokio::test]
    async fn sandbox_cannot_reach_localhost_by_name() {
        let (base, log) = mock::serve(|_, _| (200, "{}".into())).await;
        let port = base.rsplit(':').next().unwrap();
        assert!(sandboxed_client().unwrap().get(format!("http://localhost:{port}/")).send().await.is_err());
        assert!(log.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn body_limit() {
        let (base, _) = mock::serve(|_, _| (200, "x".repeat(100))).await;
        let c = client().unwrap();
        assert!(matches!(read_limited(c.get(&base).send().await.unwrap(), 99).await, Err(Error::TooLarge)));
        assert_eq!(read_limited(c.get(&base).send().await.unwrap(), 100).await.unwrap().len(), 100);
    }
}

/// Escribe la misma lista de certificados como fichero, que es como la lee el reproductor.
#[cfg(target_os = "android")]
pub fn write_certs(path: &std::path::Path) -> std::io::Result<()> {
    use base64::Engine;
    let mut pem = String::new();
    for c in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
        pem.push_str("-----BEGIN CERTIFICATE-----\n");
        for line in base64::engine::general_purpose::STANDARD.encode(c).as_bytes().chunks(64) { pem.push_str(&String::from_utf8_lossy(line)); pem.push('\n'); }
        pem.push_str("-----END CERTIFICATE-----\n");
    }
    std::fs::write(path, pem)
}
