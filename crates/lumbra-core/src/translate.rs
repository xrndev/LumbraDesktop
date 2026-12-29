//! Traducir subtítulos con DeepL y la clave del usuario.
use crate::lang::Lang;
use crate::subs::Cue;
use crate::{Error, Result, http};
use futures_util::{StreamExt, TryStreamExt, stream};
use serde_json::{Value, json};
use std::time::Duration;

/// Textos que admite cada petición.
const BATCH: usize = 50;

/// Código de destino; nada si no traduce a ese idioma.
pub fn target(l: Lang) -> Option<&'static str> {
    Some(match l {
        Lang::Castellano => "ES", Lang::Latino => "ES-419", Lang::EspanolSinConfirmar => return None,
        Lang::English => "EN-US", Lang::Brazilian => "PT-BR", Lang::Portuguese => "PT-PT", Lang::Chinese => "ZH-HANS", Lang::Norwegian => "NB",
        l => CODES.iter().find(|c| Lang::from_iso(&c.to_lowercase()) == Some(l))?,
    })
}
const CODES: [&str; 26] = ["AR", "BG", "CS", "DA", "DE", "EL", "ET", "FI", "FR", "HE", "HU", "ID", "IT", "JA", "KO", "LT", "LV", "NL", "PL", "RO", "RU", "SK", "SL", "SV", "TR", "UK"];

/// Las claves gratuitas acaban en ":fx" y tienen su propia dirección.
fn base(key: &str) -> &'static str { if key.ends_with(":fx") { "https://api-free.deepl.com" } else { "https://api.deepl.com" } }

pub async fn cues(client: &reqwest::Client, key: &str, list: &[Cue], to: Lang) -> Result<Vec<Cue>> { cues_at(client, base(key), key, list, to).await }
async fn cues_at(client: &reqwest::Client, base: &str, key: &str, list: &[Cue], to: Lang) -> Result<Vec<Cue>> {
    let to = target(to).ok_or(Error::Service("idioma".into()))?;
    let parts: Vec<Vec<Cue>> = list.chunks(BATCH).map(<[Cue]>::to_vec).collect();
    let done: Vec<Vec<Cue>> = stream::iter(parts.into_iter().map(|part| async move {
        // Una frase partida en dos líneas se traduce entera.
        let text: Vec<String> = part.iter().map(|c| c.text.replace('\n', " ")).collect();
        let body = json!({ "text": text, "target_lang": to, "split_sentences": "nonewlines", "context": text.join(" ") });
        let mut wait = 1;
        let v: Value = loop {
            let r = client.post(format!("{base}/v2/translate")).header("Authorization", format!("DeepL-Auth-Key {key}")).json(&body).send().await?;
            match r.status().as_u16() {
                200 => break serde_json::from_slice(&http::read_limited(r, 2 << 20).await?)?,
                401 | 403 => return Err(Error::Unauthorized),
                // Se ha gastado lo del mes.
                456 => return Err(Error::Service("cuota".into())),
                429 | 503 if wait < 16 => { tokio::time::sleep(Duration::from_secs(wait)).await; wait *= 2 }
                s => return Err(Error::Status(s)),
            }
        };
        let texts = v["translations"].as_array().filter(|t| t.len() == part.len()).ok_or(Error::Data("traducción incompleta".into()))?;
        Ok(part.into_iter().zip(texts).map(|(c, t)| Cue { text: fold(t["text"].as_str().unwrap_or(&c.text)), ..c }).collect())
    })).buffered(4).try_collect().await?;
    Ok(done.concat())
}
/// Dos líneas parecidas si no cabe en una.
fn fold(s: &str) -> String {
    let n = s.chars().count();
    if n <= 42 { return s.into() }
    let cut = s.char_indices().enumerate().filter(|(_, (_, c))| *c == ' ').min_by_key(|(i, _)| i.abs_diff(n / 2)).map(|(_, (b, _))| b);
    cut.map_or(s.into(), |b| format!("{}\n{}", &s[..b], &s[b + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cue(i: usize) -> Cue { Cue { start: i as f64, end: i as f64 + 0.5, text: format!("line {i}\nend") } }
    #[tokio::test]
    async fn keeps_order_and_times() {
        let (base, log) = http::mock::serve(|_, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            (200, json!({ "translations": v["text"].as_array().unwrap().iter().map(|t| json!({ "text": format!("ES {}", t.as_str().unwrap()) })).collect::<Vec<_>>() }).to_string())
        }).await;
        let c = http::client().unwrap();
        let list: Vec<Cue> = (0..120).map(cue).collect();
        let v = cues_at(&c, &base, "k", &list, Lang::Castellano).await.unwrap();
        assert_eq!((v.len(), v[119].start, v[119].text.as_str()), (120, 119.0, "ES line 119 end"));
        assert_eq!(log.lock().unwrap().len(), 3);
    }
    #[tokio::test]
    async fn says_why() {
        let (base, _) = http::mock::serve(|_, _| (456, "{}".into())).await;
        assert!(matches!(cues_at(&http::client().unwrap(), &base, "k", &[cue(1)], Lang::French).await, Err(Error::Service(s)) if s == "cuota"));
        assert_eq!((target(Lang::Latino), target(Lang::Japanese), target(Lang::EspanolSinConfirmar)), (Some("ES-419"), Some("JA"), None));
        assert_eq!(fold("Una frase bastante larga que no cabe en una sola línea"), "Una frase bastante larga que\nno cabe en una sola línea");
    }
}
