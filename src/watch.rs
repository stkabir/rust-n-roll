//! Vigila las carpetas de música para releerlas cuando cambian sus archivos.
//!
//! Solo avisa: el escaneo lo lanza la app, una vez que los cambios se calman,
//! para no releer a cada archivo de una copia grande.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::event::{EventKind, ModifyKind};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::library::AUDIO_EXTS;

/// Calma que se espera tras el último cambio antes de releer.
const QUIET: Duration = Duration::from_secs(3);

pub struct FolderWatcher {
    _watcher: RecommendedWatcher,
    rx: mpsc::Receiver<()>,
    pending: Option<Instant>,
}

impl FolderWatcher {
    /// `None` si no se pudo vigilar ninguna carpeta.
    pub fn new(folders: &[PathBuf]) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res
                && matters(&event.kind)
                && event.paths.iter().any(|p| touches_music(p))
            {
                let _ = tx.send(());
            }
        })
        .inspect_err(|err| log::warn!("No se pueden vigilar las carpetas: {err}"))
        .ok()?;
        let mut watching = 0;
        for folder in folders {
            match watcher.watch(folder, RecursiveMode::Recursive) {
                Ok(()) => watching += 1,
                // Un disco desconectado, por ejemplo.
                Err(err) => log::warn!("No se puede vigilar {}: {err}", folder.display()),
            }
        }
        (watching > 0).then_some(Self { _watcher: watcher, rx, pending: None })
    }

    /// Si ya toca releer: hubo cambios y pasó la calma tras el último.
    pub fn due(&mut self) -> bool {
        if self.rx.try_iter().count() > 0 {
            self.pending = Some(Instant::now());
        }
        self.pending.is_some_and(|at| at.elapsed() >= QUIET)
    }

    pub fn clear(&mut self) {
        self.pending = None;
    }
}

fn matters(kind: &EventKind) -> bool {
    match kind {
        EventKind::Create(_) | EventKind::Remove(_) => true,
        EventKind::Modify(modify) => matches!(modify, ModifyKind::Name(_) | ModifyKind::Data(_) | ModifyKind::Any),
        _ => false,
    }
}

/// Un archivo de audio, o algo sin extensión: una carpeta movida o borrada.
/// No se mira el disco porque lo borrado ya no está.
fn touches_music(path: &Path) -> bool {
    match path.extension() {
        None => true,
        Some(ext) => AUDIO_EXTS.iter().any(|a| ext.eq_ignore_ascii_case(a)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_music_and_folders_count() {
        assert!(touches_music(Path::new(r"C:\Música\a.MP3")));
        assert!(touches_music(Path::new(r"C:\Música\Álbum")));
        assert!(!touches_music(Path::new(r"C:\Música\cover.jpg")));
    }
}
