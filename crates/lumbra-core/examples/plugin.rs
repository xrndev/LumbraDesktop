//! Prueba plugins sueltos: `cargo run -p lumbra-core --example plugin -- [--red] fichero.js...`
//! Sin `--red` no pueden hacer ninguna petición: solo se comprueba que cargan y arrancan.
use lumbra_core::{http, plugin};

#[tokio::main]
async fn main() {
    let (flags, files): (Vec<_>, Vec<_>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    let limits = plugin::Limits { requests: if flags.iter().any(|f| f == "--red") { 80 } else { 0 }, time: std::time::Duration::from_secs(20), ..Default::default() };
    let client = http::sandboxed_client().expect("cliente");
    let query = plugin::Query { tmdb_id: "10378".into(), series: false, season: None, episode: None };
    for f in files {
        let code = std::fs::read_to_string(&f).expect("fichero");
        let t = std::time::Instant::now();
        let out = match plugin::run(&client, &code, &query, limits).await { Ok(s) => format!("bien, {} fuentes", s.len()), Err(e) => format!("FALLA: {e}") };
        println!("{f}: {out} ({} ms)", t.elapsed().as_millis());
    }
}
