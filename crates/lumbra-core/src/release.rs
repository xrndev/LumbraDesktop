//! Calidad, códec, HDR, audio, tamaño y semillas a partir del texto de una fuente.
use crate::lang::{self, Languages};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum Resolution { #[default] Unknown, Sd, P720, P1080, P1440, P2160 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum Source { Cam, #[default] Unknown, Hdtv, Dvd, WebRip, WebDl, BluRay, Remux }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Codec { Xvid, Avc, Hevc, Av1 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Hdr { Hlg, Hdr10, Hdr10Plus, DolbyVision }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Audio { Aac, Dd, DdPlus, Dts, DtsHd, TrueHd, Atmos }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub resolution: Resolution,
    pub source: Source,
    pub codec: Option<Codec>,
    pub hdr: Vec<Hdr>,
    pub audio: Vec<Audio>,
    pub channels: Option<String>,
    pub size: Option<u64>,
    pub seeders: Option<u32>,
    pub languages: Languages,
}

fn number(s: &str) -> Option<(f64, usize)> {
    let len = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(s.len());
    s[..len].replace(',', ".").parse().ok().map(|n| (n, len))
}

/// Primer tamaño del texto: "12.3 GB", "700MB", "1,4 GiB".
pub fn parse_size(text: &str) -> Option<u64> {
    let mut prev_digit = false;
    for (i, c) in text.char_indices() {
        let starts = c.is_ascii_digit() && !prev_digit;
        prev_digit = c.is_ascii_digit() || (prev_digit && (c == '.' || c == ','));
        if !starts {
            continue;
        }
        let Some((n, len)) = number(&text[i..]) else { continue };
        let unit: String = text[i + len..].trim_start().chars().take(4).collect::<String>().to_ascii_lowercase();
        let scale = match unit.as_bytes() {
            [b't', b'b' | b'i', ..] => 1u64 << 40,
            [b'g', b'b' | b'i', ..] => 1 << 30,
            [b'm', b'b', b'p' | b'i', ..] if unit.starts_with("mbp") || unit.starts_with("mbit") => continue,
            [b'm', b'b' | b'i', ..] => 1 << 20,
            _ => continue,
        };
        return Some((n * scale as f64) as u64);
    }
    None
}

fn seeders(text: &str) -> Option<u32> {
    ["👤", "🌱", "Seeders:", "seeders:", "👥"].iter().find_map(|m| {
        let rest = text.split_once(m)?.1.trim_start_matches(|c: char| !c.is_ascii_digit() && c != '\n');
        number(rest).map(|(n, _)| n as u32)
    })
}

