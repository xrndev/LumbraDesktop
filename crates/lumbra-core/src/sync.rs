//! Cuenta de Lumbra: entrada y sincronización entre aparatos.
//!
//! La contraseña no sale del aparato. De ella se calculan dos valores: uno abre la cuenta y el otro cifra los addons, plugins y claves,
//! así que el servidor no puede leerlos. La base de datos apunta sola qué cambia (tabla `sync`); de dos versiones gana la más reciente.
use crate::store::{Store, now};
use crate::{Error, Result};
pub use crate::download::hex;
use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::{hmac, pbkdf2};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::num::NonZeroU32;

/// En este orden se aplican: unas cosas necesitan que otras ya existan.
const KINDS: [&str; 8] = ["profile", "setting", "addon", "secret", "list", "library", "list_item", "progress"];
/// Ajustes que dependen de cada aparato.
const OWN: [&str; 3] = ["external_player", "volume", "fit"];
const BATCH: i64 = 500;
const BATCH_BYTES: usize = 1 << 20;
const MAX_BODY: usize = 380 << 10;
const MAX_REPLY: usize = 16 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change { pub kind: String, pub key: String, pub updated: i64, #[serde(default)] pub deleted: bool, #[serde(default)] pub body: String }

/// Lo que se recuerda de la cuenta. El pase y la clave de cifrado van aparte, en el almacén del sistema.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State { pub email: String, pub cursor: i64, /** Última vez, en segundos. */ pub last: i64, /** Entrada nueva: falta unir lo de aquí con lo de la cuenta. */ pub joining: bool, /** Ese correo no se había usado en este aparato. */ pub first: bool }

/// Clave guardada que ha llegado de otro aparato. Vacía: se quitó.
#[derive(Debug, PartialEq)]
pub struct Secret { pub name: String, pub value: String }
#[derive(Debug, Default)]
pub struct Done { /** Algo de lo que se ve ha cambiado. */ pub changed: bool, pub secrets: Vec<Secret> }

// ---- Contraseña y cifrado ----
#[derive(Clone)]
pub struct Keys { pub auth: String, pub cipher: [u8; 32] }

/// Tarda a propósito: fuera del hilo de la interfaz.
pub fn keys(email: &str, password: &str) -> Keys {
    let mut master = [0; 32];
    let salt = format!("lumbra:{}", email.trim().to_lowercase());
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(600_000).unwrap_or(NonZeroU32::MIN), salt.as_bytes(), password.as_bytes(), &mut master);
    let part = |what: &str| { let mut k = [0; 32]; k.copy_from_slice(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &master), what.as_bytes()).as_ref()); k };
    Keys { auth: hex(&part("entrada")), cipher: part("cifrado") }
}
pub fn from_hex(s: &str) -> Option<[u8; 32]> {
    let b: Vec<u8> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect::<Option<_>>()?;
    b.try_into().ok()
}
fn cipher(key: &[u8; 32]) -> Result<LessSafeKey> { Ok(LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).map_err(|_| Error::Unauthorized)?)) }
/// El tipo y el nombre van atados al contenido: no se puede cambiar una clave por otra.
pub(crate) fn seal(key: &[u8; 32], name: &str, text: &str) -> Result<String> {
    let mut nonce = [0; 12];
    getrandom::fill(&mut nonce).map_err(|e| Error::Storage(e.to_string()))?;
    let mut b = text.as_bytes().to_vec();
    cipher(key)?.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(name.as_bytes()), &mut b).map_err(|_| Error::Unauthorized)?;
    Ok(hex(&nonce) + &hex(&b))
}
pub(crate) fn open(key: &[u8; 32], name: &str, sealed: &str) -> Option<String> {
    let mut b: Vec<u8> = (0..sealed.len()).step_by(2).map(|i| u8::from_str_radix(sealed.get(i..i + 2)?, 16).ok()).collect::<Option<_>>()?;
    let mut data = b.split_off(b.len().min(12));
    let plain = cipher(key).ok()?.open_in_place(Nonce::try_assume_unique_for_key(&b).ok()?, Aad::from(name.as_bytes()), &mut data).ok()?;
    String::from_utf8(plain.to_vec()).ok()
}
fn is_sealed(kind: &str) -> bool { matches!(kind, "addon" | "secret") }
/// La dirección de un addon puede llevar una clave: fuera viaja su huella.
fn outside(kind: &str, key: &str) -> String { if kind == "addon" { hex(&Sha256::digest(key.as_bytes())) } else { key.into() } }

