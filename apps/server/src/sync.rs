//! Sincronización: cada aparato envía lo que ha cambiado y recibe lo de los demás. De dos versiones de lo mismo gana la más reciente.
use crate::{App, Fail, accounts, bearer, db::now};
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const KINDS: [&str; 8] = ["profile", "setting", "addon", "library", "progress", "list", "list_item", "secret"];
const MAX_RECORDS: i64 = 100_000;
const MAX_BYTES: i64 = 40 << 20;
const PAGE: usize = 1000;
const PAGE_BYTES: usize = 2 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change { pub kind: String, pub key: String, pub updated: i64, #[serde(default)] pub deleted: bool, #[serde(default)] pub body: String }
#[derive(Deserialize)]
pub struct Push { pub cursor: i64, #[serde(default)] pub changes: Vec<Change> }
#[derive(Debug, Serialize, Deserialize)]
pub struct Pull {
    pub cursor: i64, pub more: bool, pub changes: Vec<Change>,
    /// El servidor sabe menos que el aparato (se recuperó una copia): hay que enviárselo todo otra vez.
    pub reset: bool,
}

pub async fn sync(State(app): State<App>, h: HeaderMap, Json(q): Json<Push>) -> Result<Json<Pull>, Fail> {
    let token = bearer(&h).ok_or(Fail::Session)?.to_string();
    let limits = app.clone();
    app.db.run(move |c| {
        let id = accounts::account(c, &token)?;
        if !limits.limits.allow(format!("sync:{id}"), 600, Duration::from_secs(600)) { return Err(Fail::Busy) }
        exchange(c, id, &q).map(Json)
    }).await
}

fn exchange(c: &mut Connection, id: i64, q: &Push) -> Result<Pull, Fail> {
    let tx = c.transaction()?;
    let mut seq: i64 = tx.query_row("SELECT seq FROM account WHERE id = ?", [id], |r| r.get(0))?;
    let reset = q.cursor > seq;
    let since = if reset { 0 } else { q.cursor.max(0) };
    if !q.changes.is_empty() {
        let start = seq;
        let mut put = tx.prepare_cached("INSERT INTO record VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(account, kind, key) DO UPDATE SET updated = ?4, deleted = ?5, body = ?6, seq = ?7 WHERE updated < ?4")?;
        for r in &q.changes {
            if !KINDS.contains(&r.kind.as_str()) || r.key.is_empty() || r.key.len() > 400 || r.body.len() > 512 << 10 { return Err(Fail::Bad("datos")) }
            // Un reloj adelantado no puede ganar para siempre.
            let updated = r.updated.clamp(0, now());
            if put.execute(params![id, r.kind, r.key, updated, r.deleted, if r.deleted { "" } else { &r.body }, seq + 1])? > 0 { seq += 1 }
        }
        drop(put);
        if seq != start {
            tx.execute("UPDATE account SET seq = ? WHERE id = ?", [seq, id])?;
            let (n, bytes): (i64, i64) = tx.query_row("SELECT COUNT(*), COALESCE(SUM(LENGTH(body)), 0) FROM record WHERE account = ?", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if n > MAX_RECORDS || bytes > MAX_BYTES { return Err(Fail::Full) }
        }
    }
    let mut out = Pull { cursor: since, more: false, changes: vec![], reset };
    {
        let mut get = tx.prepare_cached("SELECT kind, key, updated, deleted, body, seq FROM record WHERE account = ? AND seq > ? ORDER BY seq")?;
        let mut rows = get.query([id, since])?;
        let mut bytes = 0;
        while let Some(r) = rows.next()? {
            if out.changes.len() == PAGE || bytes > PAGE_BYTES { out.more = true; break }
            let ch = Change { kind: r.get(0)?, key: r.get(1)?, updated: r.get(2)?, deleted: r.get(3)?, body: r.get(4)? };
            bytes += ch.body.len() + ch.key.len() + 80;
            out.cursor = r.get(5)?;
            out.changes.push(ch);
        }
    }
    if !out.more { out.cursor = seq }
    tx.commit()?;
    Ok(out)
}
