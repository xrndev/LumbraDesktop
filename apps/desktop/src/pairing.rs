//! Pasar lo de este equipo a otro de la misma red, con un código QR o escrito a mano.
use crate::account::shared_keys;
use crate::app::{App, data_dir};
use crate::{settings, *};
use lumbra_core::addon::Manifest;
use lumbra_core::{Error, transfer};
use serde_json::Value;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::rc::Rc;

/// Negro sobre blanco, con su margen: las cámaras fallan más con los colores al revés.
fn picture(text: &str) -> Option<Image> {
    let code = qrcode::QrCode::new(text).ok()?;
    let (n, dots) = (code.width(), code.to_colors());
    let (zoom, edge) = (10, 3);
    let side = (n + 2 * edge) * zoom;
    let mut b = SharedPixelBuffer::<Rgba8Pixel>::new(side as u32, side as u32);
    for (i, p) in b.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % side) / zoom, (i / side) / zoom);
        let dark = x >= edge && y >= edge && x < n + edge && y < n + edge && dots[(y - edge) * n + x - edge] == qrcode::Color::Dark;
        let v = if dark { 0 } else { 255 };
        *p = Rgba8Pixel { r: v, g: v, b: v, a: 255 };
    }
    Some(Image::from_rgba8(b))
}
fn rows<'a>(copy: &'a Value, table: &str) -> impl Iterator<Item = &'a Value> { copy[table].as_array().into_iter().flatten() }
fn plugins(copy: &Value) -> Vec<crate::app::PluginRepo> {
    rows(copy, "setting").find(|s| s["profile"] == 1 && s["key"] == "plugins").and_then(|s| serde_json::from_str(s["value"].as_str()?).ok()).unwrap_or_default()
}

