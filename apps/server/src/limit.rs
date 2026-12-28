//! Freno a quien prueba contraseñas o pide correos sin parar.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Limits(Mutex<HashMap<String, (u32, Instant)>>);

impl Limits {
    /// Cuenta un intento. Falso si ya ha gastado los suyos en esta ventana de tiempo.
    pub fn allow(&self, key: String, max: u32, window: Duration) -> bool {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let e = all.entry(key).or_insert((0, now + window));
        if now >= e.1 { *e = (0, now + window) }
        e.0 += 1;
        e.0 <= max
    }
    pub fn prune(&self) { self.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, e| e.1 > Instant::now()) }
}
