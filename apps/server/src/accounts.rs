//! Alta, entrada, recuperación y baja.
//!
//! La aplicación nunca envía la contraseña: manda un valor calculado a partir de ella. Aquí se vuelve a proteger con Argon2.
use crate::mail::Kind;
use crate::{App, Fail, Ip, bearer, db::now};
use argon2::{Algorithm, Argon2, Params, Version};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;
use subtle::ConstantTimeEq;

const HOUR: Duration = Duration::from_secs(3600);
const CODE_LIFE: i64 = 15 * 60_000;
const CODE_TRIES: i64 = 5;

/// Todo lo que puede traer una petición; cada una usa lo suyo.
#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Ask { pub email: String, pub auth: String, pub new: String, pub code: String, pub device: String, pub lang: String, pub all: bool }
#[derive(Serialize, Deserialize)]
pub struct Token { pub token: String }

fn random<const N: usize>() -> Result<[u8; N], Fail> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|_| Fail::Inside)?;
    Ok(b)
}
fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
fn sha(s: &str) -> Vec<u8> { Sha256::digest(s.as_bytes()).to_vec() }

fn email(raw: &str) -> Result<String, Fail> {
    let e = raw.trim().to_lowercase();
    let ok = e.len() <= 254 && e.parse::<lettre::Address>().is_ok() && e.split_once('@').is_some_and(|(_, d)| d.contains('.'));
    if ok { Ok(e) } else { Err(Fail::Bad("correo")) }
}
/// 32 bytes en hexadecimal: el valor que calcula la aplicación.
fn valid(auth: &str) -> Result<(), Fail> { if auth.len() == 64 && auth.bytes().all(|b| b.is_ascii_hexdigit()) { Ok(()) } else { Err(Fail::Bad("datos")) } }

