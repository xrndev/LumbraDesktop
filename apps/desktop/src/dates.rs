//! Fechas cortas en el idioma de la interfaz.
use lumbra_core::time;

struct Words { days: [&'static str; 7], months: [&'static str; 12], today: &'static str, tomorrow: &'static str }
const ES: Words = Words { days: ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"], months: ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"], today: "hoy", tomorrow: "mañana" };
const EN: Words = Words { days: ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"], months: ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"], today: "today", tomorrow: "tomorrow" };
const PT: Words = Words { days: ["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"], months: ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"], today: "hoje", tomorrow: "amanhã" };
const FR: Words = Words { days: ["dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi"], months: ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"], today: "aujourd'hui", tomorrow: "demain" };
const IT: Words = Words { days: ["domenica", "lunedì", "martedì", "mercoledì", "giovedì", "venerdì", "sabato"], months: ["gennaio", "febbraio", "marzo", "aprile", "maggio", "giugno", "luglio", "agosto", "settembre", "ottobre", "novembre", "dicembre"], today: "oggi", tomorrow: "domani" };
const DE: Words = Words { days: ["Sonntag", "Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag"], months: ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"], today: "heute", tomorrow: "morgen" };
const PL: Words = Words { days: ["niedziela", "poniedziałek", "wtorek", "środa", "czwartek", "piątek", "sobota"], months: ["stycznia", "lutego", "marca", "kwietnia", "maja", "czerwca", "lipca", "sierpnia", "września", "października", "listopada", "grudnia"], today: "dzisiaj", tomorrow: "jutro" };
const NL: Words = Words { days: ["zondag", "maandag", "dinsdag", "woensdag", "donderdag", "vrijdag", "zaterdag"], months: ["januari", "februari", "maart", "april", "mei", "juni", "juli", "augustus", "september", "oktober", "november", "december"], today: "vandaag", tomorrow: "morgen" };
const TR: Words = Words { days: ["Pazar", "Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi"], months: ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"], today: "bugün", tomorrow: "yarın" };
const RU: Words = Words { days: ["воскресенье", "понедельник", "вторник", "среда", "четверг", "пятница", "суббота"], months: ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"], today: "сегодня", tomorrow: "завтра" };
const AR: Words = Words { days: ["الأحد", "الاثنين", "الثلاثاء", "الأربعاء", "الخميس", "الجمعة", "السبت"], months: ["يناير", "فبراير", "مارس", "أبريل", "مايو", "يونيو", "يوليو", "أغسطس", "سبتمبر", "أكتوبر", "نوفمبر", "ديسمبر"], today: "اليوم", tomorrow: "غدًا" };
const HI: Words = Words { days: ["रविवार", "सोमवार", "मंगलवार", "बुधवार", "गुरुवार", "शुक्रवार", "शनिवार"], months: ["जनवरी", "फ़रवरी", "मार्च", "अप्रैल", "मई", "जून", "जुलाई", "अगस्त", "सितंबर", "अक्टूबर", "नवंबर", "दिसंबर"], today: "आज", tomorrow: "कल" };
const JA: Words = Words { days: ["日曜日", "月曜日", "火曜日", "水曜日", "木曜日", "金曜日", "土曜日"], months: ["1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月"], today: "今日", tomorrow: "明日" };
/// En polaco y ruso el mes solo no se escribe como en una fecha.
const PL_ALONE: [&str; 12] = ["styczeń", "luty", "marzec", "kwiecień", "maj", "czerwiec", "lipiec", "sierpień", "wrzesień", "październik", "listopad", "grudzień"];
const RU_ALONE: [&str; 12] = ["январь", "февраль", "март", "апрель", "май", "июнь", "июль", "август", "сентябрь", "октябрь", "ноябрь", "декабрь"];
fn words(language: &str) -> &'static Words { match language { "pt" => &PT, "fr" => &FR, "it" => &IT, "de" => &DE, "pl" => &PL, "nl" => &NL, "tr" => &TR, "ru" => &RU, "ar" => &AR, "hi" => &HI, "ja" => &JA, l if l.starts_with("es") => &ES, _ => &EN } }

/// Con la primera en mayúscula, para empezar una línea.
fn upper(s: &str) -> String { let mut c = s.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect()) }
/// Días desde 1970 en la hora de aquí.
pub fn day(at: i64, offset: i64) -> i64 { (at + offset).div_euclid(86_400) }
pub fn month(language: &str, i: usize) -> String { upper(match language { "pl" => &PL_ALONE, "ru" => &RU_ALONE, l => &words(l).months }[i.min(11)]) }

/// "Hoy", "Mañana" o "Viernes, 2 de enero".
pub fn long(language: &str, day: i64, today: i64) -> String {
    let w = words(language);
    let (_, m, d) = time::date(day * 86_400);
    let (name, month) = (w.days[(day + 4).rem_euclid(7) as usize], w.months[m as usize - 1]);
    upper(&match day - today {
        0 => w.today.into(),
        1 => w.tomorrow.into(),
        _ => match language { "pt" => format!("{name}, {d} de {month}"), l if l.starts_with("es") => format!("{name}, {d} de {month}"), "fr" | "it" => format!("{name} {d} {month}"), "de" => format!("{name}, {d}. {month}"), "nl" => format!("{name} {d} {month}"), "pl" | "ru" | "hi" => format!("{name}, {d} {month}"), "ar" => format!("{name}، {d} {month}"), "tr" => format!("{d} {month} {name}"), "ja" => format!("{month}{d}日（{}）", name.trim_end_matches("曜日")), _ => format!("{name}, {month} {d}") },
    })
}
/// "Hoy", "Mañana", "Viernes" o "2 ene".
pub fn short(language: &str, day: i64, today: i64) -> String {
    let w = words(language);
    let (_, m, d) = time::date(day * 86_400);
    let full = w.months[m as usize - 1];
    // En estos idiomas no se corta: cambiaría la palabra o la dejaría a medias.
    let month: String = if matches!(language, "nl" | "ar" | "hi" | "ja") { full.into() } else { full.chars().take(3).collect() };
    match day - today {
        0 | 1 => long(language, day, today),
        2..=6 => upper(w.days[(day + 4).rem_euclid(7) as usize]),
        _ => match language { "de" => format!("{d}. {month}"), "en" => format!("{month} {d}"), "ja" => format!("{month}{d}日"), _ => format!("{d} {month}") },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        // Viernes 2 de enero de 2026.
        let d = day(time::parse("2026-01-02T01:00").unwrap(), -7200) + 1;
        assert_eq!(["es", "en", "pt", "fr", "it", "de"].map(|l| long(l, d, d - 3)), ["Viernes, 2 de enero", "Friday, January 2", "Sexta-feira, 2 de janeiro", "Vendredi 2 janvier", "Venerdì 2 gennaio", "Freitag, 2. Januar"]);
        assert_eq!(["pl", "tr", "ru", "ja"].map(|l| long(l, d, d - 3)), ["Piątek, 2 stycznia", "2 Ocak Cuma", "Пятница, 2 января", "1月2日（金）"]);
        assert_eq!((month("ru", 0), short("ja", d, d - 30)), ("Январь".into(), "1月2日".into()));
        assert_eq!([long("es_419", d, d), long("fr", d, d - 1), short("es", d, d - 6), short("en", d, d - 7), short("de", d, d - 30)], ["Hoy", "Demain", "Viernes", "Jan 2", "2. Jan"]);
    }
}
