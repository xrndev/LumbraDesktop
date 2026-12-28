//! Cuenta de Lumbra en la aplicación: entrar, crearla y mantener los aparatos al día.
use crate::account::shared_keys;
use crate::app::App;
use crate::settings::{self, Key};
use crate::*;
use lumbra_core::sync::{self, Client, Keys, State};
use lumbra_core::{Error, time};
use slint::{ComponentHandle, SharedString, TimerMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Servidor de cuentas, fijado al compilar. Sin él, la aplicación no enseña nada de esto.
const SERVER: Option<&str> = option_env!("LUMBRA_CUENTAS");
pub fn server() -> Option<String> {
    #[cfg(feature = "guion")]
    if let Ok(s) = std::env::var("LUMBRA_CUENTAS") { return Some(s) }
    SERVER.filter(|s| !s.is_empty()).map(Into::into)
}
const TOKEN: &str = "cuenta-pase";
const CIPHER: &str = "cuenta-cifrado";
/// Cada cuánto se mira si hay algo que enviar, y cada cuánto se pregunta por lo de los demás.
const LOOK: Duration = Duration::from_secs(20);
const PULL: i64 = 300;
const MIN_PASSWORD: usize = 10;

/// Pantallas del panel de cuenta; los números son los de `AccountPanel`.
mod step { pub const LOGIN: i32 = 0; pub const REGISTER: i32 = 1; pub const CONFIRM: i32 = 2; pub const FORGOT: i32 = 3; pub const RESET: i32 = 4; pub const PASSWORD: i32 = 5; pub const DELETE: i32 = 6; }

#[derive(Default)]
pub struct Cloud {
    clock: slint::Timer, busy: Cell<bool>, again: Cell<bool>,
    /// Último fallo de la sincronización, para enseñarlo en Ajustes.
    trouble: RefCell<SharedString>,
    /// Correo y claves mientras se espera al código.
    email: RefCell<String>, keys: RefCell<Option<Keys>>,
}
fn session() -> Option<(String, [u8; 32])> { Some((settings::secret(TOKEN)?, sync::from_hex(&settings::secret(CIPHER)?)?)) }
fn device() -> String { if cfg!(target_os = "android") { "Android".into() } else { std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()) } }
fn names() -> Vec<&'static str> { shared_keys().collect() }

impl App {
    pub fn has_account(&self) -> bool { settings::secret(TOKEN).is_some() }
    fn client(&self) -> Option<Client> { Some(Client::new(self.http.clone(), &server()?)) }

    pub fn start_cloud(self: &Rc<Self>) {
        if server().is_none() { return }
        self.ui.global::<Account>().set_available(true);
        self.show_user();
        self.cloud.clock.start(TimerMode::Repeated, LOOK, || crate::app::with(|a| {
            if a.store.is_pending() || time::now() - a.store.account().last > PULL { a.sync_account() }
        }));
        self.sync_account();
    }
    /// Envía y trae lo que falte. Si ya hay una en marcha, se repite al terminar.
    pub fn sync_account(self: &Rc<Self>) {
        let (Some(client), Some((token, key))) = (self.client(), session()) else { return };
        if self.cloud.busy.replace(true) { self.cloud.again.set(true); return }
        let store = self.store.clone();
        self.task(async move { client.sync(&store, &token, &key, &names(), &|n| settings::secret(n)).await }, |a, r| {
            a.cloud.busy.set(false);
            // Ha salido de la cuenta mientras tanto.
            if !a.has_account() { return }
            let t = a.ui.global::<Str>();
            let trouble = match r {
                Ok(done) => {
                    for s in &done.secrets { let _ = settings::set_secret(&s.name, &s.value); }
                    if done.changed || !done.secrets.is_empty() { a.refresh_all() }
                    SharedString::default()
                }
                Err(Error::Unauthorized) => { a.forget_session(); a.say(t.get_account_lost()); t.get_account_lost() }
                Err(e) => { eprintln!("cuenta: {e}"); a.account_error(&e) }
            };
            *a.cloud.trouble.borrow_mut() = trouble;
            if a.page() == Page::Settings { a.show_settings() }
            if a.cloud.again.replace(false) { a.sync_account() }
        });
    }
    /// Ha llegado algo de otro aparato: se vuelve a leer sin sacar al usuario de donde está.
    fn refresh_all(self: &Rc<Self>) {
        let profiles = self.store.profiles().unwrap_or_default();
        let gone = !profiles.iter().any(|p| p.id == self.st.borrow().profile);
        {
            let mut st = self.st.borrow_mut();
            let get = |k: &str| self.store.setting::<serde_json::Value>(1, k).ok().flatten().unwrap_or_default();
            st.addons = self.store.addons().unwrap_or_default();
            st.plugins = serde_json::from_value(get("plugins")).unwrap_or_default();
            st.learned = serde_json::from_value(get("learned-spanish")).unwrap_or_default();
            st.marked = serde_json::from_value(get("marked-spanish")).unwrap_or_default();
            if gone { st.profile = 1; st.locked = true }
        }
        if gone { self.load_profile(); if self.page() != Page::Player { self.go(Page::Profiles) } return }
        self.reload_settings();
        match self.page() {
            Page::Home => self.load_home(),
            Page::Library => self.load_library(),
            Page::Profiles => self.show_profiles(),
            Page::Addons => self.show_addons(),
            Page::Details => self.show_detail(),
            _ => {}
        }
    }

