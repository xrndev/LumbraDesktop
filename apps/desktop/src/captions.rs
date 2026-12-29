//! Subtítulos: el segundo a la vez, el ajuste automático al audio y la traducción.
use crate::app::{App, data_dir};
use crate::playback::extract;
use crate::*;
use lumbra_core::lang::Lang;
use lumbra_core::subs::{self, Cue, Heard};
use lumbra_core::{Error, http, translate};
use sha2::{Digest, Sha256};
use slint::ComponentHandle;
use std::rc::Rc;

/// Lo ajustado para un fichero de subtítulos: cuál, velocidad y segundos.
pub type Fine = (String, f64, f64);
/// Partes de la película que se escuchan: primero dos y, si no está claro, otras dos.
const PARTS: [[f64; 2]; 2] = [[0.22, 0.6], [0.4, 0.8]];

fn folder() -> std::path::PathBuf { data_dir().join("traducidos") }
async fn read(client: &reqwest::Client, from: &str) -> Result<Vec<Cue>, Error> {
    let b = if from.starts_with("http") { http::read_limited(client.get(from).send().await?.error_for_status()?, 8 << 20).await? } else { tokio::fs::read(from).await.map_err(|e| Error::Storage(e.to_string()))? };
    let v = subs::parse(&b);
    if v.is_empty() { Err(Error::Data("subtítulos ilegibles".into())) } else { Ok(v) }
}
/// Con un código que después no deja dudas de la variante.
fn code(l: Lang) -> String { match l { Lang::Castellano => "spn".into(), Lang::Latino => "spl".into(), l => translate::target(l).unwrap_or("und").to_lowercase() } }

impl App {
    // ---- Dos a la vez ----
    pub fn choose_second(&self) {
        let wanted = self.st.borrow().settings.subtitles2;
        let tracks = self.tracks();
        let now = tracks.iter().find(|t| t.kind == "sub" && t.second);
        let Some(l) = wanted else { if now.is_some() { let _ = self.player.set("secondary-sid", "no"); } return };
        if now.is_some_and(|t| t.lang == Some(l)) { return }
        // La misma pista no se puede ver dos veces.
        if let Some(t) = tracks.iter().find(|t| t.kind == "sub" && !t.selected && t.lang == Some(l) && !t.forced()) { let _ = self.player.set("secondary-sid", &t.id); return }
        if let Some(s) = self.take_external(|e| e == l) { let _ = self.player.command_async(&["sub-add", &s.1.url, "auto", "OpenSubtitles", &s.1.lang]); }
    }

    // ---- Ajuste al audio ----
    /// Fichero de los subtítulos que se están viendo, si no van dentro del vídeo.
    pub fn sub_file(&self) -> Option<String> { self.tracks().into_iter().find(|t| t.kind == "sub" && t.selected).map(|t| t.file).filter(|f| !f.is_empty()) }
    pub fn sync_subtitles(self: &Rc<Self>) {
        let t = self.ui.global::<Str>();
        let Some(file) = self.sub_file() else { self.say(t.get_sync_need()); return };
        let Some(aid) = self.tracks().iter().find(|t| t.kind == "audio" && t.selected).map(|t| t.id.clone()) else { return };
        let Some((url, headers, duration)) = self.st.borrow().playing.as_ref().map(|p| p.sound()).filter(|p| p.2 > 0.0) else { return };
        if self.syncing.replace(true) { return }
        self.say(t.get_sub_syncing());
        let (http, from) = (self.http.clone(), file.clone());
        self.task(async move {
            let cues = read(&http, &from).await?;
            let dir = std::env::temp_dir().join(format!("lumbra-ajuste-{}", std::process::id()));
            tokio::fs::create_dir_all(&dir).await.map_err(|e| Error::Storage(e.to_string()))?;
            let r = async {
                let mut heard = Vec::new();
                for (n, round) in PARTS.iter().enumerate() {
                    let work = round.iter().enumerate().map(|(i, part)| {
                        let (wav, url, headers, aid, start) = (dir.join(format!("{n}-{i}.wav")), url.clone(), headers.clone(), aid.clone(), (duration * part - 40.0).max(0.0).floor());
                        tokio::task::spawn_blocking(move || {
                            extract(&url, &headers, &aid, start, &wav)?;
                            let b = std::fs::read(&wav).map_err(|e| Error::Storage(e.to_string()))?;
                            Ok::<_, Error>(Heard { from: start, voice: subs::voice(&b).ok_or(Error::Data("sin sonido".into()))? })
                        })
                    });
                    for h in futures_util::future::join_all(work).await { heard.push(h.map_err(|e| Error::Data(e.to_string()))??) }
                    if let Some(r) = subs::align(&cues, &heard) { return Ok(Some(r)) }
                }
                Ok::<_, Error>(None)
            }.await;
            let _ = tokio::fs::remove_dir_all(&dir).await;
            r
        }, move |a, r| {
            a.syncing.set(false);
            let t = a.ui.global::<Str>();
            match r {
                Ok(Some((speed, shift))) => {
                    a.remember(|c| c.fine = Some((file, speed, shift)));
                    a.apply_fine();
                    a.say(format!("{}: {shift:+.1} s", t.get_synced()).into());
                    a.show_tweaks();
                }
                Ok(None) => a.say(t.get_sync_failed()),
                Err(e) => { note!("ajuste de subtítulos: {e}"); a.say(t.get_sync_failed()) }
            }
        });
    }
    /// Pone el ajuste guardado si es para estos subtítulos y, al pasar a otros, lo quita.
    pub fn apply_fine(&self) {
        let file = self.sub_file();
        let mine = self.choice().fine.filter(|f| Some(&f.0) == file.as_ref());
        let on = self.fine_on.replace(mine.clone());
        if on == mine { return }
        let (speed, delay) = mine.map_or_else(|| (1.0, self.own_delay()), |f| (f.1, f.2));
        let _ = self.player.set("sub-speed", &speed.to_string());
        let _ = self.player.set("sub-delay", &delay.to_string());
    }

