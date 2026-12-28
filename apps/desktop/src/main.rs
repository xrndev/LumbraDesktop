#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Lumbra para escritorio.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let first = std::env::args().nth(1);
    // Lo llama la tarea programada, sin ventana.
    if first.as_deref() == Some("--avisos") { lumbra_desktop::notices::show(); return Ok(()) }
    lumbra_desktop::run(first)
}
