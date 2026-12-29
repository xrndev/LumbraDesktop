//! Copia de un equipo a otro de la misma red, con un código que se escribe a mano.
//! El código lleva el final de la dirección del equipo y una clave de un solo uso; por la red solo viaja texto cifrado.
use crate::{Error, Result};
use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::pbkdf2;
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PORT: u16 = 47_610;
const HEAD: &[u8; 8] = b"LUMBRA-1";
/// Sin I, L, O ni U, que se confunden al leerlas.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LETTERS_IN_CODE: usize = 12;
const LIMIT: usize = 64 << 20;
const OPEN_FOR: Duration = Duration::from_secs(600);

pub struct Offer { pub code: String, listener: TcpListener, sealed: Vec<u8>, proof: [u8; 16] }

fn io(e: std::io::Error) -> Error { Error::Network(e.to_string()) }
fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|e| Error::Storage(e.to_string()))?;
    Ok(b)
}

/// Dirección con la que este equipo sale a la red. No envía nada.
pub(crate) fn own_ip() -> Result<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| { s.connect("192.0.2.1:9")?; s.local_addr() }).map_err(io)?;
    match s.ip() { std::net::IpAddr::V4(ip) if !ip.is_unspecified() => Ok(ip), _ => Err(Error::Network("sin conexión".into())) }
}

/// 60 bits: los dos últimos números de la dirección y 44 de clave.
fn encode(ip: Ipv4Addr, secret: u64) -> String {
    let [_, _, c, d] = ip.octets();
    let n = (u64::from(c) << 52) | (u64::from(d) << 44) | (secret & ((1 << 44) - 1));
    let t: Vec<u8> = (0..LETTERS_IN_CODE).rev().map(|i| LETTERS[(n >> (i * 5)) as usize & 31]).collect();
    t.chunks(4).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join("-")
}
/// El código sin separadores ni letras dudosas, y los dos últimos números de la dirección.
fn decode(text: &str) -> Option<(String, u8, u8)> {
    let clean: String = text.to_uppercase().chars().filter(|c| c.is_alphanumeric()).map(|c| match c { 'O' => '0', 'I' | 'L' => '1', c => c }).collect();
    if clean.len() != LETTERS_IN_CODE { return None }
    let n = clean.bytes().try_fold(0u64, |n, b| Some(n << 5 | LETTERS.iter().position(|l| *l == b)? as u64))?;
    Some((clean, (n >> 52) as u8, (n >> 44) as u8))
}

/// Código al azar, con las mismas letras, para otros usos.
pub fn random_code() -> Result<String> { let r = u64::from_le_bytes(random()?); Ok(encode(Ipv4Addr::from((r >> 48) as u32), r)) }
/// Sin separadores ni letras dudosas. Nada si no puede ser un código.
pub fn clean(text: &str) -> Option<String> { decode(text).map(|d| d.0) }

/// Texto del código QR.
pub fn to_qr(code: &str) -> String { format!("LUMBRA:{}", code.replace('-', "")) }
/// Nada si es un código de otra cosa.
pub fn from_qr(text: &str) -> Option<String> { decode(text.strip_prefix("LUMBRA:")?).map(|d| d.0) }

fn key(code: &str, salt: &[u8]) -> Result<LessSafeKey> {
    let mut k = [0; 32];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(600_000).unwrap_or(NonZeroU32::MIN), salt, code.as_bytes(), &mut k);
    Ok(LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &k).map_err(|_| Error::Unauthorized)?))
}

fn seal(code: &str, proof: [u8; 16], data: &[u8]) -> Result<Vec<u8>> {
    let (salt, nonce) = (random::<16>()?, random::<12>()?);
    let mut body = [proof.as_slice(), data].concat();
    key(code, &salt)?.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(HEAD), &mut body).map_err(|_| Error::Unauthorized)?;
    if body.len() > LIMIT { return Err(Error::TooLarge) }
    Ok([HEAD.as_slice(), &salt, &nonce, &(body.len() as u32).to_be_bytes(), &body].concat())
}