pub fn parse(text: &str, title: &str) -> Release {
    let lower = text.to_lowercase();
    // Palabras separadas por un solo espacio, con espacio a cada lado, para buscar etiquetas completas.
    let mut flat = String::with_capacity(lower.len() + 2);
    flat.push(' ');
    for c in lower.chars() {
        if c.is_alphanumeric() || c == '+' {
            flat.push(c);
        } else if !flat.ends_with(' ') {
            flat.push(' ');
        }
    }
    if !flat.ends_with(' ') {
        flat.push(' ');
    }
    let has = |tags: &[&str]| tags.iter().any(|t| {
        flat.match_indices(t).any(|(i, _)| flat.as_bytes()[i - 1] == b' ' && flat.as_bytes()[i + t.len()] == b' ')
    });

    let resolution = if has(&["2160p", "4k", "uhd", "2160"]) { Resolution::P2160 }
        else if has(&["1440p", "2k"]) { Resolution::P1440 }
        else if has(&["1080p", "1080i", "fhd", "1080"]) { Resolution::P1080 }
        else if has(&["720p", "720"]) { Resolution::P720 }
        else if has(&["480p", "576p", "360p", "sd", "dvdrip"]) { Resolution::Sd }
        else { Resolution::Unknown };
    let source = if has(&["remux", "bdremux"]) { Source::Remux }
        else if has(&["cam", "hdcam", "camrip", "telesync", "hdts", "telecine", "ts screener", "screener", "tsrip"]) { Source::Cam }
        else if has(&["bluray", "blu ray", "bdrip", "brrip", "bd"]) { Source::BluRay }
        else if has(&["web dl", "webdl", "web"]) { Source::WebDl }
        else if has(&["webrip", "web rip"]) { Source::WebRip }
        else if has(&["dvdrip", "dvd"]) { Source::Dvd }
        else if has(&["hdtv", "hdrip", "tvrip"]) { Source::Hdtv }
        else { Source::Unknown };
    let codec = if has(&["av1"]) { Some(Codec::Av1) }
        else if has(&["x265", "h265", "h 265", "hevc", "x 265"]) { Some(Codec::Hevc) }
        else if has(&["x264", "h264", "h 264", "avc", "x 264"]) { Some(Codec::Avc) }
        else if has(&["xvid", "divx"]) { Some(Codec::Xvid) }
        else { None };

    let mut hdr = Vec::new();
    if has(&["hlg"]) { hdr.push(Hdr::Hlg) }
    if has(&["hdr", "hdr10"]) { hdr.push(Hdr::Hdr10) }
    if has(&["hdr10+", "hdr10plus", "hdr+"]) { hdr.push(Hdr::Hdr10Plus) }
    if has(&["dv", "dovi", "dolby vision"]) { hdr.push(Hdr::DolbyVision) }

    // Los canales suelen ir pegados: "DDP5.1", "AAC2.0", "TrueHD7.1".
    let glued = |tag: &str| [" ", "5 1", "7 1", "2 0", "5", "7", "2"].iter().any(|s| flat.contains(&format!(" {tag}{s}")));
    let mut audio = Vec::new();
    if glued("aac") { audio.push(Audio::Aac) }
    if glued("ac3") || glued("dd") { audio.push(Audio::Dd) }
    if glued("ddp") || glued("dd+") || glued("eac3") { audio.push(Audio::DdPlus) }
    let dts_hd = has(&["dts hd", "dtshd", "dts x"]);
    if has(&["dts"]) && !dts_hd { audio.push(Audio::Dts) }
    if dts_hd { audio.push(Audio::DtsHd) }
    if glued("truehd") { audio.push(Audio::TrueHd) }
    if has(&["atmos"]) { audio.push(Audio::Atmos) }

    let channels = ["7.1", "5.1", "2.0"].into_iter().find(|c| {
        lower.match_indices(c).any(|(i, _)| {
            let b = lower.as_bytes();
            !(i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.' && i > 1 && b[i - 2].is_ascii_digit()))
                && !b.get(i + 3).is_some_and(u8::is_ascii_digit)
                && !lower[i + 3..].trim_start().starts_with(['g', 'm'])
        })
    });

    Release {
        resolution, source, codec, hdr, audio,
        channels: channels.map(Into::into),
        size: parse_size(text),
        seeders: seeders(text),
        languages: lang::detect(text, title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Lang;

    #[test]
    fn full_name() {
        let r = parse("Dune.2021.2160p.UHD.BluRay.REMUX.DV.HDR10.HEVC.TrueHD.7.1.Atmos-GRP\n👤 154 💾 71.3 GB ⚙️ X\n🇪🇸 / 🇬🇧", "Dune");
        assert_eq!((r.resolution, r.source, r.codec), (Resolution::P2160, Source::Remux, Some(Codec::Hevc)));
        assert_eq!(r.hdr, [Hdr::Hdr10, Hdr::DolbyVision]);
        assert_eq!(r.audio, [Audio::TrueHd, Audio::Atmos]);
        assert_eq!(r.channels.as_deref(), Some("7.1"));
        assert_eq!(r.seeders, Some(154));
        assert_eq!(r.size.unwrap() >> 30, 71);
        assert_eq!(r.languages.audio, [Lang::EspanolSinConfirmar, Lang::English]);
    }

    #[test]
    fn web_and_glued_audio() {
        let r = parse("Show.S01E02.1080p.WEB-DL.DDP5.1.H.264-GRP", "Show");
        assert_eq!((r.resolution, r.source, r.codec), (Resolution::P1080, Source::WebDl, Some(Codec::Avc)));
        assert_eq!(r.audio, [Audio::DdPlus]);
        assert_eq!(r.channels.as_deref(), Some("5.1"));
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1080p 1,5 GB"), Some(3 << 29));
        assert_eq!(parse_size("700MB"), Some(700 << 20));
        assert_eq!(parse_size("2 GiB"), Some(2 << 30));
        assert_eq!(parse_size("20 Mbps"), None);
        assert_eq!(parse_size("1080p"), None);
        assert_eq!(parse("Peli 5.1 GB", "").channels, None);
    }

    #[test]
    fn cam_is_worst() {
        assert_eq!(parse("Dune 2021 HDCAM", "").source, Source::Cam);
        assert!(Source::Cam < Source::Unknown);
        assert_eq!(parse("Camino a casa 2020", "").source, Source::Unknown);
    }

    #[test]
    fn odd_text_does_not_panic() {
        for t in ["", " ", "👤", "💾", "GB", "9", "ñ5.1", "🇪", "5.1"] { parse(t, t); }
    }
}
