//! Mandar en otro aparato de la misma red y seguir en él lo que se ve aquí.
//!
//! Se emparejan una vez con un código (`transfer`), que entrega una clave al azar solo para esos dos. Después cada
//! conexión saca de ella dos claves nuevas, una por sentido, y numera los mensajes: no valen repetidos ni cambiados.
use crate::together::Show;
use crate::{Error, Result, sync, transfer};
use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::hmac;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::net::Ipv4Addr;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const PORT: u16 = 47_611;
const HEAD: &[u8; 8] = b"LUMBRAR1";
const LIMIT: usize = 64 << 10;
/// Sin noticias del otro en este tiempo, la conexión se da por muerta. Los dos hablan más a menudo.
pub const SILENCE: Duration = Duration::from_secs(12);

/// Un aparato emparejado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Peer { pub name: String, pub key: String, /** Última dirección conocida. */ #[serde(default)] pub ip: String }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Press { Up, Down, Left, Right, Ok, Back, Home }

/// Lo que pide el mando.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ask {
    /// Solo para que se sepa que sigue ahí.
    Here,
    Press(Press), Text(String), Pause(bool), By(f32), To(f32), Next, Volume(f32),
    Open { show: Show, at: f64 },
}
/// Lo que cuenta el aparato que obedece.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub title: String, pub show: Option<Show>, pub paused: bool, pub position: f32, pub duration: f32, pub volume: f32, pub next: bool,
    /// Hay un campo de texto esperando.
    pub typing: bool,
    /// No admite que se le abra nada: perfil infantil o aún sin elegir.
    pub closed: bool,
}

fn io(e: std::io::Error) -> Error { Error::Network(e.to_string()) }
fn random<const N: usize>() -> Result<[u8; N]> { let mut b = [0; N]; getrandom::fill(&mut b).map_err(|e| Error::Storage(e.to_string()))?; Ok(b) }

impl Peer {
    /// Emparejamiento nuevo con este aparato, que está donde esté ahora.
    pub fn new(name: &str) -> Result<Self> { Ok(Self { name: name.into(), key: sync::hex(&random::<32>()?), ip: transfer::own_ip().map(|i| i.to_string()).unwrap_or_default() }) }
    fn secret(&self) -> Option<[u8; 32]> {
        if self.key.len() != 64 { return None }
        let v: Option<Vec<u8>> = (0..64).step_by(2).map(|i| u8::from_str_radix(self.key.get(i..i + 2)?, 16).ok()).collect();
        v?.try_into().ok()
    }
    /// Con qué se presenta: no dice nada de la clave.
    fn tag(&self) -> Option<[u8; 16]> { derive(&self.secret()?, &[b"nombre"])[..16].try_into().ok() }
}
fn derive(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut c = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, key));
    for p in parts { c.update(p) }
    let mut out = [0; 32];
    out.copy_from_slice(c.sign().as_ref());
    out
}