impl App {
    pub fn give_copy(self: &Rc<Self>) {
        let store = self.store.clone();
        self.ui.global::<Pair>().set_linking(false);
        self.offer(async move {
            tokio::task::spawn_blocking(move || {
                let keys: serde_json::Map<_, _> = shared_keys().filter_map(|n| Some((n.to_string(), settings::secret(n)?.into()))).collect();
                Ok::<_, Error>(serde_json::json!({ "copy": store.export()?, "keys": keys }).to_string().into_bytes())
            }).await.map_err(|e| Error::Storage(e.to_string()))?
        }, |a| a.say(a.ui.global::<Str>().get_give_done()));
    }
    /// Enseña el código mientras el panel siga abierto. `done`: otro aparato se ha llevado los datos.
    pub fn offer(self: &Rc<Self>, data: impl Future<Output = Result<Vec<u8>, Error>> + Send + 'static, done: impl FnOnce(&Rc<App>) + Send + 'static) {
        self.task(async move { transfer::Offer::new(data.await?).await }, |a, r| match r {
            Ok(offer) => {
                let (stop, stopped) = tokio::sync::oneshot::channel();
                let code = offer.code.clone();
                a.st.borrow_mut().giving = Some((code.clone(), stop));
                let g = a.ui.global::<Pair>();
                g.set_code(code.as_str().into());
                g.set_qr(picture(&transfer::to_qr(&code)).unwrap_or_default());
                g.set_step(0);
                g.set_open(true);
                a.task(async move { tokio::select! { r = offer.wait() => Some(r), _ = stopped => None } }, move |a, r| {
                    let mine = a.st.borrow().giving.as_ref().is_some_and(|g| g.0 == code);
                    if !mine { return }
                    a.close_pair();
                    if let Some(Ok(())) = r { done(a) }
                });
            }
            Err(e) => a.say(e.to_string().into()),
        });
    }
    pub fn close_pair(&self) {
        let mut st = self.st.borrow_mut();
        st.giving = None;
        st.arrived = None;
        drop(st);
        self.ui.global::<Pair>().set_open(false);
    }
    pub fn open_take(&self) {
        let g = self.ui.global::<Pair>();
        g.set_busy(false);
        g.set_linking(false);
        g.set_step(1);
        g.set_open(true);
    }
    /// Lo que ha leído la cámara.
    pub fn scanned(self: &Rc<Self>, text: &str) { if let Some(code) = transfer::from_qr(text) { self.open_take(); self.take_copy(code) } }
    pub fn take_copy(self: &Rc<Self>, code: String) {
        let g = self.ui.global::<Pair>();
        if code.trim().is_empty() || g.get_busy() { return }
        g.set_busy(true);
        self.task(async move { Ok::<Value, Error>(serde_json::from_slice(&transfer::take(&code).await?)?) }, |a, r| {
            let (t, g) = (a.ui.global::<Str>(), a.ui.global::<Pair>());
            g.set_busy(false);
            // Lo ha cerrado mientras llegaba.
            if !g.get_open() || g.get_step() != 1 { return }
            match r {
                Ok(all) => {
                    if let Some(p) = crate::remote::peer_in(&all) { a.close_pair(); a.learn_device(p); return }
                    let copy = &all["copy"];
                    g.set_addons((rows(copy, "addon").count() + plugins(copy).len()) as i32);
                    g.set_keys(shared_keys().filter(|n| all["keys"][n].is_string()).count() as i32);
                    g.set_profiles(rows(copy, "profile").count() as i32);
                    a.st.borrow_mut().arrived = Some(all);
                    g.set_step(2);
                }
                Err(Error::Unauthorized) => a.say(t.get_take_bad()),
                Err(Error::Network(_) | Error::Timeout) => a.say(t.get_take_net()),
                Err(e) => a.say(e.to_string().into()),
            }
        });
    }
    /// `all`: sustituye todo lo de aquí. Si no, solo añade los addons, plugins y claves que falten.
    pub fn apply_copy(self: &Rc<Self>, all: bool) {
        let Some(data) = self.st.borrow_mut().arrived.take() else { return };
        self.close_pair();
        // Solo las claves conocidas: el nombre no lo decide el otro equipo.
        let ok = shared_keys().filter_map(|n| Some((n, data["keys"][n].as_str()?))).fold(true, |ok, (n, v)| self.save_secret(n, v) && ok);
        if !ok { self.say(self.ui.global::<Str>().get_key_unsaved()) }
        if !all { self.add_copy(&data["copy"]); if ok { self.say(self.ui.global::<Str>().get_take_done()) } return }
        let store = self.store.clone();
        self.task(async move {
            tokio::task::spawn_blocking(move || {
                store.snapshot(&data_dir().join("antes-de-restaurar.db"))?;
                store.import(&data["copy"])
            }).await.map_err(|e| Error::Storage(e.to_string()))?
        }, |a, r| match r { Ok(()) => { a.finish_guide(); a.reload_everything() } Err(e) => a.say(e.to_string().into()) });
    }
    fn add_copy(self: &Rc<Self>, copy: &Value) {
        let known: Vec<String> = self.st.borrow().addons.iter().map(|a| a.url.clone()).collect();
        for r in rows(copy, "addon") {
            let (Some(url), Some(m)) = (r["url"].as_str(), r["manifest"].as_str().and_then(|m| serde_json::from_str::<Manifest>(m).ok())) else { continue };
            if known.iter().any(|k| k == url) || !url.starts_with("http") { continue }
            let _ = self.store.save_addon(url, &m);
            if r["enabled"] == 0 { let _ = self.store.enable_addon(url, false); }
        }
        {
            let mut st = self.st.borrow_mut();
            for p in plugins(copy) { if !st.plugins.iter().any(|x| x.url == p.url) { st.plugins.push(p) } }
        }
        self.save_plugins();
        self.reload_addons();
        self.show_addons();
        // En la guía ya solo queda ver lo que ha llegado y empezar.
        self.ui.global::<Welcome>().set_step(2);
        if self.page() == Page::Settings { self.show_settings() }
        self.load_home();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_picture_has_a_white_edge() {
        let i = super::picture("LUMBRA:ABCDEFGHJKMN").unwrap();
        // Versión 1 o 2 del código, más tres cuadros a cada lado.
        assert!([270, 310].contains(&i.size().width));
        assert_eq!(i.to_rgba8().unwrap().as_slice()[0].r, 255);
    }
}
