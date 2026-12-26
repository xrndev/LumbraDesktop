//! Exporta una base de datos de prueba a un fichero de copia. Uso: copia <base.db> <copia.json>
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let store = lumbra_core::store::Store::open(std::path::Path::new(&a[1])).unwrap();
    std::fs::write(&a[2], store.export().unwrap().to_string()).unwrap();
}