/// Un sentido de la conexión.
struct Lane { key: LessSafeKey, count: u64 }
impl Lane {
    fn new(key: [u8; 32]) -> Result<Self> { Ok(Self { key: LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).map_err(|_| Error::Unauthorized)?), count: 0 }) }
    fn nonce(&mut self) -> Nonce {
        let mut n = [0; 12];
        n[4..].copy_from_slice(&self.count.to_be_bytes());
        self.count += 1;
        Nonce::assume_unique_for_key(n)
    }
}
pub struct Reader<R> { from: R, lane: Lane }
pub struct Writer<W> { to: W, lane: Lane }
impl<W: AsyncWrite + Unpin> Writer<W> {
    pub async fn send<T: Serialize>(&mut self, what: &T) -> Result<()> {
        let mut b = serde_json::to_vec(what)?;
        let n = self.lane.nonce();
        self.lane.key.seal_in_place_append_tag(n, Aad::from(HEAD), &mut b).map_err(|_| Error::Unauthorized)?;
        if b.len() > LIMIT { return Err(Error::TooLarge) }
        let all = [&(b.len() as u32).to_be_bytes(), b.as_slice()].concat();
        tokio::time::timeout(SILENCE, self.to.write_all(&all)).await.map_err(|_| Error::Timeout)?.map_err(io)
    }
}
impl<R: AsyncRead + Unpin> Reader<R> {
    /// No se puede cancelar a medias: hay que dejarlo en su propia tarea.
    pub async fn next<T: DeserializeOwned>(&mut self) -> Result<T> {
        let read = async {
            let len = self.from.read_u32().await.map_err(io)? as usize;
            if !(16..=LIMIT).contains(&len) { return Err(Error::Data("mensaje raro".into())) }
            let mut b = vec![0; len];
            self.from.read_exact(&mut b).await.map_err(io)?;
            Ok(b)
        };
        let mut b = tokio::time::timeout(SILENCE, read).await.map_err(|_| Error::Timeout)??;
        let n = self.lane.nonce();
        Ok(serde_json::from_slice(self.lane.key.open_in_place(n, Aad::from(HEAD), &mut b).map_err(|_| Error::Unauthorized)?)?)
    }
}
pub type Ends = (Reader<tokio::net::tcp::OwnedReadHalf>, Writer<tokio::net::tcp::OwnedWriteHalf>);

fn ends(s: TcpStream, key: &[u8; 32], a: &[u8], b: &[u8], host: bool) -> Result<Ends> {
    let (up, down) = (Lane::new(derive(key, &[b"mando", a, b]))?, Lane::new(derive(key, &[b"aparato", a, b]))?);
    let _ = s.set_nodelay(true);
    let (r, w) = s.into_split();
    let (rl, wl) = if host { (up, down) } else { (down, up) };
    Ok((Reader { from: r, lane: rl }, Writer { to: w, lane: wl }))
}

