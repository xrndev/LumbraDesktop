//! Envío de vídeo a la tele: DLNA (la mayoría de teles) y Chromecast.
//! Cada orden es independiente: si la app se cierra, la tele no se queda colgada de una conexión.
use crate::http::{is_private, read_limited};
use crate::{Error, Result};
use rust_cast::CastDevice;
use rust_cast::channels::media::{Media, StreamType};
use rust_cast::channels::receiver::CastDeviceApp;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;

#[derive(Debug, Clone, PartialEq)]
enum Way { Dlna(String), Chromecast(String, u16) }
/// `local`: dirección de este equipo en la red de la tele.
#[derive(Debug, Clone, PartialEq)]
pub struct Device { pub name: String, pub local: Ipv4Addr, way: Way }

const AV: &str = "urn:schemas-upnp-org:service:AVTransport:1";

/// Busca teles durante unos segundos.
pub async fn discover(client: &reqwest::Client) -> Vec<Device> {
    let ips: Vec<Ipv4Addr> = if_addrs::get_if_addrs().unwrap_or_default().into_iter()
        .filter_map(|i| match i.ip() { IpAddr::V4(v) if v.is_private() => Some(v), _ => None }).collect();
    // Con varias tarjetas de red hay que preguntar por cada una.
    let dlna = futures_util::future::join_all(ips.into_iter().map(|ip| async move { search(client, ip, SocketAddr::from(([239, 255, 255, 250], 1900))).await.unwrap_or_default() }));
    let chromecast = tokio::task::spawn_blocking(chromecasts);
    let (a, b) = futures_util::future::join(dlna, chromecast).await;
    let mut seen = HashSet::new();
    let mut out: Vec<Device> = a.into_iter().flatten().chain(b.unwrap_or_default()).filter(|d| seen.insert(format!("{:?}", d.way))).collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

async fn search(client: &reqwest::Client, ip: Ipv4Addr, to: SocketAddr) -> Result<Vec<Device>> {
    let io = |e: std::io::Error| Error::Network(e.to_string());
    let s = UdpSocket::bind((ip, 0)).await.map_err(io)?;
    let ask = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {AV}\r\n\r\n");
    // UDP puede perderse por el camino: se pregunta dos veces.
    for _ in 0..2 { s.send_to(ask.as_bytes(), to).await.map_err(io)?; }
    let mut found = HashSet::new();
    let mut buf = [0u8; 2048];
    let end = tokio::time::Instant::now() + Duration::from_millis(3500);
    while let Ok(r) = tokio::time::timeout_at(end, s.recv_from(&mut buf)).await {
        // En Windows una respuesta ICMP llega como error de lectura.
        let Ok((n, from)) = r else { continue };
        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
        let Some(url) = text.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("location")).and_then(|(_, v)| reqwest::Url::parse(v.trim()).ok())) else { continue };
        // Solo quien responde: nadie puede dirigir la app a otra máquina.
        if url.scheme() == "http" && url.host_str() == Some(&from.ip().to_string()) && is_private(from.ip()) && found.len() < 32 { found.insert(url); }
    }
    Ok(futures_util::future::join_all(found.into_iter().map(|u| describe(client, u, ip))).await.into_iter().flatten().collect())
}
async fn describe(client: &reqwest::Client, url: reqwest::Url, local: Ipv4Addr) -> Option<Device> {
    let r = client.get(url.clone()).timeout(Duration::from_secs(4)).send().await.ok()?;
    let xml = String::from_utf8_lossy(&read_limited(r, 1 << 20).await.ok()?).into_owned();
    let service = xml.split("<service>").skip(1).find(|s| tag(s, "serviceType").is_some_and(|t| t.contains(":AVTransport:")))?;
    let control = url.join(&tag(service, "controlURL")?).ok()?;
    if control.host_str() != url.host_str() { return None }
    Some(Device { name: tag(&xml, "friendlyName").unwrap_or_else(|| "DLNA".into()), local, way: Way::Dlna(control.into()) })
}

