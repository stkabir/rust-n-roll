//! Mac y Linux, con souvlaki.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};

use super::SmtcCommand;
use crate::config::Config;
use crate::text;

pub struct Smtc {
    controls: RefCell<MediaControls>,
    /// Portada que se está mostrando: el sistema la lee de un archivo.
    cover: RefCell<Option<PathBuf>>,
}

impl Smtc {
    /// Se registra en el sistema; devuelve el receptor de comandos. Llamar
    /// desde el hilo principal.
    pub fn for_window(_window: Option<isize>) -> anyhow::Result<(Self, Receiver<SmtcCommand>)> {
        let failed = |err: souvlaki::Error| anyhow::anyhow!("{err:?}");
        let mut controls = MediaControls::new(PlatformConfig {
            display_name: text::APP_NAME,
            dbus_name: "rust_n_roll",
            hwnd: None,
        })
        .map_err(failed)?;
        let (tx, rx) = channel();
        controls
            .attach(move |event| {
                let command = match event {
                    MediaControlEvent::Play => SmtcCommand::Play,
                    MediaControlEvent::Pause => SmtcCommand::Pause,
                    MediaControlEvent::Toggle => SmtcCommand::Toggle,
                    MediaControlEvent::Next => SmtcCommand::Next,
                    MediaControlEvent::Previous => SmtcCommand::Previous,
                    _ => return,
                };
                let _ = tx.send(command);
            })
            .map_err(failed)?;
        remove_covers();
        Ok((Self { controls: RefCell::new(controls), cover: RefCell::new(None) }, rx))
    }

    /// Pista activa: metadatos, portada y duración.
    pub fn update_track(
        &self,
        title: &str,
        artist: &str,
        album: &str,
        art: Option<&[u8]>,
        duration: Option<Duration>,
    ) {
        let cover = art.and_then(save_cover);
        let url = cover.as_ref().map(|path| file_url(&path.to_string_lossy()));
        let result = self.controls.borrow_mut().set_metadata(MediaMetadata {
            title: Some(title),
            artist: Some(artist),
            album: Some(album),
            cover_url: url.as_deref(),
            duration: duration.filter(|d| !d.is_zero()),
        });
        if let Err(err) = result {
            log::debug!("Controles multimedia: {err:?}");
        }
        if let Some(old) = self.cover.replace(cover) {
            let _ = std::fs::remove_file(old);
        }
    }

    /// Estado y posición en vivo.
    pub fn update_status(&self, playing: bool, _duration: Duration, position: Duration) {
        let progress = Some(MediaPosition(position));
        let _ = self.controls.borrow_mut().set_playback(if playing {
            MediaPlayback::Playing { progress }
        } else {
            MediaPlayback::Paused { progress }
        });
    }

    /// Sin pista: estado detenido y limpiar metadatos.
    pub fn clear(&self) {
        let mut controls = self.controls.borrow_mut();
        let _ = controls.set_playback(MediaPlayback::Stopped);
        let _ = controls.set_metadata(MediaMetadata::default());
    }
}

impl Drop for Smtc {
    fn drop(&mut self) {
        if let Some(cover) = self.cover.take() {
            let _ = std::fs::remove_file(cover);
        }
    }
}

const COVER_PREFIX: &str = "now-playing-";

/// Con un nombre nuevo cada vez: el sistema recuerda la imagen de cada ruta.
fn save_cover(bytes: &[u8]) -> Option<PathBuf> {
    let name = format!("{COVER_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let path = Config::dir().join(name);
    std::fs::write(&path, bytes)
        .inspect_err(|err| log::debug!("Portada para el sistema: {err}"))
        .ok()?;
    Some(path)
}

/// Portadas que dejó un cierre inesperado.
fn remove_covers() {
    let Ok(entries) = std::fs::read_dir(Config::dir()) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(COVER_PREFIX) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// En Mac, souvlaki quita `file://` y usa el resto como ruta, sin decodificar.
fn file_url(path: &str) -> String {
    if cfg!(target_os = "macos") {
        return format!("file://{path}");
    }
    let mut url = "file://".to_owned();
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                url.push(byte as char);
            }
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}
