//! Base de datos SQLite del servidor.
use crate::Fail;
use rusqlite::Connection;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Cambios de la base, en orden. Los publicados no se tocan: cada cambio nuevo se añade al final.
const MIGRATIONS: [&str; 1] = ["
CREATE TABLE account(id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE, salt BLOB NOT NULL, hash BLOB NOT NULL, created INTEGER NOT NULL, seq INTEGER NOT NULL DEFAULT 0);
CREATE TABLE session(token BLOB PRIMARY KEY, account INTEGER NOT NULL REFERENCES account ON DELETE CASCADE, device TEXT NOT NULL, created INTEGER NOT NULL, used INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX session_account ON session(account);
CREATE TABLE code(email TEXT NOT NULL, reason TEXT NOT NULL, code BLOB NOT NULL, salt BLOB, hash BLOB, expires INTEGER NOT NULL, tries INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(email, reason)) WITHOUT ROWID;
CREATE TABLE record(account INTEGER NOT NULL REFERENCES account ON DELETE CASCADE, kind TEXT NOT NULL, key TEXT NOT NULL, updated INTEGER NOT NULL, deleted INTEGER NOT NULL, body TEXT NOT NULL, seq INTEGER NOT NULL, PRIMARY KEY(account, kind, key)) WITHOUT ROWID;
CREATE INDEX record_seq ON record(account, seq);"];

/// Un aparato que no se usa en este tiempo tiene que volver a entrar.
const SESSION_DAYS: i64 = 180;

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

/// Milisegundos desde 1970.
pub fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }

impl Db {
    pub fn open(path: &str) -> rusqlite::Result<Self> {
        let mut c = Connection::open(path)?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000; PRAGMA secure_delete=ON;")?;
        let version = c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?.max(0) as usize;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = c.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
        }
        Ok(Self(Arc::new(Mutex::new(c))))
    }
    /// Trabaja con la base fuera de los hilos que atienden la red.
    pub async fn run<T: Send + 'static>(&self, f: impl FnOnce(&mut Connection) -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || f(&mut db.lock().unwrap_or_else(|e| e.into_inner()))).await?
    }
}

/// Copia entera de cada día en `dir`; se guardan las siete últimas.
pub fn backup(c: &mut Connection, dir: &std::path::Path) -> Result<(), Fail> {
    let day = now() / 86_400_000;
    let name = |d: i64| dir.join(format!("copia-{d}.db"));
    if name(day).exists() { return Ok(()) }
    // Primero con otro nombre: una copia a medias no debe pasar por buena.
    let part = dir.join("copia.parte");
    let _ = std::fs::remove_file(&part);
    c.execute("VACUUM INTO ?", [part.to_string_lossy()])?;
    std::fs::rename(&part, name(day)).map_err(|e| { eprintln!("copia: {e}"); Fail::Inside })?;
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = f.file_name().to_string_lossy().strip_prefix("copia-").and_then(|n| n.strip_suffix(".db")).and_then(|n| n.parse::<i64>().ok()).is_some_and(|d| d <= day - 7);
        if old { let _ = std::fs::remove_file(f.path()); }
    }
    Ok(())
}

pub fn prune(c: &mut Connection) -> Result<(), Fail> {
    c.execute("DELETE FROM code WHERE expires < ?", [now()])?;
    c.execute("DELETE FROM session WHERE used < ?", [now() - SESSION_DAYS * 86_400_000])?;
    Ok(())
}
