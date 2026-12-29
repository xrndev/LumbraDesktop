//! Lo que se saca de lo que ha visto cada perfil: qué le puede gustar y su resumen del año. Todo se calcula en el aparato.
use crate::platforms::{self, Similar};
use crate::store::{LibraryItem, Progress, Store, Vote};
use crate::{Result, time};
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};

/// Obra que dice algo de los gustos de un perfil, con su peso.
#[derive(Debug, Clone, PartialEq)]
pub struct Seed { pub id: String, pub kind: String, pub name: String, pub weight: f64 }

/// Obras de las que se parte: las que más pesan. Con más no mejora y cada una es una petición.
const SEEDS: usize = 16;

/// `at`: último día que se tocó, en milisegundos. `seen`: se ha visto algo entero o un buen rato.
pub fn weigh(at: i64, seen: bool, started: bool, now: i64) -> f64 {
    let days = (now - at).max(0) as f64 / 86_400_000.0;
    // Lo empezado y dejado a los pocos minutos dice poco; lo guardado sin ver, algo más.
    (if seen { 1.5 } else if started { 0.2 } else { 1.0 }) * (0.4 + 0.6 * (-days / 60.0).exp())
}

/// Lo que el usuario dice que le gusta o no pesa más que lo que se deduce, y no caduca.
pub fn with_votes(mut seeds: Vec<Seed>, votes: Vec<(String, Vote)>) -> Vec<Seed> {
    for (id, v) in votes {
        let at = seeds.iter().position(|s| s.id == id).unwrap_or_else(|| { seeds.push(Seed { id, kind: v.kind, name: v.name, weight: 0.0 }); seeds.len() - 1 });
        seeds[at].weight = if v.like { seeds[at].weight + 2.0 } else { -1.5 };
    }
    seeds
}

/// Títulos parecidos a lo que ve el perfil y que aún no conoce, de más a menos afín.
pub async fn recommend(client: &reqwest::Client, store: &Store, profile: i64, country: &str, language: &str, kids: bool) -> Result<Vec<Similar>> {
    let mut seeds: Vec<Seed> = store.seeds(profile)?.into_iter().filter(|s| s.id.starts_with("tt")).collect();
    let known: HashSet<String> = seeds.iter().map(|s| s.id.clone()).collect();
    seeds.sort_by(|a, b| b.weight.abs().total_cmp(&a.weight.abs()));
    seeds.truncate(SEEDS);
    let found: Vec<(f64, platforms::Details)> = futures_util::stream::iter(seeds.into_iter().map(|s| async move {
        platforms::saved_details(client, store, &s.id, &[&s.name], s.kind == "series", country, language).await.ok().map(|d| (s.weight, d))
    })).buffer_unordered(4).filter_map(|d| async { d }).collect().await;
    Ok(rank(&found, &known, kids))
}
fn rank(found: &[(f64, platforms::Details)], known: &HashSet<String>, kids: bool) -> Vec<Similar> {
    let total: f64 = found.iter().map(|f| f.0.abs()).sum::<f64>().max(f64::EPSILON);
    let mut liked: HashMap<&str, f64> = HashMap::new();
    for (w, d) in found { for g in &d.genres { *liked.entry(&g.0).or_default() += w / total } }
    let mut score: HashMap<&str, (f64, &Similar)> = HashMap::new();
    for (w, d) in found {
        for (i, s) in d.similar.iter().enumerate().filter(|(_, s)| !known.contains(&s.id) && (!kids || s.kids)) {
            // Los parecidos vienen ordenados: los primeros se parecen más.
            score.entry(&s.id).or_insert((0.0, s)).0 += w * (1.0 - i as f64 / 45.0);
        }
    }
    let mut out: Vec<(f64, &Similar)> = score.into_values().map(|(n, s)| {
        let affinity = if s.genres.is_empty() { 0.0 } else { s.genres.iter().map(|g| liked.get(g.as_str()).copied().unwrap_or(0.0)).sum::<f64>() / s.genres.len() as f64 };
        // Lo que se parece sobre todo a algo que no gustó no se recomienda.
        (n * (0.6 + 0.8 * affinity).max(0.1), s)
    }).filter(|(n, _)| *n > 0.0).collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    out.into_iter().take(40).map(|(_, s)| s.clone()).collect()
}

