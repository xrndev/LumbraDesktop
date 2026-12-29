//! Traer la biblioteca y lo visto desde Stremio, IMDb o Letterboxd.
use crate::addon::Manifest;
use crate::{Error, Result, http, time};
use serde_json::{Value, json};
use std::io::Read;

/// Algo guardado o visto en otro sitio.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// De IMDb; vacío si solo se sabe el título y hay que buscarlo.
    pub id: String, pub series: bool, pub name: String, pub year: String,
    /// Estaba en la lista de pendientes.
    pub saved: bool,
    /// Lo ha visto entero, y cuándo (0 si no se sabe).
    pub seen: bool, pub at: i64,
    /// Lo dejó a medias: vídeo, segundo y duración.
    pub partial: Option<(String, f64, f64)>,
    /// Nota que le puso, de 0 a 10.
    pub score: Option<f64>,
}
impl Entry {
    /// Con una nota clara se sabe si le gustó.
    pub fn liked(&self) -> Option<bool> { self.score.and_then(|s| if s >= 7.0 { Some(true) } else if s > 0.0 && s <= 4.0 { Some(false) } else { None }) }
}

// ---- Stremio ----
const STREMIO: &str = "https://api.strem.io";
/// La contraseña solo se usa para pedir el permiso, que se cierra al acabar; no se guarda nada.
pub async fn stremio(client: &reqwest::Client, email: &str, password: &str) -> Result<(Vec<Entry>, Vec<(String, Manifest)>)> { stremio_at(client, STREMIO, email, password).await }
async fn stremio_at(client: &reqwest::Client, base: &str, email: &str, password: &str) -> Result<(Vec<Entry>, Vec<(String, Manifest)>)> {
    let ask = |what: &str, body: Value| { let r = client.post(format!("{base}/api/{what}")).json(&body); async move { Ok::<Value, Error>(serde_json::from_slice(&http::read_limited(r.send().await?.error_for_status()?, 32 << 20).await?)?) } };
    let v = ask("login", json!({ "type": "Login", "email": email.trim(), "password": password })).await?;
    let key = v["result"]["authKey"].as_str().ok_or(Error::Unauthorized)?.to_string();
    let all = futures_util::future::join(ask("datastoreGet", json!({ "authKey": key, "collection": "libraryItem", "all": true, "ids": [] })), ask("addonCollectionGet", json!({ "authKey": key, "update": true }))).await;
    let _ = ask("logout", json!({ "type": "Logout", "authKey": key })).await;
    let (items, addons) = (all.0?, all.1?);
    let entries = items["result"].as_array().into_iter().flatten().filter_map(stremio_item).collect();
    let addons = addons["result"]["addons"].as_array().into_iter().flatten().filter_map(|a| {
        // Los que atiende la propia aplicación de Stremio no valen fuera de ella.
        let url = crate::addon::normalize_url(a["transportUrl"].as_str()?).ok().filter(|u| u.starts_with("https://"))?;
        Some((url, serde_json::from_value(a["manifest"].clone()).ok()?))
    }).collect();
    Ok((entries, addons))
}
fn stremio_item(v: &Value) -> Option<Entry> {
    let id = v["_id"].as_str().filter(|i| i.starts_with("tt"))?;
    let (s, series) = (&v["state"], v["type"] == "series");
    let n = |k: &str| s[k].as_f64().unwrap_or(0.0);
    let saved = v["removed"] != true && v["temp"] != true;
    let seen = !series && (n("timesWatched") > 0.0 || n("flaggedWatched") > 0.0);
    let video = s["video_id"].as_str().filter(|x| !x.is_empty()).unwrap_or(id);
    let partial = (!seen && n("duration") > 0.0 && n("timeOffset") > 30_000.0 && (!series || video.starts_with(&format!("{id}:")))).then(|| (video.to_string(), n("timeOffset") / 1000.0, n("duration") / 1000.0));
    if !saved && !seen && partial.is_none() { return None }
    let year: String = v["year"].as_str().unwrap_or("").chars().take(4).collect();
    Some(Entry { id: id.into(), series, name: v["name"].as_str().unwrap_or("").into(), year, saved, seen, at: s["lastWatched"].as_str().and_then(time::parse).unwrap_or(0), partial, score: None })
}

