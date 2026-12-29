//! Ver lo mismo a la vez desde sitios distintos. Cada uno usa sus propias fuentes; solo se comparte qué se ve, por dónde va y si está en pausa.
//!
//! Del código salen el nombre de la sala y la clave que lo cifra todo, así que el servidor solo ve textos ilegibles.
use crate::{Error, Result, sync, transfer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

/// Lo que se ve: lo justo para abrirlo en otro aparato.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Show { pub id: String, pub kind: String, pub name: String, pub poster: Option<String>, pub video: String }
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shared { pub show: Show, pub paused: bool, pub position: f64, /** Quién hizo el último cambio. */ pub by: String }
impl Shared {
    /// Por dónde debería ir ahora.
    pub fn expected(&self, age: Duration) -> f64 { self.position + if self.paused { 0.0 } else { age.as_secs_f64() } }
}
#[derive(Debug, Clone, Default)]
pub struct News { pub stamp: u64, pub version: u64, pub shared: Option<Shared>, pub age: Duration, pub people: Vec<String> }
#[derive(Deserialize)]
struct Reply { stamp: u64, version: u64, body: String, age: u64, people: Vec<String> }

#[derive(Clone)]
pub struct Room { client: sync::Client, id: String, key: [u8; 32], who: String, name: String }

/// Código nuevo, de 60 bits.
pub fn code() -> Result<String> { transfer::random_code() }

impl Room {
    /// Tarda a propósito en sacar la clave: fuera del hilo de la interfaz. `Service("sala")`: no hay ninguna con ese código.
    pub async fn enter(client: sync::Client, code: &str, name: &str, create: bool) -> Result<(Self, News)> {
        let code = transfer::clean(code).ok_or(Error::Service("sala".into()))?;
        let keys = tokio::task::spawn_blocking(move || sync::keys("sala", &code)).await.map_err(|e| Error::Storage(e.to_string()))?;
        let mut who = [0; 16];
        getrandom::fill(&mut who).map_err(|e| Error::Storage(e.to_string()))?;
        let room = Self { client, id: keys.auth, key: keys.cipher, who: sync::hex(&who), name: name.chars().take(40).collect() };
        // Sin crearla, preguntar sin sello contesta enseguida: al entrar siempre hay algo nuevo.
        let news = room.ask(json!({ "create": create })).await?;
        Ok((room, news))
    }
    async fn ask(&self, mut q: Value) -> Result<News> {
        q["room"] = self.id.as_str().into();
        q["who"] = self.who.as_str().into();
        q["name"] = sync::seal(&self.key, "nombre", &self.name)?.into();
        let r: Reply = serde_json::from_slice(&self.client.ask("/v1/room", "", q).await?)?;
        Ok(News {
            stamp: r.stamp, version: r.version, age: Duration::from_millis(r.age),
            shared: sync::open(&self.key, "estado", &r.body).and_then(|s| serde_json::from_str(&s).ok()),
            people: r.people.iter().filter_map(|n| sync::open(&self.key, "nombre", n)).collect(),
        })
    }
    /// Lo que cambie después de `seen`; si nada cambia, tarda unos veinte segundos.
    pub async fn wait(&self, seen: u64) -> Result<News> { self.ask(json!({ "seen": seen })).await }
    pub async fn send(&self, s: &Shared) -> Result<News> { self.ask(json!({ "body": sync::seal(&self.key, "estado", &serde_json::to_string(s)?)? })).await }
    pub async fn leave(&self) -> Result<()> { self.ask(json!({ "leave": true })).await.map(drop) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_the_clock() {
        let s = Shared { position: 100.0, ..Default::default() };
        assert_eq!((s.expected(Duration::from_secs(5)), Shared { paused: true, ..s }.expected(Duration::from_secs(5))), (105.0, 100.0));
        let c = code().unwrap();
        assert_eq!((c.len(), transfer::clean(&c.to_lowercase())), (14, Some(c.replace('-', ""))));
        assert!(transfer::clean("ABC").is_none());
    }
}
