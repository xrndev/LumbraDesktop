//! Muestra las filas reales de cada plataforma: `cargo run -p lumbra-core --example plataformas -- ES es`
use lumbra_core::{http, platforms};
#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (country, language) = (a.first().map_or("ES", |s| s), a.get(1).map_or("es", |s| s));
    let client = http::client().expect("cliente");
    for (code, name, _) in platforms::PLATFORMS {
        match platforms::fetch(&client, code, country, language).await {
            Ok(rows) => for (k, r) in platforms::Kind::ALL.iter().zip(rows) { println!("{name} {k:?}: {} · {}", r.len(), r.iter().take(6).map(|m| m.name.as_str()).collect::<Vec<_>>().join(" | ")) },
            Err(e) => println!("{name}: {e}"),
        }
    }
}
