//! Descarga, caché en disco y reducción de carátulas fuera del hilo de la interfaz.
use lumbra_core::{Error, Result, http};
use sha2::{Digest, Sha256};
use slint::{Rgb8Pixel, SharedPixelBuffer};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::sync::Semaphore;

const MAX_DISK: u64 = 250 << 20;

pub struct Images { http: reqwest::Client, dir: PathBuf, slots: Semaphore }

impl Images {
    pub fn new(http: reqwest::Client, dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self { http, dir, slots: Semaphore::new(6) }
    }

    /// Imagen recortada al tamaño pedido, en píxeles.
    pub async fn load(&self, url: &str, w: u32, h: u32) -> Result<SharedPixelBuffer<Rgb8Pixel>> {
        let _slot = self.slots.acquire().await.map_err(|_| Error::Timeout)?;
        let name: String = Sha256::digest(url.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect();
        let path = self.dir.join(name);
        let (bytes, fresh) = match tokio::fs::read(&path).await {
            Ok(b) => (b, false),
            Err(_) => {
                let r = self.http.get(url).send().await?;
                if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
                (http::read_limited(r, 12 << 20).await?, true)
            }
        };
        let (bytes, out) = tokio::task::spawn_blocking(move || { let out = decode(&bytes, w, h); (bytes, out) }).await.map_err(|e| Error::Data(e.to_string()))?;
        let out = out?;
        if fresh { let _ = tokio::fs::write(&path, bytes).await; }
        Ok(out)
    }

    /// Borra lo más antiguo si la caché pasa del límite.
    pub fn prune(dir: &Path) {
        let mut files: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten()
            .filter_map(|e| { let m = e.metadata().ok()?; m.is_file().then(|| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path())) }).collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        for (_, size, path) in files {
            if total <= MAX_DISK { break }
            if std::fs::remove_file(path).is_ok() { total -= size }
        }
    }
}

fn decode(bytes: &[u8], w: u32, h: u32) -> Result<SharedPixelBuffer<Rgb8Pixel>> {
    let bad = |e: &dyn std::fmt::Display| Error::Data(e.to_string());
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| bad(&e))?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(8000), Some(8000), Some(160 << 20));
    reader.limits(limits);
    let img = reader.decode().map_err(|e| bad(&e))?;
    let scale = (w as f32 / img.width() as f32).max(h as f32 / img.height() as f32);
    // Nunca se amplía: solo ocuparía más memoria.
    let img = if scale < 1.0 {
        let (nw, nh) = ((img.width() as f32 * scale).ceil() as u32, (img.height() as f32 * scale).ceil() as u32);
        img.thumbnail_exact(nw.max(1), nh.max(1))
    } else { img };
    let rgb = img.into_rgb8();
    Ok(SharedPixelBuffer::clone_from_slice(rgb.as_raw(), rgb.width(), rgb.height()))
}

pub const TIMEOUT: Duration = Duration::from_secs(20);

#[cfg(test)]
mod tests {
    #[test]
    fn shrinks_and_rejects_garbage() {
        let mut png = Vec::new();
        image::DynamicImage::new_rgb8(800, 1200).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = super::decode(&png, 200, 300).unwrap();
        assert_eq!((out.width(), out.height()), (200, 300));
        assert!(super::decode(b"no soy una imagen", 10, 10).is_err());
    }
}