    // ---- Ajustes ----
    /// Correo de la cuenta, para "Más".
    pub fn show_user(&self) { self.ui.global::<Account>().set_user(if self.has_account() { self.store.account().email.into() } else { "".into() }) }
    /// Desde "Más": entrar, o los ajustes de la cuenta.
    pub fn show_account(self: &Rc<Self>) { if self.has_account() { self.enter_section(Page::Settings) } else { self.open_account(step::LOGIN) } }
    /// Texto de la fila de la cuenta: cuándo se sincronizó o qué falla.
    pub fn account_status(&self) -> SharedString {
        let t = self.ui.global::<Str>();
        if self.cloud.busy.get() { return t.get_syncing() }
        let trouble = self.cloud.trouble.borrow().clone();
        if !trouble.is_empty() { return trouble }
        match self.store.account().last { 0 => t.get_syncing(), n => match (time::now() - n) / 60 { 0 => t.get_synced_now(), m if m < 60 => format!("{m} min").into(), m => format!("{} h", m / 60).into() } }
    }
    pub fn account_action(self: &Rc<Self>, key: Key) {
        match key {
            Key::Account if self.has_account() => self.sync_account(),
            Key::Account => self.open_account(step::LOGIN),
            Key::Password => self.open_account(step::PASSWORD),
            Key::Delete => self.open_account(step::DELETE),
            Key::Logout => {
                if let (Some(c), Some((token, _))) = (self.client(), session()) { self.task(async move { c.logout(&token).await }, |_, r| if let Err(e) = r { eprintln!("salir: {e}") }) }
                self.forget_session();
            }
            _ => {}
        }
    }
    /// Los datos se quedan en el aparato; solo deja de sincronizarse.
    fn forget_session(&self) {
        let _ = settings::set_secret(TOKEN, "");
        let _ = settings::set_secret(CIPHER, "");
        self.cloud.again.set(false);
        self.cloud.trouble.take();
    }
    /// Guarda una clave y la apunta para los demás aparatos.
    pub fn save_secret(&self, name: &str, value: &str) -> bool {
        let ok = settings::set_secret(name, value).is_ok();
        if ok { let _ = self.store.touch_secret(name); }
        ok
    }