/// Contenido de la primera etiqueta con ese nombre.
fn tag(xml: &str, name: &str) -> Option<String> {
    let (_, rest) = xml.split_once(&format!("<{name}>"))?;
    let v = rest.split_once(&format!("</{name}>"))?.0;
    Some(v.trim().replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}
fn escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }
fn clock(s: f64) -> String { let s = s.max(0.0) as u64; format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
fn seconds(t: &str) -> Option<f64> { t.split(':').try_fold(0.0, |a, p| Some(a * 60.0 + p.parse::<f64>().ok()?)) }

async fn soap(client: &reqwest::Client, control: &str, action: &str, args: &str) -> Result<String> {
    let body = format!(r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{AV}"><InstanceID>0</InstanceID>{args}</u:{action}></s:Body></s:Envelope>"#);
    let r = client.post(control).timeout(Duration::from_secs(10)).header("content-type", "text/xml; charset=\"utf-8\"").header("soapaction", format!("\"{AV}#{action}\"")).body(body).send().await?;
    let status = r.status();
    let text = String::from_utf8_lossy(&read_limited(r, 1 << 20).await?).into_owned();
    if status.is_success() { Ok(text) } else { Err(tag(&text, "errorDescription").map_or(Error::Status(status.as_u16()), Error::Service)) }
}

fn chromecasts() -> Vec<Device> {
    let Ok(daemon) = mdns_sd::ServiceDaemon::new() else { return vec![] };
    let mut out = Vec::new();
    if let Ok(rx) = daemon.browse("_googlecast._tcp.local.") {
        let end = std::time::Instant::now() + Duration::from_millis(3500);
        while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            let mdns_sd::ServiceEvent::ServiceResolved(i) = e else { continue };
            let Some(host) = i.get_addresses_v4().into_iter().find(|a| a.is_private()) else { continue };
            // No envía nada: solo pregunta al sistema por qué tarjeta se llega.
            let local = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| { s.connect((host, 9))?; s.local_addr() });
            let Ok(SocketAddr::V4(local)) = local else { continue };
            out.push(Device { name: i.get_property_val_str("fn").unwrap_or("Chromecast").into(), local: *local.ip(), way: Way::Chromecast(host.to_string(), i.get_port()) });
        }
    }
    let _ = daemon.shutdown();
    out
}

/// Conecta con el Chromecast y con el reproductor que tenga abierto. Devuelve también su sesión de vídeo.
fn session(host: &str, port: u16) -> std::result::Result<(CastDevice<'static>, String, i32, f64, f64), rust_cast::errors::Error> {
    let none = || rust_cast::errors::Error::Internal("no hay nada en marcha".into());
    let d = CastDevice::connect_without_host_verification(host.to_string(), port)?;
    d.connection.connect("receiver-0")?;
    let app = d.receiver.get_status()?.applications.into_iter().find(|a| a.app_id == CastDeviceApp::DefaultMediaReceiver.to_string()).ok_or_else(none)?;
    d.connection.connect(app.transport_id.as_str())?;
    let s = d.media.get_status(app.transport_id.as_str(), None)?.entries.into_iter().next().ok_or_else(none)?;
    let (at, total) = (s.current_time.unwrap_or(0.0) as f64, s.media.and_then(|m| m.duration).unwrap_or(0.0) as f64);
    Ok((d, app.transport_id, s.media_session_id, at, total))
}

