//! Novedades que llegan de los hilos de fondo (API y dispositivo).

use super::*;

impl Spotify {
    // ——— Novedades de los hilos de fondo ———————————————————————

    pub fn poll(&mut self) -> Vec<Update> {
        let mut updates = Vec::new();
        if self.login_started.is_some_and(|t| t.elapsed() > LOGIN_TIMEOUT) {
            self.cancel_login(LibraryStatus::Failed("el login tardó demasiado".into()));
        }
        // Una orden sin respuesta no deja el botón cargando para siempre.
        if self.pending.as_ref().is_some_and(|(_, since)| since.elapsed() > ORDER_TIMEOUT) {
            self.pending = None;
            self.loading = false;
        }
        let events: Vec<DeviceEvent> = self
            .device
            .as_ref()
            .map(|(_, rx)| rx.try_iter().collect())
            .unwrap_or_default();
        for event in events {
            updates.extend(self.on_device_event(event));
            updates.append(&mut self.later);
        }
        self.poll_remote();
        let fetches: Vec<Fetch> = self.rx.try_iter().collect();
        for fetch in fetches {
            updates.extend(self.on_fetch(fetch));
        }
        updates
    }

    pub(super) fn on_device_event(&mut self, event: DeviceEvent) -> Option<Update> {
        match event {
            DeviceEvent::WaitingLogin => {
                self.playback = PlaybackStatus::WaitingLogin;
                return Some(Update::Notice(
                    "Autoriza la reproducción de Spotify en el navegador.".into(),
                ));
            }
            DeviceEvent::Connected => {
                self.playback = PlaybackStatus::Ready;
                return None;
            }
            DeviceEvent::Error(msg) => {
                log::error!("Spotify: {msg}");
                self.device = None;
                self.loading = false;
                self.pending = None;
                self.releasing = None;
                self.playback = PlaybackStatus::Failed(msg.clone());
                return self.playing.take().map(|_| Update::Disconnected(msg));
            }
            DeviceEvent::Reconnecting => {
                self.playback = PlaybackStatus::Reconnecting;
                return self.is_active().then(|| {
                    Update::Notice("Se perdió la conexión con Spotify. Reconectando…".into())
                });
            }
            DeviceEvent::Reconnected => {
                self.playback = PlaybackStatus::Ready;
                // El reproductor vuelve a cargar la que sonaba, donde iba.
                if self.releasing.is_none()
                    && let Some(uri) = self.playing.clone()
                {
                    self.pending = Some((uri, Instant::now()));
                    self.loading = true;
                }
                return None;
            }
            DeviceEvent::Released => {
                if self.releasing.take().is_some() {
                    return None;
                }
                self.loading = false;
                self.pending = None;
                return self.playing.take().map(|_| Update::Released);
            }
            _ => {}
        }
        // Lo que llegue antes de la confirmación es de la canción anterior.
        if self.releasing.is_some_and(|since| since.elapsed() < ORDER_TIMEOUT) {
            return None;
        }
        self.releasing = None;
        match event {
            DeviceEvent::Active => {
                // Mientras no era el dispositivo activo, no recibía cambios.
                self.with_device(|d| d.set_volume(d.volume()));
                None
            }
            DeviceEvent::Playing(song, ms) => {
                // Volvió a sonar aquí: ya no se sigue al otro equipo.
                self.unwatch_remote();
                if let Some((uri, since)) = &self.pending
                    && *uri != song.id
                    && since.elapsed() < ORDER_TIMEOUT
                {
                    return None;
                }
                self.pending = None;
                self.loading = false;
                self.failures = 0;
                self.position_ms = ms;
                let changed = self.playing.as_ref() != Some(&song.id);
                // Antes de `follow`: la cola del reproductor pudo llegar primero.
                self.playing = Some(song.id.clone());
                if changed && (self.following || !self.run.contains(&song.id)) {
                    self.follow(song.id.clone());
                }
                Some(Update::Playing(song))
            }
            DeviceEvent::Paused(ms) => {
                self.position_ms = ms;
                self.loading = false;
                self.pending = None;
                self.is_active().then_some(Update::Paused)
            }
            DeviceEvent::Position(ms) => {
                if self.pending.is_none() {
                    self.position_ms = ms;
                }
                None
            }
            // Un evento atrasado de otra canción no debe cambiar la actual.
            DeviceEvent::EndOfTrack(uri) => {
                (self.playing.as_ref() == Some(&uri)).then_some(Update::Ended)
            }
            DeviceEvent::Stopped(ended) => {
                // Si la canción terminó sola, `Ended` ya se encargó.
                let handled = ended && !self.following;
                (self.is_active() && self.pending.is_none() && !handled).then_some(Update::Stopped)
            }
            DeviceEvent::Upcoming(uri, songs) => {
                self.device_next = Some((uri, songs));
                self.show_upcoming();
                None
            }
            DeviceEvent::Remote => {
                // Lo que pidió la app ya no cuenta: el orden lo lleva el otro.
                self.pending = None;
                self.following = true;
                self.run.clear();
                None
            }
            DeviceEvent::Shuffle(on) => {
                let uri = self.playing.clone()?;
                // Con la lista de la app, la app la revuelve y se la vuelve a pasar.
                if self.following {
                    self.follow(uri);
                }
                Some(Update::Shuffle(on))
            }
            DeviceEvent::Repeat { all, one } => {
                self.repeat_all = all;
                self.repeat_one = one;
                self.is_active().then_some(Update::Repeat { all, one })
            }
            DeviceEvent::Unavailable(uri) => {
                if self.playing.as_ref() != Some(&uri) {
                    return None;
                }
                // El reproductor pasa solo a la siguiente.
                self.pending = None;
                self.failures += 1;
                let give_up = self.failures >= MAX_FAILURES;
                if give_up {
                    self.failures = 0;
                    self.stop();
                }
                Some(Update::Unavailable(give_up))
            }
            _ => None,
        }
    }

