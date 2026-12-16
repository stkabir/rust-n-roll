//! Spotify como fuente de la biblioteca: sesión de la Web API, canciones
//! guardadas, playlists, búsqueda y conexión del reproductor. No toca el audio
//! ni la UI: `poll` devuelve lo que la app tiene que hacer.

use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rspotify::model::{
    FullTrack, Image, LibraryId, Page, PlayableItem, PlaylistId, SearchResult, SearchType, TrackId,
};
use rspotify::prelude::*;
use rspotify::{AuthCodePkceSpotify, ClientResult};

use super::auth;
use super::device::{Device, DeviceEvent, Run, SpotifyRing, DEVICE_NAME};
use crate::config::Config;
use crate::song::Song;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(120);
/// Tope por lista, para no encadenar peticiones sin fin.
const MAX_ITEMS: usize = 3000;
/// Fallas seguidas antes de dejar de saltar a la siguiente canción.
const MAX_FAILURES: u32 = 3;
/// Lo que puede tardar Spotify en cumplir una orden antes de darla por perdida.
const ORDER_TIMEOUT: Duration = Duration::from_secs(10);
/// El volumen se envía cuando deja de moverse.
const VOLUME_DELAY: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, PartialEq)]
pub enum LibraryStatus {
    NoClientId,
    LoggedOut,
    LoginPending,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlaybackStatus {
    Off,
    Connecting,
    WaitingLogin,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct RemotePlaylist {
    pub uri: String,
    pub name: String,
    pub owner: String,
    pub art: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub name: String,
    pub art: Option<String>,
}

/// Equipo de la cuenta donde puede sonar la música.
#[derive(Clone, Debug)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub active: bool,
}

impl Output {
    pub fn is_this_app(&self) -> bool {
        self.name == DEVICE_NAME
    }
}

/// Lo que la app debe hacer tras un `poll`.
pub enum Update {
    /// Cambiaron las canciones guardadas o las playlists.
    Library,
    /// Canciones de la playlist con esa URI.
    Playlist(String, Result<Vec<Song>, String>),
    /// Resultados del catálogo para esa búsqueda.
    Search(String, Vec<Song>),
    /// Suena esta canción, la haya pedido la app u otro dispositivo.
    Playing(Box<Song>),
    Paused,
    /// La canción terminó.
    Ended,
    /// Otro dispositivo pidió avanzar y ya no había más canciones.
    Stopped,
    /// La música se fue a otro dispositivo.
    Released,
    /// Lo que sigue después de la canción con esa URI.
    Upcoming(String, Vec<Song>),
    Shuffle(bool),
    Repeat { all: bool, one: bool },
    /// La canción no se pudo cargar; `true` si ya fallaron varias seguidas.
    Unavailable(bool),
    /// Se perdió la conexión mientras sonaba.
    Disconnected(String),
    Notice(String),
}

/// Resultados de los hilos de fondo.
enum Fetch {
    LoggedIn,
    Liked(Vec<Song>),
    Playlists(Vec<RemotePlaylist>),
    Playlist(String, Result<Vec<Song>, String>),
    Search(String, Vec<Song>),
    Profile(Profile),
    Outputs(Vec<Output>),
    /// No se pudo guardar o quitar esta canción de las favoritas.
    LikeErr(Song, bool),
    Notice(String),
    LibraryErr(String),
}

/// Cliente compartido. Se bloquea por petición, para que una lista larga no
/// detenga a las demás consultas.
#[derive(Clone)]
struct Api(Arc<Mutex<AuthCodePkceSpotify>>);

impl Api {
    fn with<R>(&self, f: impl FnOnce(&mut AuthCodePkceSpotify) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Consulta a la API, con el token vigente.
    fn call<T>(&self, f: impl FnOnce(&AuthCodePkceSpotify) -> ClientResult<T>) -> ClientResult<T> {
        self.with(|client| {
            auth::refresh_if_expired(client)?;
            f(client)
        })
    }
}

pub struct Spotify {
    api: Option<Api>,
    pub client_id: Option<String>,
    pub client_input: String,
    pub library: LibraryStatus,
    pub playback: PlaybackStatus,
    login_started: Option<Instant>,
    device: Option<(Device, mpsc::Receiver<DeviceEvent>)>,
    tx: mpsc::Sender<Fetch>,
    rx: mpsc::Receiver<Fetch>,
    pub liked: Vec<Song>,
    pub playlists: Vec<RemotePlaylist>,
    pub profile: Profile,
    /// `None` mientras se consultan.
    pub outputs: Option<Vec<Output>>,
    /// Canción cargada en el reproductor, si la fuente activa es Spotify.
    playing: Option<String>,
    /// Canciones que el reproductor tocará en orden.
    run: Vec<String>,
    repeat_all: bool,
    repeat_one: bool,
    /// El orden lo decide otro dispositivo; la cola de la app solo lo refleja.
    following: bool,
    /// Lo que el reproductor dice que suena y lo que sigue.
    device_next: Option<(String, Vec<Song>)>,
    /// Avisos que van después del que devolvió el evento en curso.
    later: Vec<Update>,
    /// Canción pedida que todavía no suena.
    pending: Option<(String, Instant)>,
    /// La app soltó el reproductor y falta que Spotify lo confirme.
    releasing: Option<Instant>,
    /// Último volumen acordado con el reproductor, y el que está por enviarse.
    volume: u16,
    next_volume: (u16, Instant),
    pub loading: bool,
    pub position_ms: u32,
    failures: u32,
}

impl Spotify {
    /// Recupera las sesiones guardadas, sin abrir el navegador.
    pub fn new(client_id: Option<String>, volume: f32) -> Self {
        let mut spotify = Self::disconnected(volume);
        if let Some(id) = client_id {
            spotify.set_client_id(id);
        }
        if Device::has_credentials(&Config::dir()) {
            spotify.connect(false);
        }
        spotify
    }

