fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Una función que falte debe verse al compilar, no al abrir la aplicación.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "android") { println!("cargo:rustc-link-arg-cdylib=-Wl,--no-undefined") }
}