// ---- Base de datos ----
fn split(key: &str) -> Option<(&str, &str)> { key.split_once('/') }
fn text(v: &Value, k: &str) -> Option<String> { v[k].as_str().map(Into::into) }

/// Contenido actual de algo, o nada si ya no está.
fn body(c: &Connection, kind: &str, key: &str) -> rusqlite::Result<Option<Value>> {
    let item = |r: &rusqlite::Row<'_>| Ok(json!({ "kind": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "poster": r.get::<_, Option<String>>(2)?, "added": r.get::<_, i64>(3)? }));
    let (a, b) = split(key).unwrap_or((key, ""));
    match kind {
        "profile" => c.query_row("SELECT name, color, kids, pin FROM profile WHERE uid = ?", [key], |r| Ok(json!({ "name": r.get::<_, String>(0)?, "color": r.get::<_, i64>(1)?, "kids": r.get::<_, bool>(2)?, "pin": r.get::<_, Option<String>>(3)? }))),
        "setting" => c.query_row("SELECT s.value FROM setting s JOIN profile p ON p.id = s.profile WHERE p.uid = ? AND s.key = ?", [a, b], |r| {
            let mut v: Value = serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or_default();
            if b == "settings" && let Some(o) = v.as_object_mut() { for k in OWN { o.remove(k); } }
            Ok(v)
        }),
        "addon" if key == "plugins" => c.query_row("SELECT value FROM setting WHERE profile = 1 AND key = 'plugins'", [], |r| Ok(json!({ "plugins": r.get::<_, String>(0)? }))),
        "addon" => c.query_row("SELECT manifest, position, enabled FROM addon WHERE url = ?", [key], |r| Ok(json!({ "url": key, "manifest": r.get::<_, String>(0)?, "position": r.get::<_, i64>(1)?, "enabled": r.get::<_, bool>(2)? }))),
        "list" => c.query_row("SELECT p.uid, l.name FROM list l JOIN profile p ON p.id = l.profile WHERE l.uid = ?", [key], |r| Ok(json!({ "profile": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)? }))),
        "library" => c.query_row("SELECT i.kind, i.name, i.poster, i.added FROM library i JOIN profile p ON p.id = i.profile WHERE p.uid = ? AND i.id = ?", [a, b], item),
        "list_item" => c.query_row("SELECT i.kind, i.name, i.poster, i.added FROM list_item i JOIN list l ON l.id = i.list WHERE l.uid = ? AND i.id = ?", [a, b], item),
        "progress" => c.query_row("SELECT i.meta, i.kind, i.name, i.poster, i.position, i.duration, i.watched, i.updated FROM progress i JOIN profile p ON p.id = i.profile WHERE p.uid = ? AND i.video = ?", [a, b], |r| Ok(json!({
            "meta": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "poster": r.get::<_, Option<String>>(3)?, "position": r.get::<_, f64>(4)?, "duration": r.get::<_, f64>(5)?, "watched": r.get::<_, bool>(6)?, "updated": r.get::<_, i64>(7)?
        }))),
        _ => return Ok(None),
    }.optional()
}
/// Cuándo cambió algo que aún no está apuntado. Lo que no lleva fecha cede ante lo que tenga la cuenta.
fn age(c: &Connection, kind: &str, key: &str) -> rusqlite::Result<i64> {
    let v = body(c, kind, key)?.unwrap_or_default();
    Ok(v["updated"].as_i64().or(v["added"].as_i64()).unwrap_or(0))
}

