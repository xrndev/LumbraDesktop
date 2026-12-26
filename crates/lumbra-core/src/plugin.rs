//! Plugins de fuentes en JavaScript, aislados en QuickJS: sin disco, sin red local, con límite de tiempo y memoria.
//! Formato: repositorio con `manifest.json` (`scrapers`) y ficheros que exportan `getStreams(tmdbId, tipo, temporada, episodio)`.
use crate::addon::{Hints, ProxyHeaders, Stream, Subtitle};
use crate::{Error, Result, http};
use rquickjs::prelude::{Async, Func};
use rquickjs::{AsyncContext, AsyncRuntime, CatchResultExt, Function, Promise};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    #[serde(default)] pub version: String,
    #[serde(default)] pub description: Option<String>,
    pub scrapers: Vec<Entry>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default)] pub version: String,
    pub filename: String,
    #[serde(default = "both")] pub supported_types: Vec<String>,
    #[serde(default = "yes")] pub enabled: bool,
}
fn both() -> Vec<String> { vec!["movie".into(), "tv".into()] }
fn yes() -> bool { true }

#[derive(Debug, Clone, Copy)]
pub struct Limits { pub time: Duration, pub memory: usize, pub requests: u32, pub body: usize }
impl Default for Limits {
    fn default() -> Self { Self { time: Duration::from_secs(40), memory: 96 << 20, requests: 80, body: 8 << 20 } }
}

#[derive(Debug, Clone)]
pub struct Query { pub tmdb_id: String, pub series: bool, pub season: Option<u32>, pub episode: Option<u32> }

const PRELUDE: &str = include_str!("plugin_prelude.js");

fn library(name: String) -> &'static str {
    match name.as_str() {
        "cheerio" => include_str!("plugin_libs/cheerio.min.js"),
        "crypto-js" => include_str!("plugin_libs/crypto-js.min.js"),
        _ => "",
    }
}

fn random(n: usize) -> Vec<u8> {
    let mut b = vec![0; n.min(65_536)];
    getrandom::fill(&mut b).expect("el sistema no da números aleatorios");
    b
}

#[derive(Deserialize)]
struct Request { url: String, #[serde(default)] method: Option<String>, #[serde(default)] headers: HashMap<String, String>, #[serde(default)] body: Option<String> }

async fn fetch(client: reqwest::Client, limits: Limits, raw: String) -> Result<Value> {
    let r: Request = serde_json::from_str(&raw)?;
    let url = reqwest::Url::parse(&r.url).map_err(|_| Error::Data("URL no válida".into()))?;
    if !http::is_public_url(&url) { return Err(Error::Network("dirección no permitida".into())) }
    let method = r.method.as_deref().unwrap_or("GET").to_uppercase().parse().map_err(|_| Error::Data("método no válido".into()))?;
    let mut q = client.request(method, url);
    for (k, v) in &r.headers { q = q.header(k, v) }
    if let Some(b) = r.body { q = q.body(b) }
    let res = q.send().await?;
    let headers: HashMap<_, _> = res.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
    let (status, url) = (res.status().as_u16(), res.url().to_string());
    let body = http::read_limited(res, limits.body).await?;
    Ok(json!({ "status": status, "url": url, "headers": headers, "body": String::from_utf8_lossy(&body) }))
}

/// Ejecuta un plugin y devuelve sus fuentes. `client` debe ser `http::sandboxed_client()`.
pub async fn run(client: &reqwest::Client, code: &str, query: &Query, limits: Limits) -> Result<Vec<Stream>> {
    tokio::time::timeout(limits.time, execute(client.clone(), code, query, limits)).await.map_err(|_| Error::Timeout)?
}

async fn execute(client: reqwest::Client, code: &str, query: &Query, limits: Limits) -> Result<Vec<Stream>> {
    let fail = |e: rquickjs::Error| Error::Plugin(e.to_string());
    let rt = AsyncRuntime::new().map_err(fail)?;
    rt.set_memory_limit(limits.memory).await;
    rt.set_max_stack_size(1 << 20).await;
    // Corta también los bucles que nunca devuelven el control.
    let deadline = Instant::now() + limits.time;
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline))).await;
    let ctx = AsyncContext::full(&rt).await.map_err(fail)?;
    let used = Arc::new(AtomicU32::new(0));
    let source = format!("(function(module, exports, require) {{\n{code}\n}})(module, module.exports, require);\n");
    let args = json!([query.tmdb_id, if query.series { "tv" } else { "movie" }, query.season, query.episode]).to_string();

    let out: Result<String> = ctx.async_with(async move |ctx| {
        let inner = async {
            let net = move |raw: String| {
                let (client, used) = (client.clone(), used.clone());
                async move {
                    let r = if used.fetch_add(1, Ordering::Relaxed) >= limits.requests { Err(Error::Network("demasiadas peticiones".into())) } else { fetch(client, limits, raw).await };
                    r.unwrap_or_else(|e| json!({ "error": e.to_string() })).to_string()
                }
            };
            let sleep = |ms: f64| async move { tokio::time::sleep(Duration::from_millis(ms.clamp(0.0, 30_000.0) as u64)).await };
            let g = ctx.globals();
            g.set("__fetch", Func::from(Async(net))).catch(&ctx).map_err(|e| e.to_string())?;
            g.set("__sleep", Func::from(Async(sleep))).catch(&ctx).map_err(|e| e.to_string())?;
            g.set("__lib", Func::from(library)).catch(&ctx).map_err(|e| e.to_string())?;
            g.set("__random", Func::from(random)).catch(&ctx).map_err(|e| e.to_string())?;
            ctx.eval::<(), _>(PRELUDE).catch(&ctx).map_err(|e| e.to_string())?;
            ctx.eval::<(), _>(source).catch(&ctx).map_err(|e| e.to_string())?;
            let start: Function = g.get("__run").catch(&ctx).map_err(|e| e.to_string())?;
            let p: Promise = start.call((args,)).catch(&ctx).map_err(|e| e.to_string())?;
            p.into_future::<String>().await.catch(&ctx).map_err(|e| e.to_string())
        };
        inner.await.map_err(|e: String| Error::Plugin(e))
    }).await.unwrap_or_else(|e| Err(Error::Plugin(e.to_string())));
    if Instant::now() > deadline { return Err(Error::Timeout) }
    let list: Vec<Value> = serde_json::from_str(&out?)?;
    Ok(list.iter().filter_map(convert).collect())
}

