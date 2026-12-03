//! Spotify como fuente de la biblioteca: sesión de la Web API, canciones
//! guardadas, playlists, búsqueda y conexión del reproductor. No toca el audio
//! ni la UI: `poll` devuelve lo que la app tiene que hacer.

use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rspotify::model::{FullTrack, Image, Page, PlayableItem, PlaylistId, SearchResult, SearchType};
use rspotify::prelude::*;
use rspotify::{AuthCodePkceSpotify, ClientResult};

use super::auth;
use super::device::{Device, DeviceEvent, SpotifyRing};
use crate::config::Config;
use crate::song::Song;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(120);
/// Tope por lista, para no encadenar peticiones sin fin.
const MAX_ITEMS: usize = 3000;
/// Fallas seguidas antes de dejar de saltar a la siguiente canción.
const MAX_FAILURES: u32 = 3;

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
    pub art: Option<String>,
}

/// Lo que la app debe hacer tras un `poll`.
pub enum Update {
    /// Cambiaron las canciones guardadas o las playlists.
    Library,
    /// Canciones de la playlist con esa URI.
    Playlist(String, Result<Vec<Song>, String>),
    /// Resultados del catálogo para esa búsqueda.
    Search(String, Vec<Song>),
    /// La canción terminó.
    Ended,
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
    /// Canción cargada en el reproductor, si la fuente activa es Spotify.
    playing: Option<String>,
    pub loading: bool,
    pub position_ms: u32,
    failures: u32,
}

impl Spotify {
    /// Recupera las sesiones guardadas, sin abrir el navegador.
    pub fn new(client_id: Option<String>) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut spotify = Self {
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
            playing: None,
            loading: false,
            position_ms: 0,
            failures: 0,
        };
        if let Some(id) = client_id {
            spotify.set_client_id(id);
        }
        if Device::has_credentials(&Config::dir()) {
            spotify.connect(false);
        }
        spotify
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

    // ——— Reproducción —————————————————————————————————————————

    /// Conecta el reproductor en segundo plano. `allow_login` permite abrir el
    /// navegador si no hay credenciales guardadas.
    pub fn connect(&mut self, allow_login: bool) {
        self.shutdown();
        match Device::start(&Config::dir(), allow_login) {
            Ok(device) => {
                self.device = Some(device);
                self.playback = PlaybackStatus::Connecting;
            }
            Err(err) => self.playback = PlaybackStatus::Failed(format!("{err:#}")),
        }
    }

    /// Carga una canción, conectando si hace falta. `flush` corta lo que
    /// suena; sin él, la anterior termina completa.
    pub fn load(&mut self, uri: &str, flush: bool) -> Option<Arc<SpotifyRing>> {
        if self.device.is_none() {
            self.connect(true);
        }
        let (device, _) = self.device.as_ref()?;
        device.load(uri, flush);
        self.playing = Some(uri.to_owned());
        self.loading = true;
        self.position_ms = 0;
        Some(device.ring.clone())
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
        if self.playing.take().is_some()
            && let Some((device, _)) = &self.device
        {
            device.stop();
        }
    }

    pub fn shutdown(&mut self) {
        if let Some((device, _)) = self.device.take() {
            device.shutdown();
        }
    }

    // ——— Novedades de los hilos de fondo ———————————————————————

    pub fn poll(&mut self) -> Vec<Update> {
        let mut updates = Vec::new();
        if self.login_started.is_some_and(|t| t.elapsed() > LOGIN_TIMEOUT) {
            self.cancel_login(LibraryStatus::Failed("el login tardó demasiado".into()));
        }
        let events: Vec<DeviceEvent> = self
            .device
            .as_ref()
            .map(|(_, rx)| rx.try_iter().collect())
            .unwrap_or_default();
        for event in events {
            updates.extend(self.on_device_event(event));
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
                Some(Update::Notice("Autoriza la reproducción de Spotify en el navegador.".into()))
            }
            DeviceEvent::Connected => {
                self.playback = PlaybackStatus::Ready;
                None
            }
            DeviceEvent::Error(msg) => {
                log::error!("Spotify: {msg}");
                self.device = None;
                self.loading = false;
                self.playback = PlaybackStatus::Failed(msg.clone());
                self.playing.take().map(|_| Update::Disconnected(msg))
            }
            DeviceEvent::Position(ms) => {
                self.position_ms = ms;
                self.loading = false;
                self.failures = 0;
                None
            }
            // Un evento atrasado de otra canción no debe cambiar la actual.
            DeviceEvent::EndOfTrack(uri) => {
                (self.playing.as_ref() == Some(&uri)).then_some(Update::Ended)
            }
            DeviceEvent::Unavailable(uri) => {
                if self.playing.as_ref() != Some(&uri) {
                    return None;
                }
                self.failures += 1;
                let give_up = self.failures >= MAX_FAILURES;
                if give_up {
                    self.failures = 0;
                    self.stop();
                }
                Some(Update::Unavailable(give_up))
            }
        }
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