    fn disconnected(volume: f32) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            api: None,
            client_id: None,
            client_input: String::new(),
            library: LibraryStatus::NoClientId,
            playback: PlaybackStatus::Off,
            login_started: None,
            device: None,
            tx,
            rx,
            liked: Vec::new(),
            playlists: Vec::new(),
            profile: Profile::default(),
            outputs: None,
            playing: None,
            run: Vec::new(),
            repeat_all: false,
            repeat_one: false,
            following: false,
            device_next: None,
            later: Vec::new(),
            pending: None,
            releasing: None,
            volume: to_u16(volume),
            next_volume: (to_u16(volume), Instant::now()),
            loading: false,
            position_ms: 0,
            failures: 0,
        }
    }

    pub fn set_client_id(&mut self, id: String) {
        let client = auth::build_client(&id, Config::dir().join("token.json"));
        let has_token = auth::restore_token(&client);
        self.api = Some(Api(Arc::new(Mutex::new(client))));
        self.client_id = Some(id);
        if has_token {
            self.library = LibraryStatus::Ready;
            self.load_library();
        } else {
            self.library = LibraryStatus::LoggedOut;
        }
    }

    /// La fuente activa de la app es Spotify.
    pub fn is_active(&self) -> bool {
        self.playing.is_some()
    }

    // ——— Biblioteca ———————————————————————————————————————————

    /// Corre una consulta en otro hilo; sus resultados llegan a `poll`.
    fn query(&self, f: impl FnOnce(&Api, &mpsc::Sender<Fetch>) + Send + 'static) {
        if let Some(api) = self.api.clone() {
            let tx = self.tx.clone();
            std::thread::spawn(move || f(&api, &tx));
        }
    }

    pub fn login(&mut self) {
        self.library = LibraryStatus::LoginPending;
        self.login_started = Some(Instant::now());
        self.query(|api, tx| {
            let _ = tx.send(match api.with(auth::login_blocking) {
                Ok(()) => Fetch::LoggedIn,
                Err(err) => Fetch::LibraryErr(format!("{err:#}")),
            });
        });
    }

    /// Abandona el login pendiente y libera su puerto local.
    pub fn cancel_login(&mut self, status: LibraryStatus) {
        self.login_started = None;
        self.library = status;
        auth::cancel_login(auth::LIBRARY_PORT);
    }