// ---- Ficheros ----
/// El CSV de IMDb, o el CSV o ZIP de Letterboxd. Vacío si no es ninguno.
pub fn file(name: &str, bytes: &[u8]) -> Vec<Entry> {
    if bytes.starts_with(b"PK") {
        let mut out: Vec<Entry> = Vec::new();
        // Solo los de arriba: dentro hay carpetas con listas y lo borrado.
        for n in ["ratings.csv", "watched.csv", "watchlist.csv"] { if let Some(b) = unzip(bytes, n) { merge(&mut out, table(n, &String::from_utf8_lossy(&b))) } }
        return out;
    }
    table(name, &String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| bytes.iter().map(|b| *b as char).collect()))
}
/// La misma obra puede venir en varias tablas.
fn merge(all: &mut Vec<Entry>, more: Vec<Entry>) {
    let mut at: std::collections::HashMap<(String, String, String), usize> = all.iter().enumerate().map(|(i, e)| ((e.id.clone(), e.name.clone(), e.year.clone()), i)).collect();
    for e in more {
        match at.get(&(e.id.clone(), e.name.clone(), e.year.clone())) {
            Some(i) => { let o = &mut all[*i]; o.seen |= e.seen; o.saved |= e.saved; o.score = o.score.or(e.score); o.at = o.at.max(e.at) }
            None => { at.insert((e.id.clone(), e.name.clone(), e.year.clone()), all.len()); all.push(e) }
        }
    }
}
fn table(file: &str, text: &str) -> Vec<Entry> {
    let mut rows = csv(text.trim_start_matches('\u{feff}')).into_iter();
    let Some(head) = rows.next() else { return vec![] };
    let col = |n: &str| head.iter().position(|h| h.trim().eq_ignore_ascii_case(n));
    let waiting = file.to_lowercase().contains("watchlist");
    let mut out = Vec::new();
    if let (Some(id), Some(name)) = (col("Const"), col("Title")) {
        let (kind, year, score, rated) = (col("Title Type"), col("Year"), col("Your Rating"), col("Date Rated"));
        for r in rows {
            let g = |c: Option<usize>| c.and_then(|c| r.get(c)).map_or("", |s| s.trim());
            let what = g(kind).to_lowercase();
            if !g(Some(id)).starts_with("tt") || what.contains("episode") || what.contains("game") { continue }
            let score = g(score).parse().ok().filter(|s| *s > 0.0);
            let series = what.contains("series");
            // Puntuar una serie no quiere decir haberla visto entera.
            out.push(Entry { id: g(Some(id)).into(), series, name: g(Some(name)).into(), year: g(year).into(), saved: score.is_none() || series, seen: score.is_some() && !series, at: time::parse(g(rated)).unwrap_or(0), partial: None, score });
        }
    } else if let (Some(name), Some(year), Some(_)) = (col("Name"), col("Year"), col("Letterboxd URI")) {
        let (date, score) = (col("Date"), col("Rating"));
        for r in rows {
            let g = |c: Option<usize>| c.and_then(|c| r.get(c)).map_or("", |s| s.trim());
            if g(Some(name)).is_empty() { continue }
            // Allí las notas van de media a cinco estrellas.
            out.push(Entry { name: g(Some(name)).into(), year: g(Some(year)).into(), saved: waiting, seen: !waiting, at: time::parse(g(date)).unwrap_or(0), score: g(score).parse::<f64>().ok().map(|s| s * 2.0), ..Default::default() });
        }
    }
    out
}
/// Filas de un CSV con comillas y saltos de línea dentro de ellas.
fn csv(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => { cell.push('"'); it.next(); }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => { row.push(std::mem::take(&mut cell)); rows.push(std::mem::take(&mut row)) }
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() { row.push(cell); rows.push(row) }
    rows
}
/// Un fichero de un ZIP, por su nombre completo. Hasta 32 MB.
fn unzip(b: &[u8], wanted: &str) -> Option<Vec<u8>> {
    const LIMIT: u64 = 32 << 20;
    let two = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize);
    let four = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize);
    let end = b.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let mut at = four(end + 16)?;
    for _ in 0..two(end + 10)? {
        if b.get(at..at + 4)? != b"PK\x01\x02" { return None }
        let (method, size, name, extra, note, from) = (two(at + 10)?, four(at + 20)?, two(at + 28)?, two(at + 30)?, two(at + 32)?, four(at + 42)?);
        if b.get(at + 46..at + 46 + name)? == wanted.as_bytes() {
            let start = from + 30 + two(from + 26)? + two(from + 28)?;
            let data = b.get(start..start.checked_add(size)?)?;
            let mut out = Vec::new();
            match method { 0 => out = data.to_vec(), 8 => { flate2::read::DeflateDecoder::new(data).take(LIMIT).read_to_end(&mut out).ok()?; } _ => return None }
            return Some(out);
        }
        at += 46 + name + extra + note;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn imdb() {
        let rated = "Const,Your Rating,Date Rated,Title,Original Title,URL,Title Type,IMDb Rating,Runtime (mins),Year\ntt1,9,2024-05-01,\"Uno, dos\",Uno,https://x,Movie,8.1,120,1999\ntt2,3,2024-05-02,Serie,Serie,https://x,TV Series,7,40,2010\ntt3,8,2024-05-02,Ep,Ep,https://x,TV Episode,7,40,2010\n";
        let v = file("ratings.csv", rated.as_bytes());
        assert_eq!(v.iter().map(|e| (e.id.as_str(), e.name.as_str(), e.seen, e.saved, e.liked())).collect::<Vec<_>>(), [("tt1", "Uno, dos", true, false, Some(true)), ("tt2", "Serie", false, true, Some(false))]);
        assert_eq!(v[0].at, time::parse("2024-05-01").unwrap());
        let list = "Position,Const,Created,Modified,Description,Title,Original Title,URL,Title Type,IMDb Rating,Runtime (mins),Year,Genres,Num Votes,Release Date,Directors,Your Rating,Date Rated\n1,tt9,2024-01-01,2024-01-01,,Nueve,Nueve,https://x,Movie,7,100,2001,Drama,10,2001-01-01,Alguien,,\n";
        assert!(file("x.csv", list.as_bytes())[0].saved);
        assert!(file("x.csv", b"a,b\n1,2\n").is_empty());
    }
    fn zip(files: &[(&str, &str)]) -> Vec<u8> {
        let (mut out, mut dir) = (Vec::new(), Vec::new());
        for (n, t) in files {
            let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(t.as_bytes()).unwrap();
            let (d, at) = (e.finish().unwrap(), out.len() as u32);
            let tail = [(d.len() as u32).to_le_bytes(), (t.len() as u32).to_le_bytes()].concat();
            out.extend([b"PK\x03\x04\x14\0\0\0\x08\0\0\0\0\0\0\0\0\0".as_slice(), &tail, &(n.len() as u16).to_le_bytes(), &[0, 0], n.as_bytes(), &d].concat());
            dir.extend([b"PK\x01\x02\x14\0\x14\0\0\0\x08\0\0\0\0\0\0\0\0\0".as_slice(), &tail, &(n.len() as u16).to_le_bytes(), &[0; 12], &at.to_le_bytes(), n.as_bytes()].concat());
        }
        let n = (files.len() as u16).to_le_bytes();
        let at = (out.len() as u32).to_le_bytes();
        let size = (dir.len() as u32).to_le_bytes();
        [out, dir, b"PK\x05\x06\0\0\0\0".to_vec(), n.to_vec(), n.to_vec(), size.to_vec(), at.to_vec(), vec![0, 0]].concat()
    }
    #[test]
    fn letterboxd() {
        let head = "Date,Name,Year,Letterboxd URI";
        let z = zip(&[("watched.csv", &format!("{head}\n2024-01-02,Uno,1999,https://boxd.it/a\n2024-01-03,Dos,2000,https://boxd.it/b\n")), ("ratings.csv", &format!("{head},Rating\n2024-01-02,Uno,1999,https://boxd.it/a,4.5\n")),
            ("watchlist.csv", &format!("{head}\n2024-01-04,\"Tres \"\"3\"\"\",2001,https://boxd.it/c\n")), ("deleted/watched.csv", &format!("{head}\n2024-01-02,Borrada,1999,https://boxd.it/z\n"))]);
        let v = file("letterboxd.zip", &z);
        assert_eq!(v.iter().map(|e| (e.name.as_str(), e.seen, e.saved, e.score)).collect::<Vec<_>>(), [("Uno", true, false, Some(9.0)), ("Dos", true, false, None), ("Tres \"3\"", false, true, None)]);
        assert!(file("x.zip", &z[..40]).is_empty());
    }
    #[tokio::test]
    async fn from_stremio() {
        let (base, log) = http::mock::serve(|path, body| (200, match path {
            p if p.contains("login") => if body.contains("bien") { r#"{"result":{"authKey":"K"}}"# } else { r#"{"error":{"code":2}}"# },
            p if p.contains("datastoreGet") => r#"{"result":[{"_id":"tt1","name":"Peli","type":"movie","state":{"timesWatched":1,"lastWatched":"2024-05-01T10:00:00.000Z"}},{"_id":"tt2","name":"Serie","type":"series","temp":true,"state":{"video_id":"tt2:1:3","timeOffset":600000,"duration":2400000}},{"_id":"tt3","name":"Vieja","type":"movie","removed":true,"state":{}},{"_id":"yt:1","name":"Canal","type":"channel"}]}"#,
            p if p.contains("addonCollectionGet") => r#"{"result":{"addons":[{"transportUrl":"https://a.org/manifest.json","manifest":{"id":"a","name":"A","version":"1.0.0"}},{"transportUrl":"http://127.0.0.1:11470/x/manifest.json","manifest":{"id":"b","name":"B","version":"1.0.0"}}]}}"#,
            _ => "{}",
        }.into())).await;
        let c = http::client().unwrap();
        let (e, a) = stremio_at(&c, &base, "x@example.org", "bien").await.unwrap();
        assert_eq!(e.iter().map(|e| (e.id.as_str(), e.saved, e.seen, e.partial.clone())).collect::<Vec<_>>(), [("tt1", true, true, None), ("tt2", false, false, Some(("tt2:1:3".into(), 600.0, 2400.0)))]);
        assert_eq!(a.len(), 1);
        assert!(log.lock().unwrap().iter().any(|l| l.contains("logout")));
        assert!(matches!(stremio_at(&c, &base, "x@example.org", "mal").await, Err(Error::Unauthorized)));
    }
}