fn convert(v: &Value) -> Option<Stream> {
    let s = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
    let headers = |v: &Value| v.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.into()))).collect::<HashMap<String, String>>();
    let (url, info_hash) = (s("url").filter(|u| u.starts_with("http")), s("infoHash"));
    if url.is_none() && info_hash.is_none() { return None }
    let details = [s("title"), s("quality"), s("size"), s("language")].into_iter().flatten().collect::<Vec<_>>().join("\n");
    Some(Stream {
        name: s("name").or_else(|| s("provider")),
        title: Some(details),
        url, info_hash,
        subtitles: v["subtitles"].as_array().into_iter().flatten().filter_map(|x| Some(Subtitle {
            id: None, url: x["url"].as_str()?.into(), lang: x["language"].as_str().or(x["lang"].as_str()).unwrap_or("").into(),
        })).collect(),
        behavior_hints: Hints { proxy_headers: ProxyHeaders { request: headers(&v["headers"]) }, ..Default::default() },
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::mock;

    fn q() -> Query { Query { tmdb_id: "603".into(), series: true, season: Some(1), episode: Some(2) } }
    async fn go(code: &str, l: Limits) -> Result<Vec<Stream>> { run(&http::sandboxed_client().unwrap(), code, &q(), l).await }

    #[tokio::test(flavor = "multi_thread")]
    async fn passes_arguments_and_converts() {
        let s = go(r#"module.exports.getStreams = async (id, type, s, e) => {
            await new Promise(r => setTimeout(r, 5));
            return [{ name: "P", title: `${id} ${type} ${s}x${e} Latino`, url: "https://x/v.m3u8", quality: "1080p", headers: { Referer: "https://x" } }, { title: "sin url" }];
        }"#, Limits::default()).await.unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].title.as_deref(), Some("603 tv 1x2 Latino\n1080p"));
        assert_eq!(s[0].behavior_hints.proxy_headers.request["Referer"], "https://x");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stops_infinite_loop_and_memory() {
        let l = Limits { time: Duration::from_millis(400), memory: 16 << 20, ..Default::default() };
        let t = Instant::now();
        assert!(matches!(go("module.exports.getStreams = () => { while (true) {} }", l).await, Err(Error::Timeout)));
        assert!(t.elapsed() < Duration::from_secs(3));
        assert!(go("module.exports.getStreams = () => { const a = []; while (true) a.push('x'.repeat(1e5) + a.length) }", l).await.is_err());
        assert!(go("module.exports.getStreams = () => new Promise(() => {})", l).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cannot_reach_local_network() {
        let (base, log) = mock::serve(|_, _| (200, "{}".into())).await;
        let code = format!("module.exports.getStreams = async () => {{ try {{ await fetch('{base}/x'); return [{{url:'http://mal'}}] }} catch (e) {{ return [] }} }}");
        assert!(go(&code, Limits::default()).await.unwrap().is_empty());
        assert!(log.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reports_errors() {
        assert!(matches!(go("throw new Error('roto')", Limits::default()).await, Err(Error::Plugin(m)) if m.contains("roto")));
        assert!(matches!(go("", Limits::default()).await, Err(Error::Plugin(m)) if m.contains("getStreams")));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn libraries() {
        let s = go(r#"const cheerio = require('cheerio-without-node-native'), C = require('crypto-js');
            module.exports.getStreams = async () => {
                const $ = cheerio.load('<ul><li class="a"><a href="/x">Castellano</a></li><li><a href="/y">Latino</a></li></ul>');
                const links = $('li a').map((i, e) => $(e).text() + $(e).attr('href')).get();
                const coded = C.AES.encrypt('ñandú', 'clave').toString();
                const id = crypto.randomUUID();
                return [{ url: 'https://ok', title: [...links, $('li.a').next().find('a').attr('href'), C.MD5('hola').toString(), C.AES.decrypt(coded, 'clave').toString(C.enc.Utf8), id.length, CryptoJS === C].join('|') }];
            }"#, Limits::default()).await.unwrap();
        assert_eq!(s[0].title.as_deref(), Some("Castellano/x|Latino/y|/y|4d186321c1a7f0f354b297e8914ab240|ñandú|36|true"));
        assert!(matches!(go("require('fs')", Limits::default()).await, Err(Error::Plugin(m)) if m.contains("fs")));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn web_helpers() {
        let s = go(r#"const { URL: U } = globalThis;
            function getStreams() {
                const u = new U('/a/b?x=1&y=%C3%B1', 'https://h.com:8/z');
                const p = new URLSearchParams({ q: 'a b', r: 'ñ' });
                return [{ url: 'https://ok', title: [u.host, u.pathname, u.searchParams.get('y'), p, atob(btoa('hola')), new TextDecoder().decode(new TextEncoder().encode('ñ€'))].join('|') }];
            }
            module.exports = { getStreams };"#, Limits::default()).await.unwrap();
        assert_eq!(s[0].title.as_deref(), Some("h.com:8|/a/b|ñ|q=a+b&r=%C3%B1|hola|ñ€"));
    }
}
