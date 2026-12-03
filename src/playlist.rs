//! Playlists M3U/M3U8: guardar la cola y cargar listas.

use std::io;
use std::path::{Path, PathBuf};

use crate::library::is_audio_file;

/// Guarda una lista UTF-8 estilo extended M3U con rutas absolutas.
pub fn save(path: &Path, items: &[PathBuf]) -> io::Result<()> {
    let mut out = String::from("#EXTM3U\n");
    for item in items {
        let title = item
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push_str(&format!(
            "#EXTINF:-1,{title}\n{}\n",
            item.to_string_lossy()
        ));
    }
    std::fs::write(path, out)
}

/// Carga una lista: resuelve rutas relativas al archivo y filtra lo que no
/// sea archivo de audio vivo.
pub fn load(path: &Path) -> io::Result<Vec<PathBuf>> {
    let text = std::fs::read_to_string(path)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let mut items = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let raw = PathBuf::from(line);
        let resolved = if raw.is_absolute() {
            raw
        } else {
            base.join(raw)
        };
        if is_audio_file(&resolved) {
            items.push(resolved);
        } else {
            log::warn!("Playlist {}: no existe {}", path.display(), resolved.display());
        }
    }
    Ok(items)
}