impl Device {
    async fn blocking<T: Send + 'static>(&self, f: impl FnOnce() -> std::result::Result<T, rust_cast::errors::Error> + Send + 'static) -> Result<T> {
        match tokio::time::timeout(Duration::from_secs(20), tokio::task::spawn_blocking(f)).await {
            Ok(Ok(r)) => r.map_err(|e| Error::Service(e.to_string())),
            Ok(Err(e)) => Err(Error::Service(e.to_string())),
            Err(_) => Err(Error::Timeout),
        }
    }
    /// Empieza a reproducir `url` en la tele desde el segundo `start`.
    pub async fn play(&self, client: &reqwest::Client, url: &str, title: &str, mime: &str, start: f64) -> Result<()> {
        match &self.way {
            Way::Dlna(c) => {
                let meta = format!(r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="0" parentID="-1" restricted="1"><dc:title>{}</dc:title><upnp:class>object.item.videoItem</upnp:class><res protocolInfo="http-get:*:{mime}:DLNA.ORG_OP=01">{}</res></item></DIDL-Lite>"#, escape(title), escape(url));
                // Algunas teles no aceptan otro vídeo hasta parar el anterior.
                let _ = soap(client, c, "Stop", "").await;
                soap(client, c, "SetAVTransportURI", &format!("<CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>", escape(url), escape(&meta))).await?;
                soap(client, c, "Play", "<Speed>1</Speed>").await?;
                if start > 5.0 {
                    // Hasta que no carga el vídeo rechaza los saltos.
                    for _ in 0..10 {
                        tokio::time::sleep(Duration::from_millis(800)).await;
                        if self.seek(client, start).await.is_ok() { break }
                    }
                }
                Ok(())
            }
            Way::Chromecast(host, port) => {
                let (host, port, url, mime) = (host.clone(), *port, url.to_string(), mime.to_string());
                self.blocking(move || {
                    let d = CastDevice::connect_without_host_verification(host.clone(), port)?;
                    d.connection.connect("receiver-0")?;
                    let app = d.receiver.launch_app(&CastDeviceApp::DefaultMediaReceiver)?;
                    d.connection.connect(app.transport_id.as_str())?;
                    d.media.load(app.transport_id.as_str(), app.session_id.as_str(), &Media { content_id: url, stream_type: StreamType::Buffered, content_type: mime, metadata: None, duration: None })?;
                    if start > 5.0 && let Ok((d, to, id, ..)) = session(&host, port) { let _ = d.media.seek(to.as_str(), id, Some(start as f32), None); }
                    Ok(())
                }).await
            }
        }
    }
    pub async fn seek(&self, client: &reqwest::Client, to: f64) -> Result<()> {
        match &self.way {
            Way::Dlna(c) => soap(client, c, "Seek", &format!("<Unit>REL_TIME</Unit><Target>{}</Target>", clock(to))).await.map(drop),
            Way::Chromecast(h, p) => { let (h, p) = (h.clone(), *p); self.blocking(move || { let (d, t, id, ..) = session(&h, p)?; d.media.seek(t.as_str(), id, Some(to as f32), None).map(drop) }).await }
        }
    }
    pub async fn pause(&self, client: &reqwest::Client, on: bool) -> Result<()> {
        match &self.way {
            Way::Dlna(c) => if on { soap(client, c, "Pause", "").await } else { soap(client, c, "Play", "<Speed>1</Speed>").await }.map(drop),
            Way::Chromecast(h, p) => { let (h, p) = (h.clone(), *p); self.blocking(move || { let (d, t, id, ..) = session(&h, p)?; if on { d.media.pause(t.as_str(), id) } else { d.media.play(t.as_str(), id) }.map(drop) }).await }
        }
    }
    pub async fn stop(&self, client: &reqwest::Client) -> Result<()> {
        match &self.way {
            Way::Dlna(c) => soap(client, c, "Stop", "").await.map(drop),
            Way::Chromecast(h, p) => { let (h, p) = (h.clone(), *p); self.blocking(move || { let (d, t, id, ..) = session(&h, p)?; d.media.stop(t.as_str(), id).map(drop) }).await }
        }
    }
    /// Segundo por el que va y duración.
    pub async fn position(&self, client: &reqwest::Client) -> Result<(f64, f64)> {
        match &self.way {
            Way::Dlna(c) => {
                let x = soap(client, c, "GetPositionInfo", "").await?;
                let t = |n: &str| tag(&x, n).and_then(|t| seconds(&t)).unwrap_or(0.0);
                Ok((t("RelTime"), t("TrackDuration")))
            }
            Way::Chromecast(h, p) => { let (h, p) = (h.clone(), *p); self.blocking(move || session(&h, p).map(|s| (s.3, s.4))).await }
        }
    }
}

/// Respuestas de una tele DLNA de mentira.
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn finds_and_controls_a_tv() {
        let (base, log) = crate::http::mock::serve(|line, body| match line {
            "GET /d.xml" => (200, "<root><device><friendlyName>Salón &amp; cine</friendlyName><serviceList><service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/no</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/av</controlURL></service></serviceList></device></root>".into()),
            "POST /av" if body.contains("u:GetPositionInfo") => (200, "<TrackDuration>1:00:00</TrackDuration><RelTime>0:01:30.500</RelTime>".into()),
            "POST /av" if body.contains("u:Pause") => (500, "<errorDescription>Transition not available</errorDescription>".into()),
            _ => (200, String::new()),
        }).await;
        let tv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let to = tv.local_addr().unwrap();
        let location = base.clone();
        tokio::spawn(async move {
            let mut b = [0u8; 999];
            let (_, from) = tv.recv_from(&mut b).await.unwrap();
            // La segunda dirige a otra máquina y se ignora.
            for l in [format!("{location}/d.xml"), "http://10.9.9.9/d.xml".into()] { tv.send_to(format!("HTTP/1.1 200 OK\r\nLocation: {l}\r\n\r\n").as_bytes(), from).await.unwrap(); }
        });
        let c = crate::http::client().unwrap();
        let found = search(&c, Ipv4Addr::LOCALHOST, to).await.unwrap();
        assert_eq!(found, [Device { name: "Salón & cine".into(), local: Ipv4Addr::LOCALHOST, way: Way::Dlna(format!("{base}/av")) }]);
        found[0].play(&c, "http://1.2.3.4/a?b&c", "Tom & Jerry", "video/mp4", 0.0).await.unwrap();
        assert_eq!(found[0].position(&c).await.unwrap(), (90.5, 3600.0));
        found[0].seek(&c, 3725.0).await.unwrap();
        assert!(matches!(found[0].pause(&c, true).await, Err(Error::Service(e)) if e == "Transition not available"));
        let log = log.lock().unwrap().join("\n");
        assert!(log.contains("<CurrentURI>http://1.2.3.4/a?b&amp;c</CurrentURI>") && log.contains("Tom &amp;amp; Jerry") && log.contains("<Target>1:02:05</Target>"));
    }
}