    /// Canciones guardadas y playlists. Las canciones llegan por páginas, para
    /// que las primeras aparezcan de inmediato.
    fn load_library(&mut self) {
        self.liked.clear();
        self.query(|api, tx| match api.call(|c| c.me()) {
            Ok(user) => {
                let name = user.display_name.unwrap_or_default();
                let art = user.images.as_deref().and_then(pick_image);
                let _ = tx.send(Fetch::Profile(Profile { name, art }));
            }
            Err(err) => log::warn!("Spotify: perfil: {err}"),
        });
        self.query(|api, tx| {
            let playlists = all_pages(
                |offset| api.call(|c| c.current_user_playlists_manual(Some(50), Some(offset))),
                |_| {},
            );
            let _ = tx.send(match playlists {
                Ok(items) => Fetch::Playlists(
                    items
                        .into_iter()
                        .map(|p| RemotePlaylist {
                            uri: p.id.uri(),
                            name: p.name,
                            owner: p.owner.display_name.unwrap_or_default(),
                            art: pick_image(&p.images),
                        })
                        .collect(),
                ),
                Err(err) => Fetch::LibraryErr(err),
            });
            let liked = all_pages(
                |offset| {
                    api.call(|c| c.current_user_saved_tracks_manual(None, Some(50), Some(offset)))
                },
                |page| {
                    let songs = page.iter().filter_map(|s| to_song(s.track.clone())).collect();
                    let _ = tx.send(Fetch::Liked(songs));
                },
            );
            if let Err(err) = liked {
                let _ = tx.send(Fetch::LibraryErr(err));
            }
        });
    }

    pub fn load_playlist(&self, uri: String) {
        self.query(move |api, tx| {
            let songs = playlist_songs(api, &uri);
            let _ = tx.send(Fetch::Playlist(uri, songs));
        });
    }

    /// Busca en el catálogo. Sin sesión no hace nada.
    pub fn search(&self, text: String) {
        if self.library != LibraryStatus::Ready {
            return;
        }
        self.query(move |api, tx| {
            let result =
                api.call(|c| c.search(&text, SearchType::Track, None, None, Some(10), None));
            match result {
                Ok(SearchResult::Tracks(page)) => {
                    let songs = page.items.into_iter().filter_map(to_song).collect();
                    let _ = tx.send(Fetch::Search(text, songs));
                }
                Ok(_) => {}
                Err(err) => log::warn!("Spotify: búsqueda: {err}"),
            }
        });
    }

    pub fn is_liked(&self, id: &str) -> bool {
        self.liked.iter().any(|s| s.id == id)
    }

    /// Guarda o quita una canción de las favoritas. Se ve de inmediato y se
    /// deshace si Spotify no lo acepta.
    pub fn toggle_like(&mut self, song: Song) {
        let like = !self.is_liked(&song.id);
        self.set_liked(&song, like);
        self.query(move |api, tx| {
            let result = api.call(|c| {
                let Ok(id) = TrackId::from_id_or_uri(&song.id) else {
                    return Ok(());
                };
                let id = [LibraryId::Track(id)];
                if like { c.library_add(id) } else { c.library_remove(id) }
            });
            if let Err(err) = result {
                log::warn!("Spotify: favoritas: {err}");
                let _ = tx.send(Fetch::LikeErr(song, like));
            }
        });
    }

    fn set_liked(&mut self, song: &Song, like: bool) {
        self.liked.retain(|s| s.id != song.id);
        if like {
            self.liked.insert(0, song.clone());
        }
    }

    // ——— Otros dispositivos ——————————————————————————————————————

    pub fn load_outputs(&mut self) {
        self.outputs = None;
        self.query(|api, tx| {
            let _ = tx.send(match api.call(|c| c.device()) {
                Ok(devices) => Fetch::Outputs(
                    devices
                        .into_iter()
                        .filter_map(|d| Some(Output { id: d.id?, name: d.name, active: d.is_active }))
                        .collect(),
                ),
                Err(err) => {
                    log::warn!("Spotify: dispositivos: {err}");
                    Fetch::Outputs(Vec::new())
                }
            });
        });
    }

