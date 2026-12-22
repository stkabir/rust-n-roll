//! Reproducción en este equipo con el dispositivo Connect propio.

use super::*;

impl Spotify {
    // ——— Reproducción —————————————————————————————————————————

    /// Conecta el reproductor en segundo plano. `allow_login` permite abrir el
    /// navegador si no hay credenciales guardadas.
    pub fn connect(&mut self, allow_login: bool) {
        self.shutdown();
        if self.offline {
            self.playback = PlaybackStatus::Off;
            return;
        }
        match Device::start(&Config::dir(), allow_login, self.volume, self.options) {
            Ok(device) => {
                self.device = Some(device);
                self.playback = PlaybackStatus::Connecting;
            }
            Err(err) => self.playback = PlaybackStatus::Failed(format!("{err:#}")),
        }
    }

    /// Reproduce esas canciones en orden, conectando si hace falta.
    pub fn load(&mut self, run: Run) -> Option<Arc<SpotifyRing>> {
        if self.device.is_none() {
            self.connect(true);
        }
        let (device, _) = self.device.as_ref()?;
        let uri = run.uris.get(run.index)?.clone();
        let seek_ms = run.seek_ms;
        self.run = run.uris.clone();
        self.repeat_all = run.repeat_all;
        self.repeat_one = run.repeat_one;
        self.following = false;
        // Si ya suena, el reproductor no la recarga ni avisa: no hay nada que
        // esperar.
        let waits = !self.already_sounding(&uri);
        device.load(run);
        if waits {
            self.pending = Some((uri.clone(), Instant::now()));
            self.loading = true;
            self.position_ms = seek_ms;
        }
        self.playing = Some(uri);
        Some(device.ring.clone())
    }

    /// Cambia lo que sigue sin cortar la canción que suena, que debe ser la
    /// de `run.index`.
    pub fn requeue(&mut self, run: Run) {
        let Some((device, _)) = &self.device else {
            return;
        };
        self.run = run.uris.clone();
        self.repeat_all = run.repeat_all;
        self.repeat_one = run.repeat_one;
        self.following = false;
        device.load(run);
    }

    pub fn ring(&self) -> Option<Arc<SpotifyRing>> {
        self.device.as_ref().map(|(device, _)| device.ring.clone())
    }

    /// El orden de las canciones lo decide otro dispositivo.
    pub fn is_following(&self) -> bool {
        self.following && self.is_active()
    }

    pub(super) fn next_in_run(&self) -> Option<&String> {
        let at = self.run.iter().position(|uri| Some(uri) == self.playing.as_ref())?;
        if self.repeat_one {
            return self.run.get(at);
        }
        self.run.get(at + 1).or(self.run.first().filter(|_| self.repeat_all))
    }

    /// El reproductor ya tiene, después de la actual, las mismas canciones que
    /// `uris` después de `index`. Spotify no deja quitar de su cola: si no
    /// coinciden, hay que volver a cargarle la lista.
    pub fn plays_run(&self, uris: &[String], index: usize) -> bool {
        let Some(at) = self.run.iter().position(|uri| Some(uri) == self.playing.as_ref()) else {
            return false;
        };
        uris.get(index) == self.playing.as_ref() && self.run[at..] == uris[index..]
    }

    /// El reproductor ya la está tocando (o la tiene en pausa).
    pub(super) fn already_sounding(&self, uri: &str) -> bool {
        !self.loading && self.is_playing(uri)
    }

    /// Es la última canción que pidió la app o que avisó el reproductor.
    pub fn is_playing(&self, uri: &str) -> bool {
        self.playing.as_deref() == Some(uri)
    }

    /// El reproductor seguirá solo con otra canción.
    pub fn continues(&self) -> bool {
        self.following || self.next_in_run().is_some()
    }

    /// El reproductor seguirá solo con la canción que la cola espera.
    pub fn continues_with(&self, next: Option<&Song>) -> bool {
        match self.next_in_run() {
            Some(uri) => next.is_some_and(|song| song.id == *uri),
            // Aún no se sabe qué sigue: confiar en el otro dispositivo.
            None => self.following,
        }
    }

    pub(super) fn with_device(&self, f: impl FnOnce(&Device)) {
        if let Some((device, _)) = &self.device {
            f(device);
        }
    }

    pub fn play(&self) {
        self.with_device(Device::play);
    }

    pub fn pause(&self) {
        self.with_device(Device::pause);
    }

    pub fn next(&self) {
        self.with_device(Device::next);
    }

    pub fn previous(&self) {
        self.with_device(Device::previous);
    }

    pub fn set_shuffle(&self, on: bool) {
        self.with_device(|d| d.set_shuffle(on));
    }

    pub fn set_repeat(&mut self, all: bool, one: bool) {
        self.repeat_all = all;
        self.repeat_one = one;
        self.with_device(|d| d.set_repeat(all, one));
    }

    pub fn seek(&mut self, position_ms: u32) {
        if let Some((device, _)) = &self.device {
            device.seek(position_ms);
            self.position_ms = position_ms;
        }
    }

    /// Deja de ser la fuente activa.
    pub fn stop(&mut self) {
        self.loading = false;
        self.pending = None;
        self.following = false;
        if self.playing.take().is_some()
            && let Some((device, _)) = &self.device
        {
            device.release();
            self.releasing = Some(Instant::now());
        }
    }

    pub fn shutdown(&mut self) {
        if let Some((device, _)) = self.device.take() {
            device.shutdown();
        }
    }

    /// Cierra y espera a que Spotify se entere, para no dejar un dispositivo
    /// fantasma en la lista.
    pub fn close(&mut self) {
        if let Some((device, events)) = self.device.take() {
            device.shutdown();
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(1500)
                && !matches!(
                    events.recv_timeout(Duration::from_millis(200)),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                )
            {}
        }
    }
}
