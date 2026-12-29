//! Ficheros de subtítulos: leerlos, escribirlos y averiguar cuánto se han desplazado respecto a las voces.

#[derive(Debug, Clone, PartialEq)]
pub struct Cue { pub start: f64, pub end: f64, pub text: String }

/// "01:02:03,450", "02:03.45" o "1:02:03.45", en segundos.
fn time(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let p: Vec<&str> = s.split(':').collect();
    if !(2..=3).contains(&p.len()) { return None }
    p.iter().try_fold(0.0, |t, x| Some(t * 60.0 + x.trim().parse::<f64>().ok().filter(|v| *v >= 0.0)?))
}
/// Sin etiquetas de formato, que ni se leen ni se traducen.
fn plain(s: &str) -> String {
    let (mut out, mut tag) = (String::new(), None);
    for c in s.replace("\\N", "\n").replace("\\n", "\n").chars() {
        match (tag, c) {
            (None, '<') => tag = Some('>'),
            (None, '{') => tag = Some('}'),
            (Some(end), c) if c == end => tag = None,
            (None, c) => out.push(c),
            _ => {}
        }
    }
    out.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}
/// SRT, WebVTT o ASS. Vacío si no es ninguno.
pub fn parse(bytes: &[u8]) -> Vec<Cue> {
    let text = match bytes {
        [0xff, 0xfe, r @ ..] => String::from_utf16_lossy(&r.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<_>>()),
        // Los antiguos vienen en Latin-1.
        b => String::from_utf8(b.to_vec()).unwrap_or_else(|_| b.iter().map(|c| *c as char).collect()),
    }.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<Cue> = Vec::new();
    if text.contains("[Events]") {
        for l in text.lines().filter_map(|l| l.strip_prefix("Dialogue:")) {
            let p: Vec<&str> = l.splitn(10, ',').collect();
            if let [_, a, b, .., t] = p.as_slice() && p.len() == 10 && let (Some(start), Some(end)) = (time(a), time(b)) { out.push(Cue { start, end, text: plain(t) }) }
        }
    } else {
        let lines: Vec<&str> = text.lines().collect();
        let at = |i: usize| { let (a, b) = lines[i].split_once("-->")?; Some((time(a)?, time(b.split_whitespace().next()?)?)) };
        let marks: Vec<(usize, (f64, f64))> = (0..lines.len()).filter_map(|i| Some((i, at(i)?))).collect();
        for (n, (i, (start, end))) in marks.iter().enumerate() {
            let last = marks.get(n + 1).map_or(lines.len(), |m| m.0);
            // Hasta la línea en blanco: detrás va el número del siguiente.
            let body: Vec<&str> = lines[i + 1..last].iter().take_while(|l| !l.trim().is_empty()).copied().collect();
            out.push(Cue { start: *start, end: *end, text: plain(&body.join("\n")) });
        }
    }
    out.retain(|c| c.end > c.start && !c.text.is_empty());
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}
pub fn to_srt(cues: &[Cue]) -> String {
    let t = |s: f64| { let m = (s.max(0.0) * 1000.0).round() as u64; format!("{:02}:{:02}:{:02},{:03}", m / 3_600_000, m / 60_000 % 60, m / 1000 % 60, m % 1000) };
    cues.iter().enumerate().map(|(i, c)| format!("{}\n{} --> {}\n{}\n\n", i + 1, t(c.start), t(c.end), c.text)).collect()
}

/// Un rato de sonido: segundo en el que empieza y cuánta voz hay en cada tramo de `STEP`.
pub struct Heard { pub from: f64, pub voice: Vec<f32> }
pub const STEP: f64 = 0.05;
/// Lo más que se busca hacia cada lado.
const REACH: f64 = 90.0;
/// Velocidades de los vídeos de cine y de tele: un subtítulo hecho para una no vale en otra.
const SPEEDS: [f64; 5] = [1.0, 25.0 / 23.976, 23.976 / 25.0, 25.0 / 24.0, 24.0 / 25.0];