    /// Manda la música a ese equipo.
    pub fn send_to(&self, output: Output) {
        self.query(move |api, tx| {
            if let Err(err) = api.call(|c| c.transfer_playback(&output.id, Some(true))) {
                log::warn!("Spotify: transferir: {err}");
                let text = format!("No se pudo mandar la música a {}.", output.name);
                let _ = tx.send(Fetch::Notice(text));
            }
        });
    }

    /// Muestra lo que el reproductor tocará después, si ya se sabe.
    fn show_upcoming(&mut self) {
        let Some((uri, songs)) = &self.device_next else {
            return;
        };
        if !self.following || self.playing.as_ref() != Some(uri) {
            return;
        }
        self.run.truncate(1);
        self.run.extend(songs.iter().map(|s| s.id.clone()));
        self.later.push(Update::Upcoming(uri.clone(), songs.clone()));
    }

    /// Iguala el volumen de la app con el que ven los otros dispositivos.
    pub fn sync_volume(&mut self, volume: &mut f32) {
        let Some((device, _)) = &self.device else {
            return;
        };
        let remote = device.volume();
        if remote != self.volume {
            self.volume = remote;
            self.next_volume.0 = remote;
            *volume = remote as f32 / u16::MAX as f32;
            return;
        }
        let local = to_u16(*volume);
        if local != self.next_volume.0 {
            self.next_volume = (local, Instant::now());
        } else if local != self.volume && self.next_volume.1.elapsed() > VOLUME_DELAY {
            self.volume = local;
            device.set_volume(local);
        }
    }

    // ——— Reproducción —————————————————————————————————————————