    /// Otro dispositivo decide qué sigue después de esa canción.
    pub(super) fn follow(&mut self, uri: String) {
        self.following = true;
        self.run = vec![uri];
        self.show_upcoming();
    }

    pub(super) fn on_fetch(&mut self, fetch: Fetch) -> Option<Update> {
        match fetch {
            Fetch::LoggedIn => {
                self.login_started = None;
                self.library = LibraryStatus::Ready;
                self.load_library();
                // Pedir de una vez el permiso para reproducir.
                if self.device.is_none() {
                    self.connect(true);
                }
                Some(Update::Library)
            }
            Fetch::Liked(songs) => {
                self.liked.extend(songs);
                Some(Update::Library)
            }
            Fetch::Playlists(playlists) => {
                self.playlists = playlists;
                Some(Update::Library)
            }
            Fetch::Albums(items) => {
                self.albums = items;
                Some(Update::Library)
            }
            Fetch::Artists(items) => {
                self.artists = items;
                Some(Update::Library)
            }
            Fetch::Shows(items) => {
                self.shows = items;
                Some(Update::Library)
            }
            Fetch::Playlist(uri, songs) => Some(Update::Playlist(uri, songs)),
            Fetch::Search(text, songs) => Some(Update::Search(text, songs)),
            Fetch::Origin(kind, item) => Some(Update::Origin(kind, item)),
            Fetch::SearchItems(text, items) => Some(Update::SearchItems(text, items)),
            Fetch::Profile(profile) => {
                self.profile = profile;
                None
            }
            Fetch::Outputs(outputs) => {
                self.outputs = Some(outputs);
                None
            }
            Fetch::Transferred => {
                self.watch_remote();
                self.load_outputs();
                None
            }
            Fetch::Remote(result) => self.on_remote(result),
            Fetch::RemoteQueue(songs) => self.remote.is_some().then_some(Update::RemoteQueue(songs)),
            Fetch::LikeErr(song, like) => {
                self.set_liked(&song, !like);
                Some(Update::Notice("No se pudo cambiar tus favoritas en Spotify.".into()))
            }
            Fetch::Notice(text) => Some(Update::Notice(text)),
            Fetch::LibraryErr(msg) => {
                log::warn!("Spotify: {msg}");
                // Si el usuario canceló, el estado ya es otro.
                if matches!(self.library, LibraryStatus::LoginPending | LibraryStatus::Ready) {
                    self.login_started = None;
                    self.library = LibraryStatus::Failed(msg);
                }
                None
            }
        }
    }
}