    // ---- Panel ----
    fn open_account(&self, to: i32) {
        let g = self.ui.global::<Account>();
        g.set_email(self.store.account().email.into());
        g.set_error("".into());
        g.set_busy(false);
        g.set_step(to);
        g.set_open(true);
    }
    fn account_error(&self, e: &Error) -> SharedString {
        let t = self.ui.global::<Str>();
        match e {
            Error::Service(c) => match c.as_str() {
                "credenciales" => t.get_account_bad(), "codigo" => t.get_account_code(), "correo" => t.get_account_mail(), "espera" => t.get_account_wait(), "lleno" => t.get_account_full(), _ => t.get_account_server(),
            },
            Error::Network(_) | Error::Timeout => t.get_account_offline(),
            _ => t.get_account_server(),
        }
    }
    /// Hace el paso y deja el panel en el siguiente, o enseña qué ha fallado.
    pub fn submit_account(self: &Rc<Self>, now: i32, first: &str, second: &str) {
        let (g, t) = (self.ui.global::<Account>(), self.ui.global::<Str>());
        let Some(client) = self.client() else { return };
        if g.get_busy() { return }
        let (first, second) = (first.trim().to_string(), second.to_string());
        let writes_new = matches!(now, step::REGISTER | step::RESET | step::PASSWORD);
        if writes_new && second.chars().count() < MIN_PASSWORD { g.set_error(t.get_account_short()); return }
        if matches!(now, step::LOGIN | step::REGISTER | step::FORGOT) { *self.cloud.email.borrow_mut() = first.to_lowercase(); }
        if matches!(now, step::PASSWORD | step::DELETE) { *self.cloud.email.borrow_mut() = self.store.account().email; }
        let email = self.cloud.email.borrow().clone();
        let lang = self.st.borrow().settings.language.clone();
        let kept = self.cloud.keys.borrow().clone();
        let token = session().map(|s| s.0).unwrap_or_default();
        g.set_error("".into());
        g.set_busy(true);
        self.task(async move {
            // Calcular las claves cuesta cerca de un segundo.
            let derive = |pass: String| { let e = email.clone(); async move { tokio::task::spawn_blocking(move || sync::keys(&e, &pass)).await.map_err(|e| Error::Storage(e.to_string())) } };
            let device = device();
            Ok::<_, Error>(match now {
                step::LOGIN => { let k = derive(second).await?; (Some(client.login(&email, &k, &device).await?), Some(k)) }
                step::REGISTER => { let k = derive(second).await?; client.register(&email, &k, &lang).await?; (None, Some(k)) }
                step::CONFIRM => (Some(client.confirm(&email, &first, &device).await?), kept),
                step::FORGOT => { client.forgot(&email, &lang).await?; (None, None) }
                step::RESET => { let k = derive(second).await?; (Some(client.reset(&email, &k, &first, &device).await?), Some(k)) }
                step::PASSWORD => { let (old, new) = (derive(first).await?, derive(second).await?); client.password(&token, &old, &new).await?; (None, Some(new)) }
                _ => { client.remove(&token, &derive(first).await?).await?; (None, None) }
            })
        }, move |a, r| {
            let (g, t) = (a.ui.global::<Account>(), a.ui.global::<Str>());
            g.set_busy(false);
            let (token, keys) = match r {
                Ok(v) => v,
                Err(Error::Unauthorized) => { a.forget_session(); g.set_open(false); a.say(t.get_account_lost()); a.show_settings(); return }
                Err(e) => { g.set_error(a.account_error(&e)); return }
            };
            match now {
                step::REGISTER => { *a.cloud.keys.borrow_mut() = keys; g.set_step(step::CONFIRM); return }
                step::FORGOT => { g.set_step(step::RESET); return }
                step::DELETE => { a.forget_session(); let _ = a.store.set_account(&State::default()); a.say(t.get_account_deleted()) }
                step::PASSWORD => {
                    if let Some(k) = keys { let _ = settings::set_secret(CIPHER, &sync::hex(&k.cipher)); }
                    // Lo cifrado se vuelve a enviar con la contraseña nueva.
                    let have: Vec<&str> = names().into_iter().filter(|n| settings::secret(n).is_some()).collect();
                    let _ = a.store.touch_sealed(&have);
                    a.say(t.get_account_changed());
                    a.sync_account();
                }
                _ => {
                    let (Some(token), Some(k)) = (token, keys) else { g.set_error(t.get_account_server()); return };
                    let email = a.cloud.email.borrow().clone();
                    let first = a.store.account().email != email;
                    let saved = a.store.set_account(&State { email, joining: true, first, ..State::default() }).is_ok()
                        && settings::set_secret(CIPHER, &sync::hex(&k.cipher)).is_ok() && settings::set_secret(TOKEN, &token).is_ok();
                    if !saved { a.forget_session(); g.set_error(t.get_key_unsaved()); return }
                    a.cloud.keys.take();
                    a.say(t.get_account_in());
                    a.sync_account();
                }
            }
            g.set_open(false);
            a.show_settings();
        });
    }
}
