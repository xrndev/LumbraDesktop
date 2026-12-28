use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Convierte `translations/textos.txt` en los ficheros que entiende Slint. Falla si falta algún texto.
fn translations(out: &Path) {
    let table = fs::read_to_string("translations/textos.txt").expect("falta translations/textos.txt");
    let mut rows = table.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).map(|l| l.split('|').map(str::trim).collect::<Vec<_>>());
    let head = rows.next().expect("tabla vacía");
    let rows: Vec<_> = rows.collect();
    for r in &rows {
        assert!(r.len() == head.len() && r.iter().all(|c| !c.is_empty()), "textos.txt: columnas mal en «{}»", r[0]);
        assert!(r.iter().all(|c| *c == "=" || c.contains("{}") == r[0].contains("{}")), "textos.txt: falta {{}} en «{}»", r[0]);
    }
    let known: BTreeSet<&str> = rows.iter().map(|r| r[0]).collect();
    for f in fs::read_dir("ui").expect("ui").flatten() {
        let code = fs::read_to_string(f.path()).expect("slint");
        for part in code.split("@tr(\"").skip(1) {
            let text = part.split('"').next().unwrap_or("");
            assert!(known.contains(text), "sin traducir en {}: «{text}»", f.path().display());
        }
    }
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    for (i, lang) in head.iter().enumerate().skip(1) {
        let mut po = String::from("msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Content-Transfer-Encoding: 8bit\\n\"\n");
        for r in &rows { po += &format!("\nmsgid \"{}\"\nmsgstr \"{}\"\n", q(r[0]), q(if r[i] == "=" { r[0] } else { r[i] })); }
        let dir = out.join(lang).join("LC_MESSAGES");
        fs::create_dir_all(&dir).expect("traducciones");
        fs::write(dir.join("lumbra-desktop.po"), po).expect("traducciones");
    }
}

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("translations");
    translations(&out);
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations(out);
    slint_build::compile_with_config("ui/app.slint", config).expect("error al compilar la interfaz");
    // Al compilar para Android desde Windows no hay recursos de Windows.
    #[cfg(windows)]
    if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "windows") {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        winresource::WindowsResource::new().set_icon("assets/icon.ico").set("ProductName", "Lumbra").set("FileDescription", "Lumbra").compile().expect("icono");
    }
    println!("cargo:rerun-if-changed=translations");
    println!("cargo:rerun-if-changed=ui");
}
