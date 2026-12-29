//! Enseña datos reales de los servicios públicos: cargo run -p lumbra-core --example explorar
use lumbra_core::{http, news, platforms, skip};
#[tokio::main]
async fn main() {
    let c = http::client().unwrap();
    println!("{:?}", platforms::genres(&c, "es").await.map(|g| g.len()));
    for (f, name) in [(platforms::Filter { codes: vec!["prv".into()], genre: Some("hrr".into()), years: Some((2010, 2019)), score: Some(7), ..Default::default() }, "terror"),
        (platforms::Filter { kids: true, codes: vec!["dnp".into()], ..Default::default() }, "niños"), (platforms::Filter { kids: true, query: Some("frozen".into()), ..Default::default() }, "buscar niños"),
        (platforms::Filter { sort: platforms::Sort::Score, series: Some(true), ..Default::default() }, "mejores")] {
        match platforms::browse(&c, &f, "ES", "es", None).await { Ok((v, n)) => println!("{name}: {} más={} {:?}", v.len(), n.is_some(), v.iter().take(6).map(|m| (&m.name, &m.release_info, &m.imdb_rating)).collect::<Vec<_>>()), Err(e) => println!("{name}: {e}") }
    }
    println!("{:?}", news::fetch(&c, &["tt11198330".into(), "tt9288030".into()]).await.map(|v| v.into_iter().take(3).collect::<Vec<_>>()));
    println!("{:?}", skip::fetch(&c, "tt0944947", Some(1399), 1, 1, 3600.0).await);
}