    // ---- Traducción ----
    fn own_language(&self) -> Option<Lang> { let s = &self.st.borrow().settings; s.subtitles.or_else(|| settings::native(&s.language)) }
    /// Idioma al que se puede traducir lo que se ve; nada sin clave o si ya los hay.
    pub fn can_translate(&self) -> Option<Lang> {
        let l = self.own_language().filter(|l| translate::target(*l).is_some())?;
        let st = self.st.borrow();
        let p = st.playing.as_ref()?;
        (p.externals().any(|e| e.0 != l) && settings::secret("deepl").is_some()).then_some(l)
    }
    pub fn translate_subtitles(self: &Rc<Self>) {
        let t = self.ui.global::<Str>();
        let (Some(to), Some(key)) = (self.can_translate(), settings::secret("deepl")) else { return };
        let Some((from, video)) = self.st.borrow().playing.as_ref().and_then(|p| {
            // Del inglés suele haber buenos subtítulos de todo.
            let all: Vec<_> = p.externals().filter(|e| e.0 != to).collect();
            Some((all.iter().find(|e| e.0 == Lang::English).or(all.first())?.1.url.clone(), p.wanted.video().to_string()))
        }) else { return };
        if self.syncing.replace(true) { return }
        self.say(t.get_translating());
        let http = self.http.clone();
        let name: String = Sha256::digest(format!("{to:?} {from}")).iter().take(16).map(|b| format!("{b:02x}")).collect();
        self.task(async move {
            let io = |e: std::io::Error| Error::Storage(e.to_string());
            let path = folder().join(format!("{name}.srt"));
            if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
                let done = translate::cues(&http, &key, &read(&http, &from).await?, to).await?;
                tokio::fs::create_dir_all(folder()).await.map_err(io)?;
                tidy().await;
                tokio::fs::write(&path, subs::to_srt(&done)).await.map_err(io)?;
            }
            Ok::<_, Error>(path.to_string_lossy().into_owned())
        }, move |a, r| {
            a.syncing.set(false);
            let t = a.ui.global::<Str>();
            match r {
                Ok(path) => {
                    if a.st.borrow().playing.as_ref().is_none_or(|p| p.wanted.video() != video) { return }
                    a.stop_choosing();
                    let _ = a.player.command_async(&["sub-add", &path, "select", "DeepL", &code(to)]);
                }
                Err(Error::Unauthorized) => a.say(t.get_key_bad()),
                Err(Error::Service(s)) if s == "cuota" => a.say(t.get_translate_quota()),
                Err(e) => { note!("traducción: {e}"); a.say(t.get_translate_failed()) }
            }
        });
    }
}
/// Las traducciones de hace más de tres meses se pueden volver a pedir.
async fn tidy() {
    let Ok(mut d) = tokio::fs::read_dir(folder()).await else { return };
    while let Ok(Some(f)) = d.next_entry().await {
        let old = f.metadata().await.ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 90 * 86_400);
        if old { let _ = tokio::fs::remove_file(f.path()).await; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translated_tracks_are_recognised() {
        for l in [Lang::Castellano, Lang::Latino, Lang::Brazilian, Lang::French, Lang::Japanese] { assert_eq!(lumbra_core::lang::track(&code(l), "DeepL"), Some(l)) }
    }
}
