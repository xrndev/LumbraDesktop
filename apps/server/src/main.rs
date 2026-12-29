//! Cuentas de Lumbra: entrada con correo y contraseña, sincronización entre los aparatos de cada persona y salas para ver algo a la vez.
//!
//! Se configura con variables de entorno:
//! `LUMBRA_DB` (fichero de datos), `LUMBRA_ESCUCHA` (dirección, 0.0.0.0:8080), `LUMBRA_SMTP` (smtps://usuario:clave@servidor:465) y `LUMBRA_REMITE` (Lumbra <correo>).
//! `LUMBRA_COPIAS` es la carpeta de las copias diarias; sin ella no se hacen.
//! Con `LUMBRA_SMTP=consola` los códigos salen por pantalla: solo para pruebas.
mod accounts;
mod db;
mod limit;
mod mail;
mod rooms;
mod sync;
#[cfg(test)]
mod tests;

use axum::extract::{DefaultBodyLimit, FromRequestParts, State};
use axum::http::{HeaderMap, StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use std::sync::Arc;

pub struct Server { pub db: db::Db, pub limits: limit::Limits, pub mail: mail::Mail, pub rooms: rooms::Rooms, pub hashing: tokio::sync::Semaphore }
pub type App = Arc<Server>;

/// Fallo que se cuenta al cliente: un código corto y estable, que la aplicación traduce.
#[derive(Debug, PartialEq)]
pub enum Fail { Bad(&'static str), Login, Session, Busy, Full, Inside }
impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Bad(c) => (StatusCode::BAD_REQUEST, c),
            Self::Login => (StatusCode::FORBIDDEN, "credenciales"),
            Self::Session => (StatusCode::UNAUTHORIZED, "sesion"),
            Self::Busy => (StatusCode::TOO_MANY_REQUESTS, "espera"),
            Self::Full => (StatusCode::INSUFFICIENT_STORAGE, "lleno"),
            Self::Inside => (StatusCode::INTERNAL_SERVER_ERROR, "servidor"),
        };
        (status, Json(serde_json::json!({ "error": code }))).into_response()
    }
}
impl From<rusqlite::Error> for Fail { fn from(e: rusqlite::Error) -> Self { eprintln!("base de datos: {e}"); Self::Inside } }
impl From<tokio::task::JoinError> for Fail { fn from(e: tokio::task::JoinError) -> Self { eprintln!("tarea: {e}"); Self::Inside } }

/// Dirección de quien llama. La última la pone nuestro proxy; las anteriores las puede inventar el cliente.
pub struct Ip(pub String);
impl<S: Send + Sync> FromRequestParts<S> for Ip {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(p: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(p.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next()).map_or_else(|| "directo".into(), |v| v.trim().into())))
    }
}
pub fn bearer(h: &HeaderMap) -> Option<&str> { h.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ") }

pub fn router(app: App) -> Router {
    Router::new()
        .route("/salud", get(|State(a): State<App>| async move { a.db.run(|c| Ok(c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))?)).await.map(|_| "bien") }))
        .route("/privacidad", get(|| async { axum::response::Html(include_str!("privacidad.html")) }))
        .route("/v1/register", post(accounts::register))
        .route("/v1/confirm", post(accounts::confirm))
        .route("/v1/login", post(accounts::login))
        .route("/v1/logout", post(accounts::logout))
        .route("/v1/forgot", post(accounts::forgot))
        .route("/v1/reset", post(accounts::reset))
        .route("/v1/password", post(accounts::password))
        .route("/v1/account", delete(accounts::remove))
        .route("/v1/sync", post(sync::sync))
        .route("/v1/room", post(rooms::room))
        .layer(DefaultBodyLimit::max(4 << 20))
        .with_state(app)
}

#[tokio::main]
async fn main() {
    let var = |n: &str, d: &str| std::env::var(n).unwrap_or_else(|_| d.into());
    let start = || -> Result<App, String> {
        Ok(Arc::new(Server {
            db: db::Db::open(&var("LUMBRA_DB", "lumbra-server.db")).map_err(|e| e.to_string())?,
            limits: Default::default(), rooms: Default::default(),
            mail: mail::Mail::new(&std::env::var("LUMBRA_SMTP").map_err(|_| "falta LUMBRA_SMTP")?, &var("LUMBRA_REMITE", "Lumbra <no-responder@localhost>"))?,
            hashing: tokio::sync::Semaphore::new(3),
        }))
    };
    let app = match start() { Ok(a) => a, Err(e) => { eprintln!("no arranca: {e}"); std::process::exit(1) } };
    let listen = var("LUMBRA_ESCUCHA", "0.0.0.0:8080");
    let socket = match tokio::net::TcpListener::bind(&listen).await { Ok(s) => s, Err(e) => { eprintln!("{listen}: {e}"); std::process::exit(1) } };
    let cleaner = app.clone();
    tokio::spawn(async move {
        let copies = std::env::var_os("LUMBRA_COPIAS").map(std::path::PathBuf::from);
        loop {
            cleaner.limits.prune();
            cleaner.rooms.prune();
            let _ = cleaner.db.run(db::prune).await;
            if let Some(d) = copies.clone() { let _ = cleaner.db.run(move |c| db::backup(c, &d)).await; }
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    });
    println!("escuchando en {listen}");
    if let Err(e) = axum::serve(socket, router(app)).with_graceful_shutdown(stop()).await { eprintln!("{e}") }
}
/// Docker avisa con SIGTERM antes de cortar.
async fn stop() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}
