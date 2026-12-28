//! Informe de errores: lo que ha fallado hace poco, sin claves, direcciones ni nada que diga quién lo usa.
use crate::app::{App, data_dir};
use crate::settings;
use crate::*;
use slint::ComponentHandle;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

static LINES: Mutex<VecDeque<(Instant, String)>> = Mutex::new(VecDeque::new());
const KEPT: usize = 60;
const CRASH: &str = "ultimo-fallo.txt";

/// Escribe un fallo en la salida de errores y lo recuerda para el informe.
#[macro_export]
macro_rules! note { ($($a:tt)*) => { $crate::report::add(format!($($a)*)) } }

pub fn add(text: String) {
    eprintln!("{text}");
    let mut l = LINES.lock().unwrap_or_else(|e| e.into_inner());
    if l.len() >= KEPT { l.pop_front(); }
    l.push_back((Instant::now(), text));
}

/// Quita direcciones, rutas, correos y todo lo que parezca una clave. Ante la duda, lo quita.
pub fn redact(text: &str) -> String {
    let word = |w: &str| -> String {
        let core = w.trim_matches(|c: char| !c.is_alphanumeric());
        if w.contains("://") { return "[dirección]".into() }
        if w.contains('@') { return "[correo]".into() }
        // Sitio del código donde ha fallado: hace falta y no dice nada de nadie.
        if let Some(at) = w.find(".rs:") { let name = w[..at].rsplit(['/', '\\']).next().unwrap_or(""); return format!("{name}{}", &w[at..]) }
        if w.contains('\\') || w.matches('/').count() > 1 { return "[ruta]".into() }
        if core.split(':').next().is_some_and(|h| h.parse::<std::net::Ipv4Addr>().is_ok()) || core.parse::<std::net::Ipv6Addr>().is_ok() { return "[ip]".into() }
        if core.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_')).any(|r| r.len() >= 16 && r.bytes().any(|b| b.is_ascii_digit())) || core.len() >= 40 { return "[oculto]".into() }
        let host = core.split([':', '/', '?']).next().unwrap_or("");
        let end = host.rsplit('.').next().unwrap_or("");
        if host.contains('.') && end.len() >= 2 && end.bytes().all(|b| b.is_ascii_alphabetic()) { return "[servidor]".into() }
        w.into()
    };
    // El nombre de la carpeta personal puede llevar espacios.
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok().filter(|h| h.len() > 3);
    let text = home.map_or(text.to_string(), |h| text.replace(&h, "/~/"));
    // Una dirección se quita entera: la clave puede ir detrás de un «=» o de una coma.
    text.lines().map(|l| l.split([' ', '\t', '"', '\'', '`', '<', '>']).filter(|w| !w.is_empty()).map(word).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
}

/// Un cierre inesperado queda escrito, ya limpio, para el siguiente informe.
pub fn catch_crashes() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let what = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let _ = std::fs::write(data_dir().join(CRASH), format!("{} · {}\n{}", env!("CARGO_PKG_VERSION"), lumbra_core::time::iso(lumbra_core::time::now()), redact(&format!("{place} {what}"))));
        before(info);
    }));
}

impl App {
    fn report(&self) -> String {
        let st = self.st.borrow();
        let s = &st.settings;
        let list = |v: Vec<String>| if v.is_empty() { "-".into() } else { v.join(", ") };
        let yes = |b: bool| if b { "sí" } else { "no" };
        let mut out = format!("Lumbra {} · {} {}{}\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, if self.touch() { " · móvil" } else { "" });
        out += &format!("Idioma: {} · audio: {} · subtítulos: {}\n", s.language, s.audio.map_or("-", |l| l.label()), s.subtitles.map_or("-", |l| l.label()));
        out += &format!("Fuente automática: {} · solo caché: {} · máximo: {} · reproductor externo: {}\n", yes(s.auto_source), yes(s.sources.only_cached), Self::resolution_name(s.sources.max_resolution), yes(!s.external_player.is_empty()));
        // El nombre lo pone quien hizo el addon, o quien lo usa.
        out += &format!("Addons: {}\n", list(st.addons.iter().map(|a| redact(&a.manifest.name) + if a.enabled { "" } else { " (apagado)" }).collect()));
        out += &format!("Plugins: {}\n", list(st.plugins.iter().map(|p| redact(&p.manifest.name)).collect()));
        out += &format!("Servicios con clave: {}\n", list(crate::sources::configured().into_iter().map(|(s, _)| s.name().to_string()).collect()));
        for k in ["hwdec-current", "video-codec", "current-vo"] { if let Some(v) = self.player.get(k).filter(|v| !v.is_empty()) { out += &format!("{k}: {}\n", redact(&v)) } }
        if let Ok(c) = std::fs::read_to_string(data_dir().join(CRASH)) { out += &format!("\nÚltimo cierre inesperado:\n{}\n", c.trim()) }
        out += "\nÚltimos fallos:\n";
        let lines = LINES.lock().unwrap_or_else(|e| e.into_inner());
        if lines.is_empty() { out += "ninguno\n" }
        for (at, l) in lines.iter().rev() { out += &format!("hace {} min  {}\n", at.elapsed().as_secs() / 60, redact(l)) }
        out
    }
    pub fn show_report(&self) {
        let mut text = self.report();
        // Por si una clave guardada tuviera una forma que no parece una clave.
        for n in crate::account::shared_keys() { if let Some(k) = settings::secret(n).filter(|k| k.len() > 3) { text = text.replace(&k, "[oculto]") } }
        let g = self.ui.global::<Report>();
        g.set_text(text.into());
        g.set_open(true);
    }
}

#[cfg(test)]
mod tests {
    use super::redact;
    #[test]
    fn nothing_private_gets_out() {
        let out = redact("fuentes: https://torrentio.example/torbox=abcd1234/manifest.json falla\nC:\\Users\\Ana Pérez\\AppData\\x y /data/data/app.lumbra/files\n192.168.1.20:47610 ana@correo.es clave=9f8e7d6c5b4a39281706 (https://a.b/language=spanish,latino|torbox=efgh5678|x) mi.servidor.org:8080 \"tls: api.torbox.app\" fe80::1");
        for bad in ["torrentio", "abcd1234", "efgh5678", "Ana", "Pérez", "lumbra", "192.168", "correo.es", "9f8e", "servidor.org", "torbox", "fe80"] { assert!(!out.contains(bad), "{bad} en {out}"); }
        // Lo que sirve para arreglarlo se queda.
        assert_eq!(redact("fuentes: el servidor respondió 503"), "fuentes: el servidor respondió 503");
        assert_eq!(redact("C:\\x\\apps\\desktop\\src\\sources.rs:286 already borrowed"), "sources.rs:286 already borrowed");
    }
}
