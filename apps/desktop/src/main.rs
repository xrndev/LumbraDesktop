#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Lumbra para escritorio.
fn main() -> Result<(), Box<dyn std::error::Error>> { lumbra_desktop::run(std::env::args().nth(1)) }