/// Guarda un cambio de otro aparato. Falso si no se entiende o le falta de qué colgar.
fn write(c: &Connection, kind: &str, key: &str, deleted: bool, v: &Value, first: bool) -> rusqlite::Result<bool> {
    let (a, b) = split(key).unwrap_or((key, ""));
    let owner = |table: &str, uid: &str| c.query_row(&format!("SELECT id FROM {table} WHERE uid = ?"), [uid], |r| r.get::<_, i64>(0)).optional();
    let n = if deleted { match kind {
        "profile" => c.execute("DELETE FROM profile WHERE uid = ? AND id <> 1", [key])?,
        "setting" => c.execute("DELETE FROM setting WHERE profile = (SELECT id FROM profile WHERE uid = ?) AND key = ?", [a, b])?,
        "addon" if key == "plugins" => c.execute("DELETE FROM setting WHERE profile = 1 AND key = 'plugins'", [])?,
        "addon" => c.execute("DELETE FROM addon WHERE url = ?", [key])?,
        "list" => c.execute("DELETE FROM list WHERE uid = ?", [key])?,
        "library" => c.execute("DELETE FROM library WHERE profile = (SELECT id FROM profile WHERE uid = ?) AND id = ?", [a, b])?,
        "list_item" => c.execute("DELETE FROM list_item WHERE list = (SELECT id FROM list WHERE uid = ?) AND id = ?", [a, b])?,
        "progress" => c.execute("DELETE FROM progress WHERE profile = (SELECT id FROM profile WHERE uid = ?) AND video = ?", [a, b])?,
        _ => return Ok(false),
    } } else { match kind {
        "profile" => {
            let Some(name) = text(v, "name") else { return Ok(false) };
            // El mismo perfil creado a mano en dos aparatos es uno solo.
            if first && owner("profile", key)?.is_none() { c.execute("UPDATE profile SET uid = ?1 WHERE id = (SELECT id FROM profile WHERE id <> 1 AND name = ?2 COLLATE NOCASE LIMIT 1)", [key, &name])?; }
            let (color, kids, pin) = (v["color"].as_i64().unwrap_or(0), v["kids"].as_bool().unwrap_or(false) && key != "main", text(v, "pin"));
            if owner("profile", key)?.is_some() { c.execute("UPDATE profile SET name = ?, color = ?, kids = ?, pin = ? WHERE uid = ?", params![name, color, kids, pin, key])? }
            else { c.execute("INSERT INTO profile(name, color, kids, pin, uid) VALUES (?, ?, ?, ?, ?)", params![name, color, kids, pin, key])? }
        }
        "setting" => {
            let Some(p) = owner("profile", a)? else { return Ok(false) };
            // Solo lo que se envía: nadie cambia desde fuera otra cosa, como la carpeta de descargas.
            if !(matches!(b, "settings" | "learned-spanish" | "marked-spanish") || b.starts_with("tracks:") || b.starts_with("vote:")) { return Ok(false) }
            let mut v = v.clone();
            if b == "settings" {
                let mine: Value = c.query_row("SELECT value FROM setting WHERE profile = ? AND key = ?", params![p, b], |r| r.get::<_, String>(0)).optional()?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                let Some(o) = v.as_object_mut() else { return Ok(false) };
                for k in OWN { o.remove(k); if let Some(m) = mine.get(k) { o.insert(k.into(), m.clone()); } }
            }
            c.execute("INSERT OR REPLACE INTO setting VALUES (?, ?, ?)", params![p, b, v.to_string()])?
        }
        "addon" if key == "plugins" => { let Some(p) = text(v, "plugins") else { return Ok(false) }; c.execute("INSERT OR REPLACE INTO setting VALUES (1, 'plugins', ?)", [p])? }
        "addon" => {
            let Some(m) = text(v, "manifest").filter(|m| serde_json::from_str::<crate::addon::Manifest>(m).is_ok() && (key.starts_with("https://") || key.starts_with("http://"))) else { return Ok(false) };
            c.execute("INSERT INTO addon(url, manifest, position, enabled) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(url) DO UPDATE SET manifest = ?2, position = ?3, enabled = ?4", params![key, m, v["position"].as_i64().unwrap_or(99), v["enabled"].as_bool().unwrap_or(true)])?
        }
        "list" => {
            let (Some(p), Some(name)) = (owner("profile", v["profile"].as_str().unwrap_or(""))?, text(v, "name")) else { return Ok(false) };
            if first && owner("list", key)?.is_none() { c.execute("UPDATE list SET uid = ?1 WHERE id = (SELECT id FROM list WHERE profile = ?2 AND name = ?3 COLLATE NOCASE LIMIT 1)", params![key, p, name])?; }
            if owner("list", key)?.is_some() { c.execute("UPDATE list SET name = ? WHERE uid = ?", [&name, key])? } else { c.execute("INSERT INTO list(profile, name, uid) VALUES (?, ?, ?)", params![p, name, key])? }
        }
        "library" | "list_item" => {
            let (Some(o), Some(k), Some(name)) = (owner(if kind == "library" { "profile" } else { "list" }, a)?, text(v, "kind"), text(v, "name")) else { return Ok(false) };
            c.execute(&format!("INSERT OR REPLACE INTO {kind} VALUES (?, ?, ?, ?, ?, ?)"), params![o, b, k, name, text(v, "poster"), v["added"].as_i64().unwrap_or(0)])?
        }
        "progress" => {
            let (Some(p), Some(meta), Some(k), Some(name)) = (owner("profile", a)?, text(v, "meta"), text(v, "kind"), text(v, "name")) else { return Ok(false) };
            c.execute("INSERT OR REPLACE INTO progress VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", params![p, b, meta, k, name, text(v, "poster"), v["position"].as_f64().unwrap_or(0.0), v["duration"].as_f64().unwrap_or(0.0), v["watched"].as_bool().unwrap_or(false), v["updated"].as_i64().unwrap_or(0)])?
        }
        _ => return Ok(false),
    } };
    Ok(n > 0)
}

