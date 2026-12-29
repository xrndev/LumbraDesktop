//! Salas para ver algo a la vez desde sitios distintos. Solo viven en memoria y todo llega cifrado:
//! el servidor no sabe qué se ve ni quién lo ve, solo reparte el último estado.
use crate::{App, Fail, Ip};
use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const MAX_ROOMS: usize = 5_000;
const MAX_PEOPLE: usize = 12;
const MAX_BODY: usize = 8 << 10;
const MAX_NAME: usize = 400;
/// Menos que lo que espera la aplicación por una respuesta.
const WAIT: Duration = Duration::from_secs(20);
/// Quien no pregunta en este tiempo ya no está.
const GONE: Duration = Duration::from_secs(50);

struct Person { name: String, seen: Instant }
struct Room { stamp: u64, version: u64, body: String, at: Instant, people: HashMap<String, Person>, bell: Arc<Notify> }
impl Room {
    fn changed(&mut self) { self.stamp += 1; self.bell.notify_waiters() }
    fn sweep(&mut self) { let n = self.people.len(); self.people.retain(|_, p| p.seen.elapsed() < GONE); if self.people.len() != n { self.changed() } }
}
#[derive(Default)]
pub struct Rooms(Mutex<HashMap<String, Room>>);
impl Rooms {
    fn all(&self) -> std::sync::MutexGuard<'_, HashMap<String, Room>> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn prune(&self) { self.all().retain(|_, r| { r.sweep(); !r.people.is_empty() }) }
}

#[derive(Deserialize)]
pub struct Ask {
    room: String, who: String, #[serde(default)] name: String,
    /// Sello de lo último que tiene quien pregunta: si no hay nada más nuevo, se espera.
    #[serde(default)] seen: u64,
    #[serde(default)] body: Option<String>,
    #[serde(default)] create: bool, #[serde(default)] leave: bool,
}
#[derive(Serialize)]
pub struct Reply { stamp: u64, version: u64, body: String, /** Milisegundos desde que se envió. */ age: u64, people: Vec<String> }

fn is_id(s: &str, n: usize) -> bool { s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit()) }

pub async fn room(State(app): State<App>, Ip(ip): Ip, Json(q): Json<Ask>) -> Result<Json<Reply>, Fail> {
    if !is_id(&q.room, 64) || !is_id(&q.who, 32) || q.name.len() > MAX_NAME || q.body.as_ref().is_some_and(|b| b.len() > MAX_BODY) { return Err(Fail::Bad("datos")) }
    if !app.limits.allow(format!("sala:{ip}"), 300, Duration::from_secs(60)) { return Err(Fail::Busy) }
    let end = Instant::now() + WAIT;
    let acts = q.body.is_some() || q.create || q.leave;
    let (mut body, mut first) = (q.body, true);
    loop {
        let bell = {
            let mut all = app.rooms.all();
            if q.create && first && !all.contains_key(&q.room) {
                if all.len() >= MAX_ROOMS { return Err(Fail::Full) }
                all.insert(q.room.clone(), Room { stamp: 0, version: 0, body: String::new(), at: Instant::now(), people: HashMap::new(), bell: Arc::default() });
            }
            let Some(r) = all.get_mut(&q.room) else {
                // Probar códigos al azar sale caro.
                if !app.limits.allow(format!("sala-mala:{ip}"), 20, Duration::from_secs(600)) { return Err(Fail::Busy) }
                return Err(Fail::Bad("sala"));
            };
            r.sweep();
            if q.leave {
                r.people.remove(&q.who);
                r.changed();
                let empty = r.people.is_empty();
                if empty { all.remove(&q.room); }
                return Ok(Json(Reply { stamp: 0, version: 0, body: String::new(), age: 0, people: vec![] }));
            }
            if let Some(p) = r.people.get_mut(&q.who) { p.seen = Instant::now() }
            else if r.people.len() >= MAX_PEOPLE { return Err(Fail::Full) }
            else { r.people.insert(q.who.clone(), Person { name: q.name.clone(), seen: Instant::now() }); r.changed() }
            if let Some(b) = body.take() { r.body = b; r.at = Instant::now(); r.version += 1; r.changed() }
            first = false;
            if acts || r.stamp != q.seen || Instant::now() >= end {
                let mut people: Vec<_> = r.people.iter().collect();
                people.sort_by_key(|p| p.0);
                return Ok(Json(Reply { stamp: r.stamp, version: r.version, body: r.body.clone(), age: r.at.elapsed().as_millis() as u64, people: people.into_iter().map(|p| p.1.name.clone()).collect() }));
            }
            // Pedido antes de soltar la lista: así no se pierde un aviso que llegue justo ahora.
            r.bell.clone().notified_owned()
        };
        let _ = tokio::time::timeout_at(end.into(), bell).await;
    }
}