    /// Conecta el reproductor en segundo plano. `allow_login` permite abrir el
    /// navegador si no hay credenciales guardadas.
    pub fn connect(&mut self, allow_login: bool) {
        self.shutdown();
        match Device::start(&Config::dir(), allow_login, self.volume) {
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

    fn next_in_run(&self) -> Option<&String> {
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
    fn already_sounding(&self, uri: &str) -> bool {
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

    fn with_device(&self, f: impl FnOnce(&Device)) {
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
        let fetches: Vec<Fetch> = self.rx.try_iter().collect();
        for fetch in fetches {
            updates.extend(self.on_fetch(fetch));
        }
        updates
    }

    fn on_device_event(&mut self, event: DeviceEvent) -> Option<Update> {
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
    fn follow(&mut self, uri: String) {
        self.following = true;
        self.run = vec![uri];
        self.show_upcoming();
    }

    fn on_fetch(&mut self, fetch: Fetch) -> Option<Update> {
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
            Fetch::Playlist(uri, songs) => Some(Update::Playlist(uri, songs)),
            Fetch::Search(text, songs) => Some(Update::Search(text, songs)),
            Fetch::Profile(profile) => {
                self.profile = profile;
                None
            }
            Fetch::Outputs(outputs) => {
                self.outputs = Some(outputs);
                None
            }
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

fn to_u16(volume: f32) -> u16 {
    (volume.clamp(0.0, 1.0) * u16::MAX as f32).round() as u16
}

/// Junta todas las páginas de una consulta; `on_page` recibe cada una al llegar.
fn all_pages<T: serde::de::DeserializeOwned>(
    fetch: impl Fn(u32) -> ClientResult<Page<T>>,
    mut on_page: impl FnMut(&[T]),
) -> Result<Vec<T>, String> {
    let mut items = Vec::new();
    loop {
        let page = fetch(items.len() as u32).map_err(|err| err.to_string())?;
        on_page(&page.items);
        let last = page.items.is_empty() || page.next.is_none();
        items.extend(page.items);
        if last || items.len() >= MAX_ITEMS {
            return Ok(items);
        }
    }
}

fn playlist_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    let id = PlaylistId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let items = all_pages(
        |offset| {
            let id = id.as_ref();
            api.call(|c| c.playlist_items_manual(id, None, None, Some(100), Some(offset)))
        },
        |_| {},
    )?;
    Ok(items
        .into_iter()
        .filter_map(|i| match i.item {
            Some(PlayableItem::Track(track)) => to_song(track),
            _ => None,
        })
        .collect())
}

fn to_song(track: FullTrack) -> Option<Song> {
    let names = |artists: &[rspotify::model::SimplifiedArtist]| {
        artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
    };
    Some(Song {
        id: track.id?.uri(),
        artist: names(&track.artists),
        artists: track.artists.iter().map(|a| a.name.clone()).collect(),
        album_artist: names(&track.album.artists),
        art: pick_image(&track.album.images),
        title: track.name,
        album: track.album.name,
        track: Some(track.track_number),
        duration: track.duration.num_milliseconds() as f32 / 1000.0,
        quality: None,
    })
}

/// La imagen más chica que se vea nítida como miniatura.
fn pick_image(images: &[Image]) -> Option<String> {
    images
        .iter()
        .filter(|i| i.width.is_some_and(|w| w >= 200))
        .min_by_key(|i| i.width)
        .or(images.first())
        .map(|i| i.url.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::tests::song;

    fn playing(id: &str) -> DeviceEvent {
        DeviceEvent::Playing(Box::new(song(id, id, 1)), 0)
    }

    /// La app reproduce `a` y luego `b`.
    fn own_run() -> Spotify {
        let mut spotify = Spotify::disconnected(0.5);
        spotify.run = vec!["a".into(), "b".into()];
        spotify.playing = Some("a".into());
        spotify.pending = Some(("a".into(), Instant::now()));
        spotify
    }

    #[test]
    fn follows_music_chosen_on_another_device() {
        let mut spotify = Spotify::disconnected(0.5);
        assert!(matches!(spotify.on_device_event(playing("x")), Some(Update::Playing(_))));
        assert!(spotify.is_following());
        // Mientras no se sepa qué sigue, manda el otro dispositivo.
        assert!(spotify.continues_with(None));
        spotify.on_device_event(DeviceEvent::Upcoming("x".into(), vec![song("y", "y", 1)]));
        assert!(spotify.continues_with(Some(&song("y", "y", 1))));
        assert!(!spotify.continues_with(Some(&song("z", "z", 1))));
        assert!(matches!(spotify.on_device_event(DeviceEvent::Released), Some(Update::Released)));
        assert!(!spotify.is_active());
    }

    #[test]
    fn upcoming_that_arrives_before_the_song_is_shown() {
        let mut spotify = Spotify::disconnected(0.5);
        spotify.on_device_event(DeviceEvent::Remote);
        spotify.on_device_event(DeviceEvent::Upcoming("x".into(), vec![song("y", "y", 1)]));
        assert!(matches!(spotify.on_device_event(playing("x")), Some(Update::Playing(_))));
        assert!(matches!(spotify.later.as_slice(), [Update::Upcoming(uri, _)] if uri == "x"));
        assert!(spotify.continues_with(Some(&song("y", "y", 1))));
    }

    #[test]
    fn song_that_already_sounds_is_not_waited_for() {
        let mut spotify = own_run();
        spotify.on_device_event(playing("a"));
        // El fin de una y el inicio de la otra llegan en la misma tanda.
        spotify.on_device_event(DeviceEvent::EndOfTrack("a".into()));
        spotify.on_device_event(playing("b"));
        assert!(!spotify.loading);
        assert!(spotify.already_sounding("b"));
        assert!(!spotify.already_sounding("a"));
    }

    #[test]
    fn own_songs_advance_without_following() {
        let mut spotify = own_run();
        // Un aviso atrasado de la canción anterior no cuenta.
        assert!(spotify.on_device_event(playing("old")).is_none());
        assert!(spotify.on_device_event(playing("a")).is_some());
        assert!(spotify.continues_with(Some(&song("b", "b", 1))));
        assert!(spotify.on_device_event(playing("b")).is_some());
        assert!(!spotify.is_following());
        // Es la última: le toca a la app.
        assert!(!spotify.continues());
    }

    #[test]
    fn a_removed_song_means_the_player_needs_the_queue_again() {
        let spotify = own_run();
        let uris = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert!(spotify.plays_run(&uris(&["a", "b"]), 0));
        // Spotify no deja quitar de su cola: sin "b" ya no coincide.
        assert!(!spotify.plays_run(&uris(&["a"]), 0));
        assert!(!spotify.plays_run(&uris(&["a", "c", "b"]), 0));
        assert!(!spotify.plays_run(&uris(&["b"]), 0));
    }
}
