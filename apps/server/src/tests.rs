use crate::accounts::Token;
use crate::sync::{Change, Pull};
use crate::{App, Server, db, mail, router};
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn server() -> App { Arc::new(Server { db: db::Db::open(":memory:").unwrap(), limits: Default::default(), rooms: Default::default(), mail: mail::Mail::Kept(Default::default()), hashing: tokio::sync::Semaphore::new(3) }) }
async fn call(app: &App, method: &str, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
    let q = Request::builder().method(method).uri(path).header("content-type", "application/json").header("authorization", format!("Bearer {token}")).body(Body::from(body.to_string())).unwrap();
    let r = router(app.clone()).oneshot(q).await.unwrap();
    let s = r.status();
    (s, serde_json::from_slice(&to_bytes(r.into_body(), 9 << 20).await.unwrap()).unwrap_or(Value::Null))
}
async fn mailed(app: &App) -> String {
    for _ in 0..200 {
        if let mail::Mail::Kept(all) = &app.mail && let Some(m) = all.lock().unwrap().pop() { return m.1 }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("no ha llegado ningún correo")
}
fn token(v: Value) -> String { serde_json::from_value::<Token>(v).unwrap().token }
async fn join(app: &App, email: &str) -> String {
    assert_eq!(call(app, "POST", "/v1/register", "", json!({ "email": email, "auth": A })).await.0, StatusCode::NO_CONTENT);
    let code = mailed(app).await;
    token(call(app, "POST", "/v1/confirm", "", json!({ "email": email, "code": code, "device": "PC" })).await.1)
}
fn change(key: &str, updated: i64, body: &str) -> Change { Change { kind: "library".into(), key: key.into(), updated, deleted: false, body: body.into() } }
async fn sync(app: &App, t: &str, cursor: i64, changes: &[Change]) -> Pull {
    let (s, v) = call(app, "POST", "/v1/sync", t, json!({ "cursor": cursor, "changes": changes })).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    serde_json::from_value(v).unwrap()
}

#[tokio::test]
async fn account_from_start_to_end() {
    let app = server();
    let t = join(&app, " Ana@Correo.es ").await;
    // El mismo correo otra vez: contesta igual, pero solo avisa a su dueño.
    assert_eq!(call(&app, "POST", "/v1/register", "", json!({ "email": "ana@correo.es", "auth": B })).await.0, StatusCode::NO_CONTENT);
    assert_eq!(mailed(&app).await, "existe");
    assert_eq!(call(&app, "POST", "/v1/login", "", json!({ "email": "ana@correo.es", "auth": B })).await, (StatusCode::FORBIDDEN, json!({ "error": "credenciales" })));
    assert_eq!(call(&app, "POST", "/v1/login", "", json!({ "email": "nadie@correo.es", "auth": A })).await.0, StatusCode::FORBIDDEN);
    let t2 = token(call(&app, "POST", "/v1/login", "", json!({ "email": "ana@correo.es", "auth": A })).await.1);

    let secret = Change { kind: "secret".into(), ..change("torbox", 5, "cifrado") };
    sync(&app, &t, 0, &[change("m/1", 5, "x"), secret]).await;
    // Al cambiar la contraseña salen los demás y se va lo cifrado con la vieja.
    assert_eq!(call(&app, "POST", "/v1/password", &t2, json!({ "auth": B, "new": B })).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(&app, "POST", "/v1/password", &t2, json!({ "auth": A, "new": B })).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&app, "POST", "/v1/sync", &t, json!({ "cursor": 0 })).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(sync(&app, &t2, 0, &[]).await.changes, [change("m/1", 5, "x")]);

    // Recuperación: un código malo no vale, el bueno sirve una sola vez.
    call(&app, "POST", "/v1/forgot", "", json!({ "email": "ana@correo.es" })).await;
    let code = mailed(&app).await;
    let bad = if code == "000000" { "000001" } else { "000000" };
    let reset = |code: &str| json!({ "email": "ana@correo.es", "auth": A, "code": code });
    assert_eq!(call(&app, "POST", "/v1/reset", "", reset(bad)).await.0, StatusCode::BAD_REQUEST);
    let t3 = token(call(&app, "POST", "/v1/reset", "", reset(&code)).await.1);
    assert_eq!(call(&app, "POST", "/v1/reset", "", reset(&code)).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&app, "POST", "/v1/sync", &t2, json!({ "cursor": 0 })).await.0, StatusCode::UNAUTHORIZED);

    assert_eq!(call(&app, "DELETE", "/v1/account", &t3, json!({ "auth": B })).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(&app, "DELETE", "/v1/account", &t3, json!({ "auth": A })).await.0, StatusCode::NO_CONTENT);
    let left: i64 = app.db.run(|c| Ok(c.query_row("SELECT (SELECT COUNT(*) FROM record) + (SELECT COUNT(*) FROM session) + (SELECT COUNT(*) FROM account)", [], |r| r.get(0))?)).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn codes_and_passwords_cannot_be_guessed() {
    let app = server();
    call(&app, "POST", "/v1/register", "", json!({ "email": "a@b.es", "auth": A })).await;
    let code = mailed(&app).await;
    let bad = if code == "000000" { "000001" } else { "000000" };
    for _ in 0..5 { assert_eq!(call(&app, "POST", "/v1/confirm", "", json!({ "email": "a@b.es", "code": bad })).await.0, StatusCode::BAD_REQUEST); }
    // Gastados los intentos, ni el bueno.
    assert_eq!(call(&app, "POST", "/v1/confirm", "", json!({ "email": "a@b.es", "code": code })).await.0, StatusCode::BAD_REQUEST);
    let mut last = StatusCode::OK;
    for _ in 0..21 { last = call(&app, "POST", "/v1/login", "", json!({ "email": "a@b.es", "auth": A })).await.0; }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    for wrong in [json!({ "email": "sin-arroba", "auth": A }), json!({ "email": "a@b.es", "auth": "corta" })] { assert_eq!(call(&app, "POST", "/v1/register", "", wrong).await.0, StatusCode::BAD_REQUEST); }
}

#[tokio::test]
async fn newest_wins_and_accounts_are_apart() {
    let app = server();
    let (ana, luis) = (join(&app, "ana@correo.es").await, join(&app, "luis@correo.es").await);
    let first = sync(&app, &ana, 0, &[change("m/1", 10, "viejo"), change("m/2", 10, "otro")]).await;
    assert!(!first.reset && !first.more);
    sync(&app, &ana, first.cursor, &[change("m/1", 20, "nuevo")]).await;
    // Llega tarde un cambio anterior: no pisa.
    let p = sync(&app, &ana, first.cursor, &[change("m/1", 15, "tarde")]).await;
    assert_eq!(p.changes, [change("m/1", 20, "nuevo")]);
    // Borrar deja constancia, para que se borre también en los demás.
    let p = sync(&app, &ana, p.cursor, &[Change { deleted: true, ..change("m/2", 30, "resto") }]).await;
    assert_eq!(p.changes, [Change { deleted: true, ..change("m/2", 30, "") }]);
    // Un reloj adelantado se queda en la hora del servidor.
    let p = sync(&app, &ana, p.cursor, &[change("m/3", i64::MAX, "futuro")]).await;
    assert!(p.changes[0].updated <= db::now());
    let l = sync(&app, &luis, 0, &[]).await;
    assert!(l.changes.is_empty() && !l.reset);
    assert!(sync(&app, &luis, 99, &[]).await.reset);
    assert_eq!(call(&app, "POST", "/v1/sync", &ana, json!({ "cursor": 0, "changes": [{ "kind": "raro", "key": "a", "updated": 1 }] })).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn sends_everything_in_pages() {
    let app = server();
    let t = join(&app, "ana@correo.es").await;
    let all: Vec<Change> = (0..2300).map(|i| change(&format!("m/{i}"), 5, "x")).collect();
    sync(&app, &t, 0, &all).await;
    let (mut cursor, mut n) = (0, 0);
    loop {
        let p = sync(&app, &t, cursor, &[]).await;
        (cursor, n) = (p.cursor, n + p.changes.len());
        if !p.more { break }
    }
    assert_eq!(n, 2300);
}

#[test]
fn daily_copies() {
    let dir = std::env::temp_dir().join(format!("lumbra-copias-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("copia-1.db"), "vieja").unwrap();
    let mut c = rusqlite::Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE x(a); INSERT INTO x VALUES (7);").unwrap();
    crate::db::backup(&mut c, &dir).unwrap();
    crate::db::backup(&mut c, &dir).unwrap();
    let all: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.path()).collect();
    assert_eq!(all.len(), 1);
    assert_eq!(rusqlite::Connection::open(&all[0]).unwrap().query_row("SELECT a FROM x", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn rooms_share_the_last_state() {
    let app = server();
    let room = |who: &str, more: Value| { let mut q = json!({ "room": A, "who": who.repeat(32), "name": who }); q.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); q };
    let ask = async |q: Value| call(&app, "POST", "/v1/room", "", q).await;
    // Sin crearla no existe.
    assert_eq!(ask(room("1", json!({}))).await, (StatusCode::BAD_REQUEST, json!({ "error": "sala" })));
    assert_eq!(ask(room("1", json!({ "create": true }))).await.1["people"], json!(["1"]));
    let two = ask(room("2", json!({}))).await.1;
    assert_eq!(two["people"], json!(["1", "2"]));
    // Quien espera se entera en cuanto otro cambia algo.
    let start = std::time::Instant::now();
    let (heard, sent) = tokio::join!(ask(room("2", json!({ "seen": two["stamp"] }))), async { tokio::time::sleep(std::time::Duration::from_millis(60)).await; ask(room("1", json!({ "body": "hola" }))).await });
    assert_eq!((heard.1["body"].as_str(), heard.1["version"].as_u64(), sent.0), (Some("hola"), Some(1), StatusCode::OK));
    assert!(start.elapsed().as_secs() < 5);
    assert_eq!(ask(room("1", json!({ "body": "x".repeat(9000) }))).await.0, StatusCode::BAD_REQUEST);
    ask(room("1", json!({ "leave": true }))).await;
    assert_eq!(ask(room("2", json!({ "seen": 1 }))).await.1["people"], json!(["2"]));
    // Sin nadie, desaparece.
    ask(room("2", json!({ "leave": true }))).await;
    assert_eq!(ask(room("2", json!({}))).await.0, StatusCode::BAD_REQUEST);
}
