//! Foto de la cuenta elegida por el usuario, de un archivo o de internet. Se
//! guarda una copia chica, así que el original puede moverse o borrarse.

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};

use crate::config::Config;

/// Lado de la copia, en píxeles.
const SIZE: u32 = 256;
const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Lado máximo de la imagen original.
const MAX_SIDE: u32 = 6000;

pub enum Source {
    File(PathBuf),
    Url(String),
}

pub struct Avatar {
    pub texture: Option<egui::TextureHandle>,
    /// Dirección que se está escribiendo en el menú.
    pub url: String,
    pending: Option<mpsc::Receiver<Result<DynamicImage, String>>>,
}

impl Avatar {
    pub fn new(ctx: &egui::Context) -> Self {
        let saved = std::fs::read(path()).ok().and_then(|bytes| decode(&bytes).ok());
        Self { texture: saved.map(|image| texture(ctx, &image)), url: String::new(), pending: None }
    }

    /// Prepara la foto en otro hilo; el resultado llega a `poll`.
    pub fn choose(&mut self, source: Source) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(prepare(source));
        });
    }

    pub fn remove(&mut self) -> Result<(), String> {
        // Que una foto en camino no reaparezca después.
        self.pending = None;
        std::fs::remove_file(path()).map_err(|err| err.to_string())?;
        self.texture = None;
        Ok(())
    }

    /// Recibe la foto lista, o el motivo por el que no se pudo usar.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Result<(), String>> {
        let result = self.pending.as_ref()?.try_recv().ok()?;
        self.pending = None;
        Some(result.and_then(|image| {
            std::fs::create_dir_all(Config::dir())
                .map_err(image::ImageError::IoError)
                .and_then(|()| image.save_with_format(path(), ImageFormat::Png))
                .map_err(|err| format!("no se pudo guardar ({err})"))?;
            self.texture = Some(texture(ctx, &image));
            Ok(())
        }))
    }
}

fn path() -> PathBuf {
    Config::dir().join("avatar.png")
}

fn texture(ctx: &egui::Context, image: &DynamicImage) -> egui::TextureHandle {
    let rgba = image.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    ctx.load_texture("avatar", image, egui::TextureOptions::LINEAR)
}

fn prepare(source: Source) -> Result<DynamicImage, String> {
    let bytes = match source {
        Source::File(path) => read_file(path)?,
        Source::Url(url) => download(url.trim())?,
    };
    let image = decode(&bytes)?;
    Ok(image.resize_to_fill(SIZE, SIZE, image::imageops::FilterType::Triangle))
}

fn read_file(path: PathBuf) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|err| format!("no se pudo leer el archivo ({err})"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("pesa más de 5 MB".into());
    }
    Ok(bytes)
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    if !url.to_lowercase().starts_with("https://") {
        return Err("la dirección debe empezar con https://".into());
    }
    let failed = |err: ureq::Error| match err {
        ureq::Error::BodyExceedsLimit(_) => "pesa más de 5 MB".to_owned(),
        err => format!("no se pudo descargar ({err})"),
    };
    let request = ureq::get(url)
        .config()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(10)))
        .build();
    let mut response = request.call().map_err(failed)?;
    response.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(failed)
}

/// Solo PNG o JPEG, según su contenido. Las medidas se revisan antes de abrir
/// la imagen, que podría ocupar mucha más memoria que el archivo.
fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
    let format = image::guess_format(bytes).ok();
    let Some(format @ (ImageFormat::Png | ImageFormat::Jpeg)) = format else {
        return Err("debe ser una imagen PNG o JPEG".into());
    };
    let damaged = |_| "la imagen está dañada".to_owned();
    let mut decoder =
        ImageReader::with_format(Cursor::new(bytes), format).into_decoder().map_err(damaged)?;
    let (width, height) = decoder.dimensions();
    if width.max(height) > MAX_SIDE {
        return Err(format!("mide más de {MAX_SIDE} píxeles por lado"));
    }
    // Las fotos de celular guardan aparte hacia dónde van giradas.
    let orientation = decoder.orientation().map_err(damaged)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(damaged)?;
    image.apply_orientation(orientation);
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::new_luma8(width, height).write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn only_reasonable_images_are_accepted() {
        assert!(decode(&png(40, 20)).is_ok());
        assert!(decode(&png(MAX_SIDE + 1, 1)).unwrap_err().contains("píxeles"));
        assert!(decode(&png(40, 20)[..40]).unwrap_err().contains("dañada"));
        assert!(decode(b"GIF89a, o cualquier otra cosa").unwrap_err().contains("PNG o JPEG"));
    }

    #[test]
    fn only_secure_addresses_are_downloaded() {
        for url in ["http://example.com/a.png", "file:///C:/a.png", "a.png"] {
            assert!(download(url).unwrap_err().contains("https://"), "{url}");
        }
    }
}
