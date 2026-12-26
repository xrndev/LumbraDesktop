//! Fechas en UTC sin dependencias.
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }

/// Año, mes y día del calendario civil.
pub fn date(seconds: i64) -> (i64, u32, u32) {
    let z = seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = ((doy - (153 * mp + 2) / 5 + 1) as u32, if mp < 10 { mp + 3 } else { mp - 9 } as u32);
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}
/// "2026-12-26T20:15:00.000Z": se puede comparar como texto.
pub fn iso(seconds: i64) -> String {
    let ((y, m, d), s) = (date(seconds), seconds.rem_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", s / 3600, s / 60 % 60, s % 60)
}
/// Segundos de una fecha como las de `iso`. Con otro formato, nada.
pub fn parse(t: &str) -> Option<i64> {
    let n = |a: usize, b: usize| t.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) { return None }
    let y2 = y - i64::from(m <= 2);
    let (era, yoe) = (y2.div_euclid(400), y2.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + n(11, 13).unwrap_or(0) * 3600 + n(14, 16).unwrap_or(0) * 60 + n(17, 19).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        for s in [0, 951_782_400, 1_798_316_100, 4_107_542_399] { assert_eq!(parse(&iso(s)), Some(s)); }
        assert_eq!(iso(951_782_400), "2000-02-29T00:00:00.000Z");
        assert_eq!((parse("2026-12-26"), parse("pronto"), parse("ñandú y más")), (Some(1_798_243_200), None, None));
    }
}
