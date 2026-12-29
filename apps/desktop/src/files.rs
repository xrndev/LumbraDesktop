//! Ventanas del sistema para elegir ficheros. En Android no las hay todavía y sus ajustes no se muestran.
use std::path::PathBuf;

#[cfg(not(target_os = "android"))]
mod ask {
    use super::PathBuf;
    pub fn save(name: &str) -> Option<PathBuf> { rfd::FileDialog::new().add_filter("Lumbra", &["json"]).set_file_name(name).save_file() }
    pub fn open() -> Option<PathBuf> { rfd::FileDialog::new().add_filter("Lumbra", &["json"]).pick_file() }
    /// Exportación de IMDb o Letterboxd.
    pub fn table() -> Option<PathBuf> { rfd::FileDialog::new().add_filter("CSV, ZIP", &["csv", "zip"]).pick_file() }
    pub fn folder() -> Option<PathBuf> { rfd::FileDialog::new().pick_folder() }
}
#[cfg(target_os = "android")]
mod ask {
    use super::PathBuf;
    pub fn save(_: &str) -> Option<PathBuf> { None }
    pub fn open() -> Option<PathBuf> { None }
    pub fn folder() -> Option<PathBuf> { None }
}
pub use ask::{folder, open, save};
#[cfg(not(target_os = "android"))]
pub use ask::table;