// ---- Resumen del año ----
#[derive(Debug, Clone, Default)]
pub struct Year {
    pub seconds: f64, pub films: u32, pub episodes: u32,
    pub months: [f64; 12],
    /// Lo visto, de más a menos tiempo, con sus episodios y segundos.
    pub titles: Vec<(LibraryItem, u32, f64)>,
}
/// `offset`: segundos que hay que sumar a la hora universal para tener la del usuario.
pub fn year(store: &Store, profile: i64, year: i64, offset: i64) -> Result<Year> {
    let edge = |y: i64| time::parse(&format!("{y:04}-01-01")).map_or(0, |t| (t - offset) * 1000);
    let mut out = Year::default();
    for (p, at) in store.touched(profile, edge(year), edge(year + 1))? {
        // Lo marcado a mano o traído de Trakt no se sabe cuánto duró ni si fue este año.
        if p.duration < 60.0 { continue }
        let spent = if p.watched { p.duration } else { p.position.min(p.duration) };
        if spent < 60.0 { continue }
        out.seconds += spent;
        out.months[(time::date(at / 1000 + offset).1 as usize - 1).min(11)] += spent;
        if p.watched { if p.kind == "series" { out.episodes += 1 } else { out.films += 1 } }
        let Progress { meta, kind, name, poster, watched, .. } = p;
        match out.titles.iter_mut().find(|t| t.0.id == meta) {
            Some(t) => { t.1 += u32::from(watched); t.2 += spent }
            None => out.titles.push((LibraryItem { id: meta, kind, name, poster }, u32::from(watched), spent)),
        }
    }
    out.titles.sort_by(|a, b| b.2.total_cmp(&a.2));
    Ok(out)
}
/// Géneros por tiempo visto, de más a menos, de 0 a 1.
pub async fn genres(client: &reqwest::Client, store: &Store, y: &Year, country: &str, language: &str) -> Vec<(String, f32)> {
    let titles: Vec<(LibraryItem, f64)> = y.titles.iter().filter(|t| t.0.id.starts_with("tt")).take(40).map(|t| (t.0.clone(), t.2)).collect();
    let found: Vec<(f64, Vec<(String, String)>)> = futures_util::stream::iter(titles.into_iter().map(|(i, s)| async move {
        platforms::saved_details(client, store, &i.id, &[&i.name], i.kind == "series", country, language).await.ok().map(|d| (s, d.genres))
    })).buffer_unordered(4).filter_map(|d| async { d }).collect().await;
    share(&found)
}
fn share(found: &[(f64, Vec<(String, String)>)]) -> Vec<(String, f32)> {
    let mut all: HashMap<&str, f64> = HashMap::new();
    let mut total = 0.0;
    for (s, genres) in found.iter().filter(|f| !f.1.is_empty()) {
        total += s;
        for (_, name) in genres { *all.entry(name).or_default() += s / genres.len() as f64 }
    }
    let mut out: Vec<(String, f32)> = all.into_iter().map(|(n, s)| (n.to_string(), (s / total) as f32)).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn title(id: &str, genres: &[&str], kids: bool) -> Similar { Similar { id: id.into(), genres: genres.iter().map(|g| g.to_string()).collect(), kids, ..Default::default() } }
    #[test]
    fn ranks_by_taste() {
        let d = |g: &[&str], similar| platforms::Details { genres: g.iter().map(|g| (g.to_string(), g.to_uppercase())).collect(), similar, ..Default::default() };
        let found = [(1.5, d(&["scf"], vec![title("tt1", &["rma"], false), title("tt2", &["scf"], false), title("tt3", &["scf"], true)])), (0.3, d(&["rma"], vec![title("tt9", &[], false), title("tt3", &["scf"], true)]))];
        let ids = |kids| rank(&found, &HashSet::from(["tt9".to_string()]), kids).into_iter().map(|s| s.id).collect::<Vec<_>>();
        // El que sale por dos lados gana; entre los demás, el del género preferido.
        assert_eq!((ids(false), ids(true)), (["tt3", "tt2", "tt1"].map(String::from).to_vec(), vec!["tt3".to_string()]));
        assert!(rank(&[], &HashSet::new(), false).is_empty());
        // Lo parecido a algo que no gustó desaparece, y su género baja.
        let sour = [(2.0, d(&["scf"], vec![title("tt2", &["scf"], false), title("tt4", &["hrr"], false)])), (-1.5, d(&["hrr"], vec![title("tt5", &["scf"], false), title("tt4", &["hrr"], false)]))];
        assert_eq!(rank(&sour, &HashSet::new(), false).into_iter().map(|s| s.id).collect::<Vec<_>>(), ["tt2", "tt4"]);
        let vote = |like| Vote { kind: "movie".into(), name: "x".into(), like };
        let seeds = with_votes(vec![Seed { id: "a".into(), kind: "movie".into(), name: "a".into(), weight: 1.0 }], vec![("a".into(), vote(true)), ("b".into(), vote(false))]);
        assert_eq!(seeds.iter().map(|s| (s.id.as_str(), s.weight)).collect::<Vec<_>>(), [("a", 3.0), ("b", -1.5)]);
        let now = 100 * 86_400_000;
        assert!(weigh(now, true, true, now) > weigh(now, false, false, now) && weigh(now, false, false, now) > weigh(now, false, true, now) && weigh(0, true, true, now) < weigh(now, true, true, now));
    }
    #[test]
    fn sums_the_year() {
        let s = Store::in_memory().unwrap();
        let p = |video: &str, meta: &str, kind: &str, position, duration, watched| Progress { video: video.into(), meta: meta.into(), kind: kind.into(), name: meta.into(), poster: None, position, duration, watched };
        s.save_progress(1, &p("a:1:1", "a", "series", 3000.0, 3000.0, true)).unwrap();
        s.save_progress(1, &p("a:1:2", "a", "series", 600.0, 3000.0, false)).unwrap();
        s.save_progress(1, &p("b", "b", "movie", 6000.0, 6000.0, true)).unwrap();
        s.mark_watched(1, &[p("c", "c", "movie", 0.0, 0.0, true)], true).unwrap();
        let (now, _, _) = time::date(time::now());
        let y = year(&s, 1, now, 0).unwrap();
        assert_eq!((y.seconds, y.films, y.episodes, y.titles.len()), (9600.0, 1, 1, 2));
        assert_eq!((y.titles[0].0.id.as_str(), y.titles[1].1, y.months.iter().sum::<f64>()), ("b", 1, 9600.0));
        assert_eq!(year(&s, 1, now - 1, 0).unwrap().titles.len() + year(&s, 2, now, 0).unwrap().titles.len(), 0);
        let g = share(&[(30.0, vec![("a".into(), "Drama".into()), ("b".into(), "Acción".into())]), (10.0, vec![("a".into(), "Drama".into())]), (99.0, vec![])]);
        assert_eq!(g, [("Drama".to_string(), 0.625), ("Acción".to_string(), 0.375)]);
    }
}
