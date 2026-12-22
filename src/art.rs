//! Portadas: se cargan en segundo plano, de un archivo o de internet, y se
//! sueltan cuando dejan de verse.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui;
use lofty::file::TaggedFileExt;
use lofty::picture::PictureType;

/// Lado de la miniatura, en píxeles.
const SIZE: u32 = 192;
/// Lado de la portada grande.
const LARGE: u32 = 640;
/// Distingue a las portadas grandes en la caché.
const LARGE_PREFIX: &str = "large:";
/// Distingue a las desenfocadas, que sirven de fondo.
const BLUR_PREFIX: &str = "blur:";
/// Lado de la portada desenfocada: al ampliarla se suaviza todavía más.
const BLURRED: u32 = 64;
/// Al pasar de este número se sueltan las que no están a la vista.
const MAX_ENTRIES: usize = 300;
const WORKERS: usize = 4;

struct Entry {
    texture: Option<egui::TextureHandle>,
    used: Instant,
}

pub struct ArtCache {
    entries: HashMap<String, Entry>,
    requests: mpsc::Sender<String>,
    done: mpsc::Receiver<(String, egui::ColorImage)>,
}

impl ArtCache {
    pub fn new() -> Self {
        let (requests, pending) = mpsc::channel::<String>();
        let (done_tx, done) = mpsc::channel();
        let pending = Arc::new(Mutex::new(pending));
        for _ in 0..WORKERS {
            let (pending, done) = (pending.clone(), done_tx.clone());
            std::thread::spawn(move || {
                loop {
                    let Ok(key) = pending.lock().unwrap_or_else(PoisonError::into_inner).recv() else {
                        return;
                    };
                    if let Some(image) = image(&key)
                        && done.send((key, image)).is_err()
                    {
                        return;
                    }
                }
            });
        }
        Self { entries: HashMap::new(), requests, done }
    }

    /// Portada lista para pintar; si falta, la pide y devuelve `None`.
    pub fn get(&mut self, key: &str) -> Option<egui::TextureHandle> {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.used = Instant::now();
            return entry.texture.clone();
        }
        let _ = self.requests.send(key.to_owned());
        self.entries.insert(key.to_owned(), Entry { texture: None, used: Instant::now() });
        None
    }

    /// Portada en grande. Mientras carga, o si no existe, la miniatura.
    pub fn get_large(&mut self, key: &str) -> Option<egui::TextureHandle> {
        self.get(&format!("{LARGE_PREFIX}{key}")).or_else(|| self.get(key))
    }

    /// Portada desenfocada, para usarla de fondo.
    pub fn get_blurred(&mut self, key: &str) -> Option<egui::TextureHandle> {
        self.get(&format!("{BLUR_PREFIX}{key}"))
    }

    /// Olvida la portada de este archivo en todos sus tamaños, para volver a
    /// leerla la próxima vez que se pida.
    pub fn invalidate(&mut self, key: &str) {
        self.entries.remove(key);
        self.entries.remove(&format!("{LARGE_PREFIX}{key}"));
        self.entries.remove(&format!("{BLUR_PREFIX}{key}"));
    }

    /// Recibe las portadas terminadas. Llamar una vez por cuadro.
    pub fn poll(&mut self, ctx: &egui::Context) {
        for (key, image) in self.done.try_iter() {
            let texture = ctx.load_texture(&key, image, egui::TextureOptions::LINEAR);
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.texture = Some(texture);
            }
        }
        if self.entries.len() > MAX_ENTRIES {
            self.entries.retain(|_, e| e.used.elapsed() < Duration::from_secs(3));
        }
    }
}

/// Imagen original: descargada, embebida en el audio o en su carpeta.
pub fn load(key: &str) -> Option<Vec<u8>> {
    if key.starts_with("http") {
        let request = ureq::get(key).config().timeout_global(Some(Duration::from_secs(15))).build();
        return request.call().ok()?.body_mut().read_to_vec().ok();
    }
    let path = Path::new(key);
    let embedded = lofty::read_from_path(path).ok().and_then(|tagged| {
        let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
        let pictures = tag.pictures();
        let front = pictures.iter().find(|p| p.pic_type() == PictureType::CoverFront);
        Some(front.or(pictures.first())?.data().to_vec())
    });
    embedded.or_else(|| {
        ["cover.jpg", "folder.jpg", "cover.png"]
            .iter()
            .find_map(|name| std::fs::read(path.with_file_name(name)).ok())
    })
}

fn image(key: &str) -> Option<egui::ColorImage> {
    if let Some(key) = key.strip_prefix(BLUR_PREFIX) {
        let small = image::load_from_memory(&load(key)?).ok()?.thumbnail_exact(BLURRED, BLURRED);
        let soft = image::imageops::blur(&small.to_rgba8(), 5.0);
        let size = [BLURRED as usize; 2];
        return Some(egui::ColorImage::from_rgba_unmultiplied(size, soft.as_raw()));
    }
    match key.strip_prefix(LARGE_PREFIX) {
        // Spotify publica cada portada en varios tamaños; cambia el prefijo.
        Some(key) => load(&key.replace("ab67616d00001e02", "ab67616d0000b273"))
            .and_then(|bytes| scale(&bytes, LARGE)),
        None => load(key).and_then(|bytes| scale(&bytes, SIZE)),
    }
}

pub fn scale(bytes: &[u8], size: u32) -> Option<egui::ColorImage> {
    let image = image::load_from_memory(bytes).ok()?;
    let rgba = image
        .resize_to_fill(size, size, image::imageops::FilterType::Triangle)
        .to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([size as usize; 2], rgba.as_raw()))
}
