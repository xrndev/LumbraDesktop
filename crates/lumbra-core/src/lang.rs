//! Idiomas de una fuente a partir de su nombre. Castellano y latino son idiomas distintos.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Lang {
    /// Español de España.
    Castellano,
    /// Español de Latinoamérica.
    Latino,
    /// Pone "Spanish" sin aclarar la variante.
    EspanolSinConfirmar,
    English,
    Portuguese,
    Brazilian,
    French,
    Italian,
    German,
    Japanese,
    Korean,
    Chinese,
    Russian,
    Hindi,
    /// "Multi" o "Dual" sin más detalle.
    Multi,
}

impl Lang {
    pub fn label(self) -> &'static str {
        use Lang::*;
        match self {
            Castellano => "ES",
            Latino => "LAT",
            EspanolSinConfirmar => "ES?",
            English => "EN",
            Portuguese => "PT",
            Brazilian => "PT-BR",
            French => "FR",
            Italian => "IT",
            German => "DE",
            Japanese => "JA",
            Korean => "KO",
            Chinese => "ZH",
            Russian => "RU",
            Hindi => "HI",
            Multi => "MULTI",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Languages {
    pub audio: Vec<Lang>,
    pub subtitles: Vec<Lang>,
}

/// Minúsculas y sin tildes.
pub fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        c => c,
    }
}

struct Token {
    text: String,
    /// Tal como estaba escrito: "SPANiSH" es la forma de la scene para el castellano.
    raw: String,
    upper: bool,
    /// Empieza una sección nueva: salto de línea, corchete, coma o barra.
    breaks: bool,
}

fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let (mut word, mut raw, mut upper, mut breaks) = (String::new(), String::new(), true, true);
    for ch in text.chars().chain([' ']) {
        if ch.is_alphanumeric() {
            upper &= !ch.is_lowercase();
            word.push(fold(ch));
            raw.push(ch);
            continue;
        }
        if !word.is_empty() {
            out.push(Token { text: std::mem::take(&mut word), raw: std::mem::take(&mut raw), upper, breaks });
            (upper, breaks) = (true, false);
        }
        breaks |= matches!(ch, '\n' | '[' | ']' | '(' | ')' | ',' | '|' | '/' | '+' | ';');
    }
    out
}

/// Países de las banderas emoji del texto, por ejemplo `ES` o `MX`.
fn flags(text: &str) -> Vec<[u8; 2]> {
    let letters: Vec<Option<u8>> = text
        .chars()
        .map(|c| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c).then(|| b'A' + (c as u32 - 0x1F1E6) as u8))
        .collect();
    let (mut out, mut i) = (Vec::new(), 0);
    while i + 1 < letters.len() {
        if let (Some(a), Some(b)) = (letters[i], letters[i + 1]) {
            out.push([a, b]);
            i += 1;
        }
        i += 1;
    }
    out
}

const LATAM: [&str; 18] = [
    "mx", "ar", "co", "cl", "pe", "ve", "uy", "ec", "bo", "py", "cr", "pa", "do", "gt", "hn", "ni", "sv", "cu",
];

fn from_flag(code: [u8; 2]) -> Option<Lang> {
    let lower = code.map(|b| b.to_ascii_lowercase());
    let code = std::str::from_utf8(&lower).ok()?;
    Some(match code {
        // Los addons ponen esta bandera a cualquier "Spanish", también al latino.
        "es" => Lang::EspanolSinConfirmar,
        c if LATAM.contains(&c) => Lang::Latino,
        "gb" | "us" => Lang::English,
        "pt" => Lang::Portuguese,
        "br" => Lang::Brazilian,
        "fr" => Lang::French,
        "it" => Lang::Italian,
        "de" => Lang::German,
        "jp" => Lang::Japanese,
        "kr" => Lang::Korean,
        "cn" | "tw" => Lang::Chinese,
        "ru" => Lang::Russian,
        "in" => Lang::Hindi,
        _ => return None,
    })
}