type Read<'a> = &'a (dyn Fn(&str) -> Option<String> + Send + Sync);

impl Store {
    pub fn account(&self) -> State { self.setting(1, "sync").ok().flatten().unwrap_or_default() }
    pub fn set_account(&self, s: &State) -> Result<()> { self.set_setting(1, "sync", s) }
    /// Apunta que una clave guardada ha cambiado: no están en la base de datos y hay que decirlo.
    pub fn touch_secret(&self, name: &str) -> Result<()> {
        self.db().execute("INSERT OR REPLACE INTO sync VALUES ('secret', ?, ?, 0, 1)", params![name, now()])?;
        Ok(())
    }
    /// Con otra contraseña hay que volver a enviar lo cifrado.
    pub fn touch_sealed(&self, secrets: &[&str]) -> Result<()> {
        self.enroll(secrets)?;
        self.db().execute("UPDATE sync SET dirty = 1, updated = ? WHERE kind IN ('addon', 'secret')", [now()])?;
        Ok(())
    }
    /// Hay algo pendiente de enviar.
    pub fn is_pending(&self) -> bool { self.db().query_row("SELECT EXISTS(SELECT 1 FROM sync WHERE dirty = 1)", [], |r| r.get(0)).unwrap_or(false) }

    /// Apunta como pendiente todo lo que hay aquí. Lo que ya lo estaba conserva su fecha.
    fn enroll(&self, secrets: &[&str]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute_batch("
            INSERT OR IGNORE INTO sync SELECT 'profile', uid, 1, 0, 1 FROM profile;
            INSERT OR IGNORE INTO sync SELECT 'setting', p.uid || '/' || s.key, 1, 0, 1 FROM setting s JOIN profile p ON p.id = s.profile WHERE s.key IN ('settings', 'learned-spanish', 'marked-spanish') OR s.key LIKE 'tracks:%' OR s.key LIKE 'vote:%';
            INSERT OR IGNORE INTO sync SELECT 'addon', 'plugins', 1, 0, 1 FROM setting WHERE profile = 1 AND key = 'plugins';
            INSERT OR IGNORE INTO sync SELECT 'addon', url, 1, 0, 1 FROM addon;
            INSERT OR IGNORE INTO sync SELECT 'list', uid, 1, 0, 1 FROM list;
            INSERT OR IGNORE INTO sync SELECT 'library', p.uid || '/' || i.id, i.added, 0, 1 FROM library i JOIN profile p ON p.id = i.profile;
            INSERT OR IGNORE INTO sync SELECT 'list_item', l.uid || '/' || i.id, i.added, 0, 1 FROM list_item i JOIN list l ON l.id = i.list;
            INSERT OR IGNORE INTO sync SELECT 'progress', p.uid || '/' || i.video, i.updated, 0, 1 FROM progress i JOIN profile p ON p.id = i.profile;
            UPDATE sync SET dirty = 1;")?;
        for s in secrets { tx.execute("INSERT OR IGNORE INTO sync VALUES ('secret', ?, 1, 0, 1)", [s])?; }
        Ok(tx.commit()?)
    }
    /// Lo pendiente de enviar, con su contenido de ahora.
    fn pending(&self, secret: Read) -> Result<Vec<Change>> {
        let db = self.db();
        let rows = db.prepare_cached("SELECT kind, key, updated FROM sync WHERE dirty = 1 LIMIT ?")?.query_map([BATCH], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let (mut out, mut bytes) = (Vec::new(), 0);
        for (kind, key, updated) in rows {
            let b = if kind == "secret" { secret(&key).map(|s| Value::from(s).to_string()) } else { body(&db, &kind, &key)?.map(|v| v.to_string()) };
            // Algo enorme no se envía: atascaría lo demás.
            if b.as_ref().is_some_and(|b| b.len() > MAX_BODY) { db.execute("UPDATE sync SET dirty = 0 WHERE kind = ? AND key = ?", [&kind, &key])?; continue }
            bytes += b.as_ref().map_or(0, |b| b.len() * if is_sealed(&kind) { 2 } else { 1 }) + key.len() + 80;
            out.push(Change { kind, key, updated, deleted: b.is_none(), body: b.unwrap_or_default() });
            if bytes > BATCH_BYTES { break }
        }
        Ok(out)
    }
    /// Enviado. Si ha vuelto a cambiar mientras tanto, sigue pendiente.
    fn sent(&self, all: &[Change]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for c in all { tx.execute("UPDATE sync SET dirty = 0 WHERE kind = ? AND key = ? AND updated = ?", params![c.kind, c.key, c.updated])?; }
        Ok(tx.commit()?)
    }
    /// Guarda lo que llega de otros aparatos, salvo que aquí haya algo más reciente. Con `first`, une perfiles y listas del mismo nombre.
    fn receive(&self, mut all: Vec<Change>, first: bool) -> Result<Done> {
        all.sort_by_key(|c| KINDS.iter().position(|k| *k == c.kind));
        let mut done = Done::default();
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("INSERT INTO sync_quiet VALUES (1)", [])?;
        for c in all {
            let v: Value = if c.deleted { Value::Null } else { match serde_json::from_str(&c.body) { Ok(v) => v, Err(_) => continue } };
            // De un addon borrado solo llega la huella de su dirección.
            let key = match (c.kind.as_str(), c.deleted) {
                ("addon", false) if v["plugins"].is_null() => match text(&v, "url") { Some(u) if outside("addon", &u) == c.key => u, _ => continue },
                ("addon", false) => "plugins".into(),
                ("addon", true) => {
                    let known = tx.prepare("SELECT url FROM addon UNION SELECT key FROM sync WHERE kind = 'addon' UNION SELECT 'plugins'")?.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
                    match known.into_iter().find(|u| outside("addon", u) == c.key) { Some(u) => u, None => continue }
                }
                _ => c.key.clone(),
            };
            let here = match tx.query_row("SELECT updated FROM sync WHERE kind = ? AND key = ?", [&c.kind, &key], |r| r.get(0)).optional()? { Some(t) => t, None => age(&tx, &c.kind, &key)? };
            if here >= c.updated && here > 0 { continue }
            if c.kind == "secret" { done.secrets.push(Secret { name: key.clone(), value: v.as_str().unwrap_or("").into() }) }
            else if write(&tx, &c.kind, &key, c.deleted, &v, first)? { done.changed = true }
            tx.execute("INSERT OR REPLACE INTO sync VALUES (?, ?, ?, ?, 0)", params![c.kind, key, c.updated, c.deleted])?;
        }
        tx.execute("DELETE FROM sync_quiet", [])?;
        tx.commit()?;
        Ok(done)
    }
}

// ---- Servidor ----
#[derive(Deserialize)]
struct Pull { cursor: i64, more: bool, changes: Vec<Change>, #[serde(default)] reset: bool }
#[derive(Deserialize)]
struct Token { token: String }

#[derive(Clone)]
pub struct Client { http: reqwest::Client, base: String }
impl Client {
    pub fn new(http: reqwest::Client, base: &str) -> Self { Self { http, base: base.trim_end_matches('/').into() } }

    /// Los fallos que explica el servidor llegan como `Service(código)`; `Unauthorized` es que hay que volver a entrar.
    async fn call(&self, method: reqwest::Method, path: &str, token: &str, body: Value) -> Result<Vec<u8>> {
        let r = self.http.request(method, format!("{}{path}", self.base)).bearer_auth(token).json(&body).send().await?;
        let status = r.status();
        let bytes = crate::http::read_limited(r, MAX_REPLY).await?;
        if status.is_success() { return Ok(bytes) }
        if status == 401 { return Err(Error::Unauthorized) }
        Err(serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| text(&v, "error")).map_or(Error::Status(status.as_u16()), Error::Service))
    }
    pub(crate) async fn ask(&self, path: &str, token: &str, body: Value) -> Result<Vec<u8>> { self.call(reqwest::Method::POST, path, token, body).await }
    async fn enter(&self, path: &str, body: Value) -> Result<String> { Ok(serde_json::from_slice::<Token>(&self.ask(path, "", body).await?)?.token) }

    /// Alta: el servidor manda un código a ese correo.
    pub async fn register(&self, email: &str, keys: &Keys, lang: &str) -> Result<()> { self.ask("/v1/register", "", json!({ "email": email, "auth": keys.auth, "lang": lang })).await.map(drop) }
    pub async fn confirm(&self, email: &str, code: &str, device: &str) -> Result<String> { self.enter("/v1/confirm", json!({ "email": email, "code": code, "device": device })).await }
    pub async fn login(&self, email: &str, keys: &Keys, device: &str) -> Result<String> { self.enter("/v1/login", json!({ "email": email, "auth": keys.auth, "device": device })).await }
    pub async fn forgot(&self, email: &str, lang: &str) -> Result<()> { self.ask("/v1/forgot", "", json!({ "email": email, "lang": lang })).await.map(drop) }
    pub async fn reset(&self, email: &str, keys: &Keys, code: &str, device: &str) -> Result<String> { self.enter("/v1/reset", json!({ "email": email, "auth": keys.auth, "code": code, "device": device })).await }
    pub async fn password(&self, token: &str, old: &Keys, new: &Keys) -> Result<()> { self.ask("/v1/password", token, json!({ "auth": old.auth, "new": new.auth })).await.map(drop) }
    pub async fn logout(&self, token: &str) -> Result<()> { self.ask("/v1/logout", token, json!({})).await.map(drop) }
    pub async fn remove(&self, token: &str, keys: &Keys) -> Result<()> { self.call(reqwest::Method::DELETE, "/v1/account", token, json!({ "auth": keys.auth })).await.map(drop) }

    async fn exchange(&self, token: &str, cursor: i64, changes: &[Change]) -> Result<Pull> { Ok(serde_json::from_slice(&self.ask("/v1/sync", token, json!({ "cursor": cursor, "changes": changes })).await?)?) }

    /// Envía lo pendiente y trae lo de los demás aparatos. `names` son las claves que se comparten y `secret` las lee.
    pub async fn sync(&self, store: &Store, token: &str, key: &[u8; 32], names: &[&str], secret: Read<'_>) -> Result<Done> {
        let mut state = store.account();
        let mut done = Done::default();
        if state.joining {
            // Primero se trae todo, para que lo de aquí se una a lo que ya hay en la cuenta en vez de duplicarlo.
            if state.first { store.db().execute("DELETE FROM sync", [])?; }
            let (mut all, mut cursor) = (vec![], 0);
            loop { let p = self.exchange(token, cursor, &[]).await?; all.extend(p.changes); cursor = p.cursor; if !p.more { break } }
            done = store.receive(unseal(key, all), state.first)?;
            let have: Vec<&str> = names.iter().copied().filter(|n| secret(n).is_some()).collect();
            store.enroll(&have)?;
            state = State { cursor, joining: false, first: false, ..state };
            store.set_account(&state)?;
        }
        let mut all = vec![];
        loop {
            let mine = store.pending(secret)?;
            let wire = mine.iter().map(|c| {
                let k = outside(&c.kind, &c.key);
                let body = if is_sealed(&c.kind) && !c.deleted { seal(key, &format!("{}/{k}", c.kind), &c.body)? } else { c.body.clone() };
                Ok(Change { key: k, body, ..c.clone() })
            }).collect::<Result<Vec<_>>>()?;
            let p = self.exchange(token, state.cursor, &wire).await?;
            store.sent(&mine)?;
            if p.reset { store.enroll(names)?; }
            state.cursor = p.cursor;
            all.extend(p.changes);
            if !p.more && mine.is_empty() { break }
        }
        let got = store.receive(unseal(key, all), false)?;
        done.changed |= got.changed;
        done.secrets.extend(got.secrets.into_iter().filter(|s| names.contains(&s.name.as_str())));
        done.secrets.retain(|s| names.contains(&s.name.as_str()));
        state.last = now() / 1000;
        store.set_account(&state)?;
        Ok(done)
    }
}
/// Lo que se cifró con otra contraseña no se puede leer: se deja pasar.
fn unseal(key: &[u8; 32], all: Vec<Change>) -> Vec<Change> {
    all.into_iter().filter_map(|c| if is_sealed(&c.kind) && !c.deleted { open(key, &format!("{}/{}", c.kind, c.key), &c.body).map(|body| Change { body, ..c }) } else { Some(c) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{LibraryItem, Progress};
    use std::collections::HashMap;

    fn film(id: &str) -> LibraryItem { LibraryItem { id: id.into(), kind: "movie".into(), name: id.to_uppercase(), poster: None } }
    fn seen(video: &str, position: f64) -> Progress { Progress { video: video.into(), meta: video.into(), kind: "movie".into(), name: "X".into(), poster: None, position, duration: 1000.0, watched: false } }
    fn manifest(id: &str) -> crate::addon::Manifest { serde_json::from_value(json!({ "id": id, "version": "1", "name": id, "types": [], "resources": [] })).unwrap() }

    /// El servidor en miniatura: guarda lo último de cada cosa y lo devuelve en desorden.
    #[derive(Default)]
    struct Cloud(HashMap<(String, String), Change>);
    impl Cloud {
        fn put(&mut self, s: &Store) {
            loop {
                let mine = s.pending(&|n| (n == "torbox").then(|| "clave".into())).unwrap();
                if mine.is_empty() { return }
                for c in &mine {
                    let c = Change { key: outside(&c.kind, &c.key), ..c.clone() };
                    let e = self.0.entry((c.kind.clone(), c.key.clone())).or_insert_with(|| c.clone());
                    if c.updated > e.updated { *e = c }
                }
                s.sent(&mine).unwrap();
            }
        }
        fn get(&self, s: &Store, first: bool) -> Done { s.receive(self.0.values().cloned().collect(), first).unwrap() }
    }
    fn tick() { std::thread::sleep(std::time::Duration::from_millis(3)) }

    #[test]
    fn two_devices_become_one() {
        let (pc, phone, mut cloud) = (Store::in_memory().unwrap(), Store::in_memory().unwrap(), Cloud::default());
        // El mismo perfil y la misma lista, hechos a mano en los dos sitios.
        let (a, b) = (pc.add_profile("Ana", 1).unwrap(), phone.add_profile("ana", 2).unwrap());
        let (la, lb) = (pc.add_list(a, "Terror").unwrap(), phone.add_list(b, "terror").unwrap());
        pc.toggle_library(a, &film("m1")).unwrap();
        pc.toggle_list(a, la, &film("m2")).unwrap();
        pc.save_addon("https://uno/clave/manifest.json", &manifest("uno")).unwrap();
        pc.set_setting(1, "settings", &json!({ "language": "es", "volume": 50 })).unwrap();
        pc.set_setting(1, "download-dir", &"C:/x").unwrap();
        phone.save_progress(b, &seen("m1", 100.0)).unwrap();
        phone.set_setting(1, "settings", &json!({ "language": "en", "volume": 80 })).unwrap();
        tick();
        pc.save_progress(a, &seen("m1", 400.0)).unwrap();

        pc.db().execute("DELETE FROM sync", []).unwrap();
        pc.enroll(&["torbox"]).unwrap();
        cloud.put(&pc);
        assert!(!cloud.0.values().any(|c| c.key.contains("clave") || c.key.contains("download-dir")));
        phone.db().execute("DELETE FROM sync", []).unwrap();
        let d = cloud.get(&phone, true);
        assert_eq!((d.changed, d.secrets), (true, vec![Secret { name: "torbox".into(), value: "clave".into() }]));
        assert_eq!(phone.profiles().unwrap().len(), 2);
        assert_eq!((phone.library(b).unwrap(), phone.list_items(b, lb).unwrap()), (vec![film("m1")], vec![film("m2")]));
        assert_eq!(phone.progress(b, "m1").unwrap().unwrap().position, 400.0);
        assert_eq!(phone.addons().unwrap()[0].url, "https://uno/clave/manifest.json");
        // Manda lo de la cuenta, menos lo propio de cada aparato.
        assert_eq!(phone.setting::<Value>(1, "settings").unwrap().unwrap(), json!({ "language": "es", "volume": 80 }));
        phone.enroll(&[]).unwrap();
        cloud.put(&phone);
        assert!(!cloud.get(&pc, false).changed);

        // Desde ahí, cada cambio pasa al otro, borrados incluidos, y no vuelve de rebote.
        tick();
        phone.toggle_library(b, &film("m1")).unwrap();
        phone.remove_addon("https://uno/clave/manifest.json").unwrap();
        phone.save_progress(b, &seen("m1", 700.0)).unwrap();
        cloud.put(&phone);
        assert!(cloud.get(&pc, false).changed && !pc.is_pending());
        assert!(pc.library(a).unwrap().is_empty() && pc.addons().unwrap().is_empty());
        assert_eq!(pc.progress(a, "m1").unwrap().unwrap().position, 700.0);
        tick();
        pc.remove_profile(a).unwrap();
        cloud.put(&pc);
        cloud.get(&phone, false);
        assert_eq!(phone.profiles().unwrap().len(), 1);
    }

    #[test]
    fn newest_change_stays() {
        let (pc, phone, mut cloud) = (Store::in_memory().unwrap(), Store::in_memory().unwrap(), Cloud::default());
        pc.save_progress(1, &seen("m", 100.0)).unwrap();
        cloud.put(&pc);
        tick();
        phone.save_progress(1, &seen("m", 300.0)).unwrap();
        // Sin conexión hasta ahora: lo suyo es más nuevo.
        cloud.get(&phone, false);
        assert_eq!(phone.progress(1, "m").unwrap().unwrap().position, 300.0);
        cloud.put(&phone);
        cloud.get(&pc, false);
        assert_eq!(pc.progress(1, "m").unwrap().unwrap().position, 300.0);
        // Un ajuste que no se comparte no entra aunque lo mande el servidor, ni un addon con otra huella.
        let bad = |kind: &str, key: &str, body: Value| Change { kind: kind.into(), key: key.into(), updated: now() + 999, deleted: false, body: body.to_string() };
        pc.receive(vec![bad("setting", "main/download-dir", json!("C:/malo")), bad("addon", "otra", json!({ "url": "https://x", "manifest": "{}" })), bad("raro", "x", json!(1))], false).unwrap();
        assert!(pc.setting::<String>(1, "download-dir").unwrap().is_none() && pc.addons().unwrap().is_empty());
    }

    #[test]
    fn password_opens_only_its_own() {
        let (a, b) = (keys(" Ana@x.es", "uno"), keys("ana@x.es", "uno"));
        assert_eq!((a.auth.len(), &a.auth, a.cipher), (64, &b.auth, b.cipher));
        assert_ne!(a.auth, hex(&a.cipher));
        let c = keys("ana@x.es", "dos");
        let s = seal(&a.cipher, "secret/torbox", "ñ clave").unwrap();
        assert_eq!(open(&a.cipher, "secret/torbox", &s).as_deref(), Some("ñ clave"));
        assert!(open(&c.cipher, "secret/torbox", &s).is_none() && open(&a.cipher, "secret/tmdb", &s).is_none() && open(&a.cipher, "secret/torbox", "0g").is_none());
        assert_eq!(from_hex(&hex(&a.cipher)), Some(a.cipher));
    }
}