impl Offer {
    pub async fn new(data: Vec<u8>) -> Result<Self> { Self::at(own_ip()?, PORT, data).await }
    async fn at(ip: Ipv4Addr, port: u16, data: Vec<u8>) -> Result<Self> {
        let listener = TcpListener::bind((ip, port)).await.map_err(io)?;
        let code = encode(ip, u64::from_be_bytes(random()?));
        let (plain, proof) = (code.replace('-', ""), random()?);
        let sealed = tokio::task::spawn_blocking(move || seal(&plain, proof, &data)).await.map_err(|e| Error::Storage(e.to_string()))??;
        Ok(Self { code, listener, sealed, proof })
    }
    /// Espera hasta que el otro equipo demuestre que lo ha descifrado. Al soltarlo se cierra.
    pub async fn wait(self) -> Result<()> {
        let mut open = tokio::task::JoinSet::new();
        let sealed = std::sync::Arc::new(self.sealed);
        let work = async {
            loop {
                tokio::select! {
                    Ok((mut s, _)) = self.listener.accept(), if open.len() < 8 => {
                        let (sealed, proof) = (sealed.clone(), self.proof);
                        open.spawn(async move {
                            let mut back = [0; 16];
                            let talk = async { s.write_all(&sealed).await?; s.read_exact(&mut back).await };
                            matches!(tokio::time::timeout(Duration::from_secs(60), talk).await, Ok(Ok(_))) && back == proof
                        });
                    }
                    r = open.join_next(), if !open.is_empty() => if matches!(r, Some(Ok(true))) { return },
                    // Un intento fallido o un error pasajero de red: se sigue esperando.
                    else => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        };
        tokio::time::timeout(OPEN_FOR, work).await.map_err(|_| Error::Timeout)
    }
}

/// Pide los datos al equipo que enseña `code`. `Unauthorized` si el código está mal escrito.
pub async fn take(code: &str) -> Result<Vec<u8>> {
    let (code, c, d) = decode(code).ok_or(Error::Unauthorized)?;
    let [a, b, ..] = own_ip()?.octets();
    fetch(Ipv4Addr::new(a, b, c, d), PORT, code).await
}
async fn fetch(ip: Ipv4Addr, port: u16, code: String) -> Result<Vec<u8>> {
    let mut s = tokio::time::timeout(Duration::from_secs(8), TcpStream::connect((ip, port))).await.map_err(|_| Error::Timeout)?.map_err(io)?;
    let read = async {
        let mut head = [0; 40];
        s.read_exact(&mut head).await.map_err(io)?;
        let len = u32::from_be_bytes([head[36], head[37], head[38], head[39]]) as usize;
        if &head[..8] != HEAD || !(32..=LIMIT).contains(&len) { return Err(Error::Data("no es Lumbra".into())) }
        let mut body = Vec::new();
        if (&mut s).take(len as u64).read_to_end(&mut body).await.map_err(io)? != len { return Err(Error::Network("copia cortada".into())) }
        Ok((head, body))
    };
    let (head, mut body) = tokio::time::timeout(Duration::from_secs(60), read).await.map_err(|_| Error::Timeout)??;
    let plain = tokio::task::spawn_blocking(move || {
        let nonce = Nonce::try_assume_unique_for_key(&head[24..36]).map_err(|_| Error::Unauthorized)?;
        key(&code, &head[8..24])?.open_in_place(nonce, Aad::from(HEAD), &mut body).map(|p| p.to_vec()).map_err(|_| Error::Unauthorized)
    }).await.map_err(|e| Error::Storage(e.to_string()))??;
    let (proof, data) = plain.split_at_checked(16).ok_or(Error::Unauthorized)?;
    let _ = s.write_all(proof).await;
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes() {
        let ip = Ipv4Addr::new(192, 168, 1, 37);
        let code = encode(ip, 0x0fff_1234_5678_9abc);
        assert_eq!(code.len(), 14);
        let (plain, c, d) = decode(&code.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l")).unwrap();
        assert_eq!((plain, c, d), (code.replace('-', ""), 1, 37));
        assert_eq!(from_qr(&to_qr(&code)), Some(code.replace('-', "")));
        assert!(from_qr("https://example.org").is_none() && from_qr("LUMBRA:ABC").is_none());
        assert!(decode("ABC").is_none() && decode("ABCD-EFGH-JKM*").is_none() && decode("ABCD-EFGH-JKMU").is_none());
    }
    #[tokio::test]
    async fn only_the_right_code_opens_it() {
        let ip = Ipv4Addr::LOCALHOST;
        let offer = Offer::at(ip, 0, b"secreto".to_vec()).await.unwrap();
        assert!(!offer.sealed.windows(7).any(|w| w == b"secreto"));
        let (port, code) = (offer.listener.local_addr().unwrap().port(), offer.code.replace('-', ""));
        let wait = tokio::spawn(offer.wait());
        let wrong = format!("{}{}", &code[..11], if code.ends_with('Z') { 'Y' } else { 'Z' });
        assert!(matches!(fetch(ip, port, wrong).await, Err(Error::Unauthorized)));
        assert!(!wait.is_finished());
        assert_eq!(fetch(ip, port, code.clone()).await.unwrap(), b"secreto");
        tokio::time::timeout(Duration::from_secs(5), wait).await.unwrap().unwrap().unwrap();
        // Es de un solo uso.
        assert!(fetch(ip, port, code).await.is_err());
    }
}