/// Idioma del token `i` y cuántos tokens ocupa.
fn from_tokens(t: &[Token], i: usize) -> Option<(Lang, usize)> {
    let word = t[i].text.as_str();
    let next = t.get(i + 1).map_or("", |n| n.text.as_str());
    let one = |l| Some((l, 1));
    match word {
        "es" | "spa" | "esp" | "spanish" | "espanol" => match next {
            "es" | "spain" | "espana" | "castellano" | "castilian" | "european" | "europeo" => Some((Lang::Castellano, 2)),
            "419" | "la" | "latam" | "latino" | "latin" | "lat" | "latinoamericano" | "latinoamerica" => Some((Lang::Latino, 2)),
            n if LATAM.contains(&n) && (word == "es" || word == "spa") => Some((Lang::Latino, 2)),
            // "es" suelto es demasiado ambiguo en un nombre en minúsculas.
            _ if word == "es" && !t[i].upper => None,
            _ => one(Lang::EspanolSinConfirmar),
        },
        "castellano" | "castilian" | "espana" => one(Lang::Castellano),
        "european" | "castillan" if next == "spanish" => Some((Lang::Castellano, 2)),
        // "Cast" y "Lat" solo cuentan como etiqueta en mayúsculas.
        "cast" if t[i].upper => one(Lang::Castellano),
        "lat" if t[i].upper => one(Lang::Latino),
        "latino" | "latam" | "latinoamericano" | "latinoamerica" => one(Lang::Latino),
        "latin" if matches!(next, "spanish" | "american" | "america" | "espanol") => Some((Lang::Latino, 2)),
        "english" | "eng" | "ingles" => one(Lang::English),
        "en" if t[i].upper => one(Lang::English),
        "pt" | "por" | "portuguese" if next == "br" => Some((Lang::Brazilian, 2)),
        "ptbr" | "dublado" | "brazilian" => one(Lang::Brazilian),
        "portuguese" | "portugues" => one(Lang::Portuguese),
        "french" | "francais" | "vff" | "vfq" | "truefrench" | "vf2" => one(Lang::French),
        "italian" | "ita" | "italiano" => one(Lang::Italian),
        "german" | "deutsch" | "ger" => one(Lang::German),
        "japanese" | "jpn" => one(Lang::Japanese),
        "korean" | "kor" => one(Lang::Korean),
        "chinese" | "mandarin" => one(Lang::Chinese),
        "russian" | "rus" => one(Lang::Russian),
        "hindi" => one(Lang::Hindi),
        "multi" | "dual" if !next.starts_with("sub") => one(Lang::Multi),
        _ => None,
    }
}