async fn hash(app: &App, auth: String, salt: Vec<u8>) -> Result<Vec<u8>, Fail> {
    // Cada cálculo gasta 19 MB: unos pocos a la vez para no agotar la máquina.
    let _turn = app.hashing.acquire().await.map_err(|_| Fail::Inside)?;
    tokio::task::spawn_blocking(move || {
        let mut out = vec![0u8; 32];
        let p = Params::new(19_456, 2, 1, Some(32)).map_err(|_| Fail::Inside)?;
        Argon2::new(Algorithm::Argon2id, Version::V0x13, p).hash_password_into(auth.as_bytes(), &salt, &mut out).map_err(|_| Fail::Inside)?;
        Ok(out)
    }).await?
}
fn new_session(c: &Connection, account: i64, device: &str) -> Result<Token, Fail> {
    let token = hex(&random::<32>()?);
    let device: String = device.chars().filter(|c| !c.is_control()).take(60).collect();
    c.execute("INSERT INTO session VALUES (?, ?, ?, ?, ?)", params![sha(&token), account, device, now(), now()])?;
    Ok(Token { token })
}
pub fn account(c: &Connection, token: &str) -> Result<i64, Fail> {
    let token = sha(token);
    let id = c.query_row("SELECT account FROM session WHERE token = ?", [&token], |r| r.get(0)).optional()?.ok_or(Fail::Session)?;
    // Con una vez al día basta para saber que se usa.
    c.execute("UPDATE session SET used = ?1 WHERE token = ?2 AND used < ?1 - 86400000", params![now(), token])?;
    Ok(id)
}
/// Pide un código. `hash` es la contraseña nueva, que solo vale cuando se confirma.
async fn send_code(app: &App, email: String, reason: &'static str, kind: Kind, lang: String, pass: Option<(Vec<u8>, Vec<u8>)>) -> Result<(), Fail> {
    let n = loop { let n = u32::from_le_bytes(random()?); if n < 4_294_000_000 { break n % 1_000_000 } };
    let code = format!("{n:06}");
    let (stored, to) = (sha(&format!("{email}:{code}")), email.clone());
    let (salt, hash) = pass.unzip();
    app.db.run(move |c| { c.execute("INSERT OR REPLACE INTO code VALUES (?, ?, ?, ?, ?, ?, 0)", params![email, reason, stored, salt, hash, now() + CODE_LIFE])?; Ok(()) }).await?;
    deliver(app, to, kind, lang, code);
    Ok(())
}
fn deliver(app: &App, to: String, kind: Kind, lang: String, code: String) {
    let app = app.clone();
    tokio::spawn(async move { app.mail.send(&to, kind, &lang, &code).await });
}
type Pass = (Option<Vec<u8>>, Option<Vec<u8>>);
/// Gasta un intento y devuelve la contraseña que esperaba al código, si la había.
fn use_code(c: &Connection, email: &str, reason: &str, code: &str) -> Result<Pass, Fail> {
    let n = c.execute("UPDATE code SET tries = tries + 1 WHERE email = ? AND reason = ? AND expires > ? AND tries < ?", params![email, reason, now(), CODE_TRIES])?;
    if n == 0 { return Err(Fail::Bad("codigo")) }
    let (stored, salt, hash): (Vec<u8>, _, _) = c.query_row("SELECT code, salt, hash FROM code WHERE email = ? AND reason = ?", [email, reason], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    if !bool::from(stored.ct_eq(&sha(&format!("{email}:{}", code.trim())))) { return Err(Fail::Bad("codigo")) }
    c.execute("DELETE FROM code WHERE email = ? AND reason = ?", [email, reason])?;
    Ok((salt, hash))
}
fn slow_down(app: &App, what: &str, ip: &str, email: &str, per_ip: u32, per_email: u32) -> Result<(), Fail> {
    if app.limits.allow(format!("{what}:ip:{ip}"), per_ip, HOUR) && app.limits.allow(format!("{what}:{email}"), per_email, HOUR) { Ok(()) } else { Err(Fail::Busy) }
}

/// Contesta lo mismo exista o no la cuenta; quien tiene ese correo lo sabrá al leerlo.
pub async fn register(State(app): State<App>, Ip(ip): Ip, Json(q): Json<Ask>) -> Result<StatusCode, Fail> {
    let email = email(&q.email)?;
    valid(&q.auth)?;
    slow_down(&app, "correo", &ip, &email, 20, 5)?;
    let salt = random::<16>()?.to_vec();
    let hash = hash(&app, q.auth, salt.clone()).await?;
    let e = email.clone();
    let exists: bool = app.db.run(move |c| Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM account WHERE email = ?)", [e], |r| r.get(0))?)).await?;
    if exists { deliver(&app, email, Kind::Exists, q.lang, String::new()) } else { send_code(&app, email, "alta", Kind::Confirm, q.lang, Some((salt, hash))).await? }
    Ok(StatusCode::NO_CONTENT)
}
pub async fn confirm(State(app): State<App>, Ip(ip): Ip, Json(q): Json<Ask>) -> Result<Json<Token>, Fail> {
    let email = email(&q.email)?;
    slow_down(&app, "codigo", &ip, &email, 60, 30)?;
    app.db.run(move |c| {
        // Un intento fallido también se apunta, así que no va dentro de la transacción.
        let (Some(salt), Some(hash)) = use_code(c, &email, "alta", &q.code)? else { return Err(Fail::Inside) };
        let tx = c.transaction()?;
        tx.execute("INSERT INTO account(email, salt, hash, created) VALUES (?, ?, ?, ?)", params![email, salt, hash, now()]).map_err(|_| Fail::Bad("codigo"))?;
        let t = new_session(&tx, tx.last_insert_rowid(), &q.device)?;
        tx.commit()?;
        Ok(Json(t))
    }).await
}

/// Comprueba la contraseña y devuelve la cuenta. Tarda lo mismo aunque el correo no exista.
async fn check(app: &App, email: String, auth: String) -> Result<i64, Fail> {
    let found = app.db.run(move |c| Ok(c.query_row("SELECT id, salt, hash FROM account WHERE email = ?", [email], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, Vec<u8>>(2)?))).optional()?)).await?;
    let (id, salt, stored) = found.map_or((None, vec![0; 16], vec![0; 32]), |(i, s, h)| (Some(i), s, h));
    let same = bool::from(hash(app, auth, salt).await?.ct_eq(&stored));
    id.filter(|_| same).ok_or(Fail::Login)
}
pub async fn login(State(app): State<App>, Ip(ip): Ip, Json(q): Json<Ask>) -> Result<Json<Token>, Fail> {
    let email = email(&q.email)?;
    valid(&q.auth)?;
    slow_down(&app, "entrar", &ip, &email, 60, 20)?;
    let id = check(&app, email, q.auth).await?;
    app.db.run(move |c| new_session(c, id, &q.device).map(Json)).await
}
pub async fn logout(State(app): State<App>, h: HeaderMap, Json(q): Json<Ask>) -> Result<StatusCode, Fail> {
    let token = bearer(&h).ok_or(Fail::Session)?.to_string();
    app.db.run(move |c| {
        if q.all { let id = account(c, &token)?; c.execute("DELETE FROM session WHERE account = ?", [id])?; }
        else { c.execute("DELETE FROM session WHERE token = ?", [sha(&token)])?; }
        Ok(StatusCode::NO_CONTENT)
    }).await
}
pub async fn forgot(State(app): State<App>, Ip(ip): Ip, Json(q): Json<Ask>) -> Result<StatusCode, Fail> {
    let email = email(&q.email)?;
    slow_down(&app, "correo", &ip, &email, 20, 5)?;
    let e = email.clone();
    let exists: bool = app.db.run(move |c| Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM account WHERE email = ?)", [e], |r| r.get(0))?)).await?;
    if exists { send_code(&app, email, "clave", Kind::Reset, q.lang, None).await? }
    Ok(StatusCode::NO_CONTENT)
}
/// Contraseña nueva con el código del correo. Lo cifrado con la anterior ya no se puede leer: se quita.
pub async fn reset(State(app): State<App>, Ip(ip): Ip, Json(q): Json<Ask>) -> Result<Json<Token>, Fail> {
    let email = email(&q.email)?;
    valid(&q.auth)?;
    slow_down(&app, "codigo", &ip, &email, 60, 30)?;
    let salt = random::<16>()?.to_vec();
    let hash = hash(&app, q.auth, salt.clone()).await?;
    app.db.run(move |c| {
        use_code(c, &email, "clave", &q.code)?;
        let tx = c.transaction()?;
        let id: i64 = tx.query_row("SELECT id FROM account WHERE email = ?", [&email], |r| r.get(0)).optional()?.ok_or(Fail::Bad("codigo"))?;
        tx.execute("UPDATE account SET salt = ?, hash = ? WHERE id = ?", params![salt, hash, id])?;
        tx.execute("DELETE FROM session WHERE account = ?", [id])?;
        tx.execute("DELETE FROM record WHERE account = ? AND kind IN ('addon', 'secret')", [id])?;
        let t = new_session(&tx, id, &q.device)?;
        tx.commit()?;
        Ok(Json(t))
    }).await
}
/// Cambia la contraseña sabiendo la actual. Los demás aparatos tienen que volver a entrar.
pub async fn password(State(app): State<App>, Ip(ip): Ip, h: HeaderMap, Json(q): Json<Ask>) -> Result<StatusCode, Fail> {
    let token = bearer(&h).ok_or(Fail::Session)?.to_string();
    valid(&q.new)?;
    let id = owner(&app, &ip, &token, q.auth).await?;
    let salt = random::<16>()?.to_vec();
    let hash = hash(&app, q.new, salt.clone()).await?;
    app.db.run(move |c| {
        let tx = c.transaction()?;
        tx.execute("UPDATE account SET salt = ?, hash = ? WHERE id = ?", params![salt, hash, id])?;
        tx.execute("DELETE FROM session WHERE account = ? AND token <> ?", params![id, sha(&token)])?;
        tx.execute("DELETE FROM record WHERE account = ? AND kind IN ('addon', 'secret')", [id])?;
        tx.commit()?;
        Ok(StatusCode::NO_CONTENT)
    }).await
}
/// Sesión válida y, además, la contraseña: para lo que no tiene vuelta atrás.
async fn owner(app: &App, ip: &str, token: &str, auth: String) -> Result<i64, Fail> {
    valid(&auth)?;
    let token = token.to_string();
    let (id, email): (i64, String) = app.db.run(move |c| { let id = account(c, &token)?; Ok((id, c.query_row("SELECT email FROM account WHERE id = ?", [id], |r| r.get(0))?)) }).await?;
    slow_down(app, "entrar", ip, &email, 60, 20)?;
    check(app, email, auth).await?;
    Ok(id)
}
/// Borra la cuenta y todo lo suyo.
pub async fn remove(State(app): State<App>, Ip(ip): Ip, h: HeaderMap, Json(q): Json<Ask>) -> Result<StatusCode, Fail> {
    let id = owner(&app, &ip, bearer(&h).ok_or(Fail::Session)?, q.auth).await?;
    app.db.run(move |c| { c.execute("DELETE FROM account WHERE id = ?", [id])?; Ok(StatusCode::NO_CONTENT) }).await
}
