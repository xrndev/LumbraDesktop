//! Núcleo de Lumbra. Sin interfaz ni dependencias de un sistema operativo concreto.
pub mod addon;
pub mod cast;
pub mod debrid;
pub mod download;
pub mod filter;
pub mod http;
pub mod lang;
pub mod news;
pub mod people;
pub mod platforms;
pub mod plugin;
pub mod release;
pub mod share;
pub mod skip;
pub mod store;
pub mod sagas;
pub mod subs;
pub mod sync;
pub mod taste;
pub mod time;
pub mod tmdb;
pub mod import;
pub mod link;
pub mod market;
pub mod together;
pub mod trakt;
pub mod translate;
pub mod transfer;
pub mod update;
pub mod voice;

#[derive(Debug)]
pub enum Error {
    Network(String),
    /// Respuesta HTTP con error.
    Status(u16),
    TooLarge,
    Data(String),
    /// Clave de debrid incorrecta o caducada.
    Unauthorized,
    /// El servicio aún no tiene el archivo descargado.
    NotCached,
    NoVideo,
    Service(String),
    Plugin(String),
    Timeout,
    Storage(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(e) => write!(f, "red: {e}"),
            Self::Status(s) => write!(f, "el servidor respondió {s}"),
            Self::TooLarge => f.write_str("respuesta demasiado grande"),
            Self::Data(e) => write!(f, "datos no válidos: {e}"),
            Self::Unauthorized => f.write_str("clave no válida"),
            Self::NotCached => f.write_str("no está en caché"),
            Self::NoVideo => f.write_str("no contiene el vídeo pedido"),
            Self::Service(e) => write!(f, "servicio: {e}"),
            Self::Plugin(e) => write!(f, "plugin: {e}"),
            Self::Timeout => f.write_str("tiempo agotado"),
            Self::Storage(e) => write!(f, "almacenamiento: {e}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        // Sin la URL: puede llevar claves de debrid o de un addon.
        let e = e.without_url();
        if e.is_timeout() { Self::Timeout } else { Self::Network(e.to_string()) }
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self { Self::Data(e.to_string()) }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self { Self::Storage(e.to_string()) }
}
pub type Result<T> = std::result::Result<T, Error>;