/// Analiza el nombre de una fuente. `title` es el título de la obra: se descarta para que
/// "The Spanish Prisoner" o "Latino" no cuenten como idioma.
pub fn detect(text: &str, title: &str) -> Languages {
    let mut t = tokens(text);
    let name: Vec<String> = tokens(title).into_iter().map(|t| t.text).collect();
    if !name.is_empty() {
        let mut i = 0;
        while i + name.len() <= t.len() {
            if t[i..].iter().zip(&name).all(|(a, b)| a.text == *b) {
                // Solo la primera aparición de cada línea: "Latino.2009.Latino" sí es latino.
                t.drain(i..i + name.len());
                while i < t.len() && !t[i].breaks {
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
    }

    let (mut audio, mut subs) = (Vec::new(), Vec::new());
    let (mut i, mut in_subs) = (0, false);
    while i < t.len() {
        in_subs &= !t[i].breaks;
        match t[i].text.as_str() {
            "vose" | "subesp" => subs.push(Lang::EspanolSinConfirmar),
            "sublat" => subs.push(Lang::Latino),
            "sub" | "subs" | "subtitles" | "subtitulado" | "subtitulos" | "subbed" => in_subs = true,
            "audio" | "dub" | "dubbed" | "audios" => in_subs = false,
            _ => {
                if let Some((lang, used)) = from_tokens(&t, i) {
                    // "Latino Subs": la etiqueta puede ir detrás del idioma.
                    let after = t.get(i + used).is_some_and(|n| !n.breaks && matches!(n.text.as_str(), "sub" | "subs" | "subtitles"))
                        // "ENG Subs Latino": "Subs" se refiere a lo que lleva detrás.
                        && !t.get(i + used + 1).is_some_and(|n| !n.breaks && from_tokens(&t, i + used + 1).is_some());
                    if in_subs || after { subs.push(lang) } else { audio.push(lang) }
                    i += used;
                    if after {
                        i += 1;
                    }
                    continue;
                }
            }
        }
        i += 1;
    }

    let flagged: Vec<Lang> = flags(text).into_iter().filter_map(from_flag).collect();
    // Las pistas del nombre aclaran un "Spanish" suelto, venga del texto o de la bandera.
    let clue = clue(&t);
    let clear = |l: Lang| if l == Lang::EspanolSinConfirmar { clue.unwrap_or(l) } else { l };
    let mut audio = tidy(audio.into_iter().map(clear).collect());
    // Con las dos banderas hay latino y otro español sin aclarar; con una sola, manda lo que diga el nombre.
    let named = audio.contains(&Lang::Castellano) || audio.contains(&Lang::Latino) && !flagged.contains(&Lang::Latino);
    for l in flagged {
        if !(named && l == Lang::EspanolSinConfirmar) { audio.push(clear(l)) }
    }
    audio.sort();
    audio.dedup();

    Languages { audio, subtitles: tidy(subs) }
}

/// Variante según quién publica y cómo lo escribe. Solo aclara un español ya detectado sin variante.
fn clue(t: &[Token]) -> Option<Lang> {
    t.iter().enumerate().find_map(|(i, w)| {
        let next = |n: usize| t.get(i + n).map_or("", |n| n.text.as_str());
        match w.text.as_str() {
            // Webs que solo publican en una variante.
            "mejortorrent" | "wolfmax4k" | "dontorrent" | "elitetorrent" | "divxtotal" | "grantorrent" | "atomixhq" | "newpct" | "pctnew" | "hdspain" => Some(Lang::Castellano),
            "cinecalidad" | "pelispanda" => Some(Lang::Latino),
            // Este grupo escribe "Castellano" cuando lo hay; su "Spanish" a secas es el latino.
            "ben" if next(1) == "the" && next(2) == "men" => Some(Lang::Latino),
            "btm" if w.upper => Some(Lang::Latino),
            // En la scene, "SPANiSH" es castellano; el latino va como "LATiN".
            "spanish" if w.raw == "SPANiSH" => Some(Lang::Castellano),
            // "[Bluray 1080p][Esp]", la forma de las webs españolas.
            "esp" if w.breaks && w.raw == "Esp" && t.get(i + 1).is_none_or(|n| n.breaks) => Some(Lang::Castellano),
            // Un doblaje catalán acompaña al castellano.
            "cat" | "catalan" if w.upper && ["spa", "esp", "cast"].contains(&next(1)) || w.text == "catalan" => Some(Lang::Castellano),
            _ => None,
        }
    })
}

/// Variante del español original de una obra según sus países, como los da Cinemeta: "Spain, France".
/// Con un país de habla inglesa el español puede ser un doblaje, así que no se deduce nada.
pub fn native_spanish(countries: &str) -> Option<Lang> {
    const LATIN: [&str; 17] = ["Mexico", "Argentina", "Colombia", "Chile", "Peru", "Venezuela", "Uruguay", "Ecuador", "Bolivia", "Paraguay", "Costa Rica", "Panama", "Dominican Republic", "Guatemala", "Honduras", "Cuba", "Puerto Rico"];
    let list: Vec<&str> = countries.split(',').map(str::trim).collect();
    if list.iter().any(|c| matches!(*c, "United States" | "USA" | "United Kingdom" | "UK" | "Canada" | "Australia" | "Ireland" | "New Zealand")) { return None }
    let first = *list.first()?;
    let (spain, latin) = (list.contains(&"Spain"), list.iter().any(|c| LATIN.contains(c)));
    if first == "Spain" && !latin { Some(Lang::Castellano) } else if LATIN.contains(&first) && !spain { Some(Lang::Latino) } else { None }
}

/// Variante de las pistas de audio que solo dicen "español", mirando el resto del archivo.
/// `audio` son los códigos y títulos de todas las pistas de audio; `name`, los idiomas del nombre de la fuente.
pub fn deduce_spanish(audio: &[(&str, &str)], name: &[Lang], countries: &str) -> Option<Lang> {
    if let Some(l) = native_spanish(countries) { return Some(l) }
    let tracks: Vec<Option<Lang>> = audio.iter().map(|(c, t)| track(c, t)).collect();
    let titles = audio.iter().map(|a| a.1).collect::<Vec<_>>().join("\n");
    // Si otra pista ya está marcada con una variante, la que no dice nada es la otra.
    match (tracks.contains(&Some(Lang::Castellano)), tracks.contains(&Some(Lang::Latino))) {
        (true, false) => return Some(Lang::Latino),
        (false, true) => return Some(Lang::Castellano),
        _ => {}
    }
    match (name.contains(&Lang::Castellano), name.contains(&Lang::Latino)) {
        (true, false) => return Some(Lang::Castellano),
        (false, true) => return Some(Lang::Latino),
        _ => {}
    }
    if let Some(l) = clue(&tokens(&titles)) { return Some(l) }
    // Las ediciones para América llevan francés de Canadá y portugués de Brasil; las europeas, los de aquí.
    let has = |codes: &[&str], words: &[&str]| audio.iter().any(|(c, t)| codes.contains(&c.to_lowercase().as_str()) || words.iter().any(|w| t.to_lowercase().contains(w)));
    let america = has(&["fr-ca", "pt-br", "pob"], &["vfq", "canad", "québ", "queb", "brazil", "brasil"]);
    let europe = has(&["fr-fr", "pt-pt", "ca", "cat"], &["vff", "european portuguese", "catal"]);
    match (america, europe) { (true, false) => Some(Lang::Latino), (false, true) => Some(Lang::Castellano), _ => None }
}

/// Idioma de una fuente cuyo español se conoce por haberla abierto antes.
pub fn set_spanish(audio: &mut Vec<Lang>, known: &[Lang]) {
    audio.retain(|l| !matches!(l, Lang::Castellano | Lang::Latino | Lang::EspanolSinConfirmar));
    audio.extend(known);
    audio.sort();
    audio.dedup();
}

/// Idioma de una pista de audio o subtítulos según su código y su título.
pub fn track(code: &str, title: &str) -> Option<Lang> {
    let from_title = detect(title, "").audio;
    if let Some(l) = from_title.iter().find(|l| matches!(l, Lang::Castellano | Lang::Latino)) {
        return Some(*l);
    }
    let code = code.replace('_', "-").to_uppercase();
    match code.as_str() {
        // Códigos de OpenSubtitles para las dos variantes.
        "SPL" | "EA" => Some(Lang::Latino),
        "SPN" => Some(Lang::Castellano),
        "POB" | "PB" => Some(Lang::Brazilian),
        "PT" | "POR" => Some(Lang::Portuguese),
        "FR" | "FRA" | "FRE" => Some(Lang::French),
        "IT" => Some(Lang::Italian),
        "DE" | "DEU" => Some(Lang::German),
        "JA" => Some(Lang::Japanese),
        "KO" => Some(Lang::Korean),
        "ZH" | "ZHO" | "CHI" => Some(Lang::Chinese),
        "RU" => Some(Lang::Russian),
        "HI" | "HIN" => Some(Lang::Hindi),
        c if c.starts_with("EN-") => Some(Lang::English),
        c => detect(c, "").audio.first().copied(),
    }
    .or_else(|| from_title.first().copied())
}

fn tidy(mut v: Vec<Lang>) -> Vec<Lang> {
    v.sort();
    v.dedup();
    if v.contains(&Lang::Castellano) || v.contains(&Lang::Latino) {
        v.retain(|l| *l != Lang::EspanolSinConfirmar);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use Lang::*;

    #[track_caller]
    fn audio(text: &str, expected: &[Lang]) {
        assert_eq!(detect(text, "").audio, expected, "{text}");
    }

    #[test]
    fn castellano() {
        for t in ["Dune.2021.CASTELLANO.1080p", "Dune (2021) [Castellano]", "Dune es-ES 1080p", "Dune es_ES", "Dune 2021 CAST 1080p",
                  "Spanish (Spain)", "European Spanish", "Dune Español Castellano AC3", "Dune Castellano 🇪🇸", "Dune 1080p\n⚙️ MejorTorrent\n🇪🇸"] {
            audio(t, &[Castellano]);
        }
    }

    #[test]
    fn latino() {
        for t in ["Dune.2021.Latino.1080p", "Dune.Spanish.Latino.1080p", "Dune es-419", "Dune es-MX", "Dune 1080p LAT", "Dune 🇲🇽",
                  "Dune Latin American Spanish", "Dune Español Latino", "Dune.Spanish.Latino 🇪🇸", "Audio Latinoamericano", "Dune LATAM", "Dune 🇦🇷"] {
            audio(t, &[Latino]);
        }
    }

    #[test]
    fn mixed_and_unconfirmed() {
        audio("Dune.Latino.Castellano.1080p", &[Castellano, Latino]);
        audio("Dune 🇪🇸 / 🇲🇽", &[Latino, EspanolSinConfirmar]);
        audio("Dune Latino 🇪🇸 🇲🇽", &[Latino, EspanolSinConfirmar]);
        audio("Dune Castellano 🇪🇸 🇲🇽", &[Castellano, Latino]);
        // Caso real: Torrentio marcaba 🇪🇸 y el audio era latino.
        audio("The.Odyssey.2026.2160p.Hybrid.UHD.BluRay.REMUX.DV.HDR10+.MULTi[Ben The Men].mkv\n👤 673 💾 91.2 GB ⚙️ TorrentGalaxy\nMulti Audio / 🇬🇧 / 🇪🇸", &[Latino, English, Multi]);
        audio("Dune.2021.Spanish.1080p", &[EspanolSinConfirmar]);
        audio("Dune.2021.ESP.1080p", &[EspanolSinConfirmar]);
        audio("Dune [CAST+LAT+ENG]", &[Castellano, Latino, English]);
        audio("Dune.DUAL.LAT.1080p", &[Latino, Multi]);
    }

    /// Nombres reales de Torrentio.
    #[test]
    fn clues_from_real_names() {
        audio("Dune.2021.SPANiSH.2160p.HMAX.WEB-DL.DDP5.1.Atmos.HDR.HEVC-dem3nt3\n👤 1 💾 20.74 GB ⚙️ 1337x\n🇪🇸", &[Castellano]);
        audio("En nombre de otro (2026) [Bluray 1080p][Esp]\n👤 90 💾 8.56 GB ⚙️ Wolfmax4k\n🇬🇧 / 🇪🇸", &[Castellano, English]);
        audio("Ray Gunn (2026) [Bluray 1080p][Esp].mkv", &[Castellano]);
        audio("Dune (2021) (1080p WEBRip x264) (CAT-SPA-ENG-FR) (Multi-Subs)\n🇬🇧 / 🇪🇸 / 🇫🇷", &[Castellano, English, French]);
        audio("Dune.2021.2160p.x265.hdr.5.1-dual-lat-cinecalidad.re.mkv\nDual Audio / 🇲🇽", &[Latino, Multi]);
        audio("Dune.2021.2160p.BluRay.REMUX.DV.HDR.ENG.LATINO.CASTELLANO.HINDI.MP4-BEN.THE.MEN\n🇬🇧 / 🇪🇸 / 🇲🇽 / 🇮🇳", &[Castellano, Latino, English, Hindi]);
        // Sin pistas no se inventa nada.
        audio("Proxies.2026.MULTi.1080p.WEB.H265-YTO\n🇬🇧 / 🇪🇸", &[EspanolSinConfirmar, English, Multi]);
    }

    #[test]
    fn deduces_from_the_file() {
        let d = |a: &[(&str, &str)]| deduce_spanish(a, &[], "");
        // El archivo del que se quejó el usuario.
        assert_eq!(d(&[("en", "BTM DTS-HD Master"), ("es", "BTM DTS 5.1"), ("es", "BTM DD 5.1"), ("fr", "BTM DTS 5.1")]), Some(Latino));
        assert_eq!(d(&[("spa", "Latino"), ("spa", "")]), Some(Castellano));
        assert_eq!(d(&[("spa", ""), ("pt-BR", "")]), Some(Latino));
        assert_eq!(d(&[("spa", ""), ("fre", "VFF")]), Some(Castellano));
        assert_eq!(d(&[("spa", ""), ("eng", "")]), None);
        assert_eq!(deduce_spanish(&[("spa", "")], &[Castellano, English], ""), Some(Castellano));
        assert_eq!(deduce_spanish(&[("spa", "")], &[], "Spain, France"), Some(Castellano));
        assert_eq!((native_spanish("Mexico"), native_spanish("Spain, United States"), native_spanish("Spain, Argentina"), native_spanish("")), (Some(Latino), None, None, None));
    }

    #[test]
    fn no_false_positives() {
        for t in ["Cast.Away.2000.1080p", "La casa es grande 2020", "Latin Lovers 1953", "Platinum 2020", "The.Estate.1080p", "Late Night 2019"] {
            audio(t, &[]);
        }
    }

    #[test]
    fn title_is_ignored() {
        assert_eq!(detect("The.Spanish.Prisoner.1997.ENG.1080p", "The Spanish Prisoner").audio, [English]);
        assert_eq!(detect("Latino.2009.1080p", "Latino").audio, []);
        assert_eq!(detect("Latino.2009.Latino.1080p", "Latino").audio, [Latino]);
        assert_eq!(detect("La Niña 2020 Castellano", "La niña").audio, [Castellano]);
    }

    #[test]
    fn subtitles_are_not_audio() {
        assert_eq!(detect("Dune.VOSE.1080p", ""), Languages { audio: vec![], subtitles: vec![EspanolSinConfirmar] });
        assert_eq!(detect("Dune ENG Subs Latino", ""), Languages { audio: vec![English], subtitles: vec![Latino] });
        assert_eq!(detect("Dune ENG [Castellano Subs]", ""), Languages { audio: vec![English], subtitles: vec![Castellano] });
        assert_eq!(detect("Dune [Subs Latino] [Castellano]", ""), Languages { audio: vec![Castellano], subtitles: vec![Latino] });
        audio("Dune.Multi-Subs.1080p", &[]);
    }

    #[test]
    fn tracks() {
        assert_eq!(track("spa", "Castellano"), Some(Castellano));
        assert_eq!(track("spa", "Latinoamericano"), Some(Latino));
        assert_eq!(track("es-419", ""), Some(Latino));
        assert_eq!(track("es-ES", ""), Some(Castellano));
        assert_eq!(track("spa", "Forced"), Some(EspanolSinConfirmar));
        assert_eq!(track("es", ""), Some(EspanolSinConfirmar));
        assert_eq!(track("en-US", ""), Some(English));
        assert_eq!((track("spl", ""), track("spn", ""), track("pob", "")), (Some(Latino), Some(Castellano), Some(Brazilian)));
        assert_eq!(track("und", ""), None);
    }
}