pub async fn listen() -> Result<TcpListener> { TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).await.map_err(io) }
/// Atiende a quien llama. Solo entra quien demuestra tener la clave de uno de `peers`; devuelve cuál.
pub async fn greet(mut s: TcpStream, peers: &[Peer]) -> Result<(usize, Ends)> {
    let work = async {
        let mut hello = [0; 56];
        s.read_exact(&mut hello).await.map_err(io)?;
        if &hello[..8] != HEAD { return Err(Error::Data("no es Lumbra".into())) }
        let who = peers.iter().position(|p| p.tag().is_some_and(|t| t == hello[8..24])).ok_or(Error::Unauthorized)?;
        let key = peers[who].secret().ok_or(Error::Unauthorized)?;
        let mine = random::<32>()?;
        s.write_all(&mine).await.map_err(io)?;
        let (mut r, w) = ends(s, &key, &hello[24..], &mine, true)?;
        // Hasta que no llega algo bien cifrado, no ha demostrado nada.
        if r.next::<Ask>().await? != Ask::Here { return Err(Error::Unauthorized) }
        Ok((who, (r, w)))
    };
    tokio::time::timeout(Duration::from_secs(6), work).await.map_err(|_| Error::Timeout)?
}
async fn call(ip: Ipv4Addr, port: u16, peer: &Peer, patience: Duration) -> Result<Ends> {
    let (key, tag) = (peer.secret().ok_or(Error::Unauthorized)?, peer.tag().ok_or(Error::Unauthorized)?);
    let work = async {
        let mut s = TcpStream::connect((ip, port)).await.map_err(io)?;
        let mine = random::<32>()?;
        s.write_all(&[HEAD.as_slice(), &tag, &mine].concat()).await.map_err(io)?;
        let mut theirs = [0; 32];
        s.read_exact(&mut theirs).await.map_err(io)?;
        let (r, mut w) = ends(s, &key, &mine, &theirs, false)?;
        w.send(&Ask::Here).await?;
        Ok((r, w))
    };
    tokio::time::timeout(patience, work).await.map_err(|_| Error::Timeout)?
}
/// Busca al aparato donde estaba y, si no, por el resto de la red de casa. Devuelve también dónde está.
pub async fn connect(peer: &Peer) -> Result<(String, Ends)> {
    let last = peer.ip.parse::<Ipv4Addr>().ok();
    if let Some(ip) = last && let Ok(e) = call(ip, PORT, peer, Duration::from_secs(2)).await { return Ok((ip.to_string(), e)) }
    let own = transfer::own_ip()?;
    let [a, b, c, me] = own.octets();
    let mut tries = tokio::task::JoinSet::new();
    for d in (1..255).filter(|d| *d != me) {
        let (ip, peer) = (Ipv4Addr::new(a, b, c, d), peer.clone());
        tries.spawn(async move { call(ip, PORT, &peer, Duration::from_secs(3)).await.map(|e| (ip.to_string(), e)) });
    }
    while let Some(r) = tries.join_next().await { if let Ok(Ok(found)) = r { return Ok(found) } }
    Err(Error::Timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn host() -> (TcpListener, u16) { let l = TcpListener::bind("127.0.0.1:0").await.unwrap(); let p = l.local_addr().unwrap().port(); (l, p) }
    const WAIT: Duration = Duration::from_secs(5);
    #[tokio::test]
    async fn talks_both_ways() {
        let (l, port) = host().await;
        let (other, mine) = (Peer::new("otro").unwrap(), Peer::new("salón").unwrap());
        let peers = vec![other, mine.clone()];
        let server = tokio::spawn(async move {
            let (who, (mut r, mut w)) = greet(l.accept().await.unwrap().0, &peers).await.unwrap();
            w.send(&State { title: "Película".into(), ..Default::default() }).await.unwrap();
            (who, r.next::<Ask>().await.unwrap(), r.next::<Ask>().await.unwrap())
        });
        let (mut r, mut w) = call(Ipv4Addr::LOCALHOST, port, &mine, WAIT).await.unwrap();
        assert_eq!(r.next::<State>().await.unwrap().title, "Película");
        let open = Ask::Open { show: Show { id: "tt1".into(), ..Default::default() }, at: 61.5 };
        w.send(&Ask::Press(Press::Ok)).await.unwrap();
        w.send(&open).await.unwrap();
        assert_eq!(server.await.unwrap(), (1, Ask::Press(Press::Ok), open));
    }
    #[tokio::test]
    async fn strangers_stay_out() {
        let (l, port) = host().await;
        let good = Peer::new("salón").unwrap();
        // Conoce el nombre público del emparejamiento, pero no la clave.
        let peers = vec![good.clone()];
        let server = tokio::spawn(async move { let mut out = vec![]; for _ in 0..2 { out.push(greet(l.accept().await.unwrap().0, &peers).await.is_err()) } out });
        assert!(call(Ipv4Addr::LOCALHOST, port, &Peer::new("x").unwrap(), WAIT).await.is_err());
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        s.write_all(&[HEAD.as_slice(), &good.tag().unwrap(), &[7; 32]].concat()).await.unwrap();
        let mut n = [0; 32];
        s.read_exact(&mut n).await.unwrap();
        s.write_all(&[&40u32.to_be_bytes(), [9u8; 40].as_slice()].concat()).await.unwrap();
        assert_eq!(server.await.unwrap(), [true, true]);
    }
    #[tokio::test]
    async fn repeated_messages_are_refused() {
        let k = [3; 32];
        let mut w = Writer { to: Vec::new(), lane: Lane::new(k).unwrap() };
        w.send(&Ask::Next).await.unwrap();
        let twice = [w.to.clone(), w.to].concat();
        let mut r = Reader { from: twice.as_slice(), lane: Lane::new(k).unwrap() };
        assert_eq!(r.next::<Ask>().await.unwrap(), Ask::Next);
        assert!(matches!(r.next::<Ask>().await, Err(Error::Unauthorized)));
    }
}