/// Cuánta voz hay en un WAV mono de 16 bits: energía entre 250 y 3400 Hz, comparada con la de alrededor.
pub fn voice(wav: &[u8]) -> Option<Vec<f32>> {
    let rate = f64::from(u32::from_le_bytes(wav.get(24..28)?.try_into().ok()?));
    if !wav.starts_with(b"RIFF") || !(8000.0..=48000.0).contains(&rate) { return None }
    let mut at = 12;
    let data = loop {
        let size = u32::from_le_bytes(wav.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        // Al cortarse la grabación el tamaño escrito puede ser cero.
        if wav.get(at..at + 4)? == b"data" { break &wav[at + 8..] }
        at += 8 + size + size % 2;
    };
    let (step, tau) = ((rate * STEP) as usize, 2.0 * std::f64::consts::PI / rate);
    let (low, high) = (250.0 * tau / (1.0 + 250.0 * tau), 3400.0 * tau / (1.0 + 3400.0 * tau));
    let (mut base, mut soft) = (0.0, 0.0);
    let power: Vec<f64> = data.as_chunks::<2>().0.chunks(step.max(1)).filter(|c| c.len() == step).map(|c| {
        let sum: f64 = c.iter().map(|b| {
            let x = f64::from(i16::from_le_bytes(*b));
            base += low * (x - base);
            soft += high * (x - base - soft);
            soft * soft
        }).sum();
        (sum / step as f64 + 1.0).ln()
    }).collect();
    // Se compara con los cinco segundos de alrededor: así no manda la música ni el volumen general.
    let around = (5.0 / STEP) as usize;
    let mut total = vec![0.0];
    for p in &power { total.push(total[total.len() - 1] + p) }
    Some(power.iter().enumerate().map(|(i, p)| { let (a, b) = (i.saturating_sub(around), (i + around).min(power.len())); (p - (total[b] - total[a]) / (b - a) as f64).clamp(-2.5, 2.5) as f32 }).collect())
}

/// Velocidad y segundos que hay que dar a los subtítulos para que caigan sobre las voces: `t * velocidad + segundos`.
/// Nada si no está claro.
pub fn align(cues: &[Cue], heard: &[Heard]) -> Option<(f64, f64)> {
    if cues.len() < 10 || heard.is_empty() { return None }
    let reach = (REACH / STEP) as i64;
    let mut best: Vec<(f64, f64, f64)> = Vec::new();
    for speed in SPEEDS {
        let end = cues.iter().map(|c| c.end).fold(0.0, f64::max) * speed;
        let mut on = vec![0f32; (end / STEP) as usize + 2];
        for c in cues { for v in &mut on[(c.start * speed / STEP) as usize..=(c.end * speed / STEP) as usize] { *v = 1.0 } }
        let scores: Vec<f64> = (-reach..=reach).map(|shift| {
            let (mut n, mut sx, mut sy, mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
            for h in heard {
                let base = (h.from / STEP) as i64 - shift;
                // De dos en dos basta para comparar.
                for (i, v) in h.voice.iter().enumerate().step_by(2) {
                    let x = usize::try_from(base + i as i64).ok().and_then(|i| on.get(i)).copied().unwrap_or(0.0);
                    let (x, y) = (f64::from(x), f64::from(*v));
                    (n, sx, sy, sxy, sxx, syy) = (n + 1.0, sx + x, sy + y, sxy + x * y, sxx + x * x, syy + y * y);
                }
            }
            let (vx, vy) = (sxx - sx * sx / n, syy - sy * sy / n);
            if vx <= n * 0.01 || vy <= 0.0 { 0.0 } else { (sxy - sx * sy / n) / (vx * vy).sqrt() }
        }).collect();
        let (i, top) = scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, s)| (i, *s))?;
        // Lo mejor a más de segundo y medio: si se parece, es casualidad.
        let far = (1.5 / STEP) as usize;
        let rival = scores.iter().enumerate().filter(|(j, _)| j.abs_diff(i) > far).map(|(_, s)| *s).fold(0.0, f64::max);
        best.push((top, rival, (i as i64 - reach) as f64 * STEP));
    }
    // Cambiar la velocidad exige ganar con claridad a dejarla como está.
    let (k, (top, rival, shift)) = best.iter().copied().enumerate().max_by(|a, b| (a.1.0 - if a.0 > 0 { 0.03 } else { 0.0 }).total_cmp(&(b.1.0 - if b.0 > 0 { 0.03 } else { 0.0 })))?;
    // Unos subtítulos de otra película llegan a 0,28 por raíz de minutos escuchados, y a 1,5 veces el rival.
    let minutes = heard.iter().map(|h| h.voice.len()).sum::<usize>() as f64 * STEP / 60.0;
    (top * minutes.sqrt() > 0.36 && top > rival * 1.6).then_some((SPEEDS[k], shift))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats() {
        let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:03,000\r\n<i>Hola</i>,\r\nmundo\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,250\r\n{\\an8}Adiós\r\n";
        let v = parse(srt.as_bytes());
        assert_eq!(v, [Cue { start: 1.5, end: 3.0, text: "Hola,\nmundo".into() }, Cue { start: 60.0, end: 62.25, text: "Adiós".into() }]);
        assert_eq!(parse(to_srt(&v).as_bytes()), v);
        assert_eq!(parse(b"WEBVTT\n\n00:01.000 --> 00:02.000 line:90%\nHi\n")[0], Cue { start: 1.0, end: 2.0, text: "Hi".into() });
        assert_eq!(parse("[Events]\nDialogue: 0,0:00:01.00,0:00:02.50,D,,0,0,0,,{\\b1}Uno, dos\\Ntres\n".as_bytes())[0].text, "Uno, dos\ntres");
        assert_eq!(parse(b"1\n00:00:01,000 --> 00:00:02,000\nni\xf1o\n")[0].text, "niño");
        assert!(parse(b"<html>nada</html>").is_empty());
    }
    /// Diálogo inventado, irregular y repetible.
    fn talk(n: usize) -> Vec<Cue> {
        let (mut t, mut r) = (4.0, 7u64);
        (0..n).map(|_| {
            r = r.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let (gap, long) = ((r >> 40) as f64 % 7.0 * 0.7 + 0.3, (r >> 50) as f64 % 5.0 * 0.6 + 0.9);
            t += gap + long;
            Cue { start: t - long, end: t, text: "x".into() }
        }).collect()
    }
    fn hear(cues: &[Cue], from: f64, secs: f64) -> Heard {
        let mut r = 99u64;
        Heard { from, voice: (0..(secs / STEP) as usize).map(|i| {
            r = r.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let t = from + i as f64 * STEP;
            let noise = (r >> 40) as f32 % 100.0 / 50.0 - 1.0;
            noise + if cues.iter().any(|c| t >= c.start && t < c.end) { 0.7 } else { -0.7 }
        }).collect() }
    }
    #[test]
    fn finds_the_shift_and_the_speed() {
        let real = talk(400);
        for (speed, shift) in [(1.0, 7.3), (1.0, -41.0), (25.0 / 23.976, 2.0)] {
            // El fichero va mal; lo que se oye es lo bueno.
            let file: Vec<Cue> = real.iter().map(|c| Cue { start: (c.start - shift) / speed, end: (c.end - shift) / speed, text: c.text.clone() }).filter(|c| c.start >= 0.0).collect();
            let (s, d) = align(&file, &[hear(&real, 200.0, 60.0), hear(&real, 600.0, 60.0), hear(&real, 900.0, 60.0)]).unwrap();
            assert!((s - speed).abs() < 1e-9 && (d - shift).abs() < 0.16, "{speed} {shift}: {s} {d}");
        }
        // Los de otra película no encajan en ningún sitio.
        let other: Vec<Cue> = talk(700).split_off(300).into_iter().map(|c| Cue { start: c.start - 1000.0, end: c.end - 1000.0, ..c }).filter(|c| c.start > 0.0).collect();
        assert_eq!(align(&other[..], &[hear(&talk(60), 100.0, 60.0)]), None);
    }
    #[test]
    fn hears_voices() {
        let rate = 16000u32;
        let pcm: Vec<u8> = (0..rate * 20).flat_map(|i| { let t = i as f32 / rate as f32; let v = if (t as u32) % 4 < 2 { (t * 6283.0).sin() * 8000.0 } else { (t * 377.0).sin() * 8000.0 }; (v as i16).to_le_bytes() }).collect();
        let mut wav = [b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".as_slice(), &rate.to_le_bytes(), &[0; 8], b"data\0\0\0\0"].concat();
        wav.splice(28..36, [0u8; 8]);
        wav.extend(pcm);
        let v = voice(&wav).unwrap();
        // Un tono de voz cuenta; un zumbido grave, no.
        assert!(v[(8.0 / STEP) as usize + 10] > 0.3 && v[(10.0 / STEP) as usize + 20] < -0.3);
        assert!(voice(b"nada").is_none());
    }
}
