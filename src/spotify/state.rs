//! Estado de Spotify: sesión de la biblioteca (Web API), conexión del
//! reproductor, lista abierta y cola. No toca el audio ni la UI: `poll`
//! devuelve lo que la app tiene que hacer.

use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rspotify::model::{FullTrack, Page, PlayableItem, PlaylistId};
use rspotify::prelude::*;
use rspotify::{AuthCodePkceSpotify, ClientResult};

use super::device::{Device, DeviceEvent, SpotifyRing};
use super::{auth, SpotifyItem};
use crate::config::Config;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(120);
/// Tope por lista, para no encadenar peticiones sin fin.
const MAX_ITEMS: usize = 1000;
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

#[derive(Clone, Debug, PartialEq)]
pub struct Playlist {
    /// `None` = canciones que me gustan.
    pub uri: Option<String>,
    pub name: String,
}

/// Lista abierta en la vista; `items` es `None` mientras carga.
pub struct OpenList {
    pub playlist: Playlist,
    pub items: Option<Vec<SpotifyItem>>,
}

/// Lo que la app debe hacer tras un `poll`.
pub enum Update {
    /// Terminó la canción (o no se pudo cargar): pasar a la siguiente.
    Advance,
    Cover(Vec<u8>),
    /// Ya no hay reproducción de Spotify.
    Stopped,
    Notice(String),
}

/// Resultados de los hilos de fondo.
enum Fetch {
    LoggedIn,
    Playlists(Vec<Playlist>),
    Items(Option<String>, Result<Vec<SpotifyItem>, String>),
    /// Portada de la canción con esa URI.
    Cover(String, Vec<u8>),
    LibraryErr(String),
}

pub struct Spotify {
    client: Option<Arc<Mutex<AuthCodePkceSpotify>>>,
    pub client_id: Option<String>,
    pub client_input: String,
    pub library: LibraryStatus,
    pub playback: PlaybackStatus,
    login_started: Option<Instant>,
    device: Option<(Device, mpsc::Receiver<DeviceEvent>)>,
    tx: mpsc::Sender<Fetch>,
    rx: mpsc::Receiver<Fetch>,
    pub playlists: Vec<Playlist>,
    pub open: Option<OpenList>,
    pub queue: Vec<SpotifyItem>,
    pub index: usize,
    /// La fuente activa de la app es Spotify.
    pub playing: bool,
    pub position_ms: u32,
    failures: u32,
}

impl Spotify {
    /// Recupera las sesiones guardadas, sin abrir el navegador.
    pub fn new(client_id: Option<String>) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut spotify = Self {
            client: None,
            client_id: None,
            client_input: String::new(),
            library: LibraryStatus::NoClientId,
            playback: PlaybackStatus::Off,
            login_started: None,
            device: None,
            tx,
            rx,
            playlists: Vec::new(),
            open: None,
            queue: Vec::new(),
            index: 0,
            playing: false,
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
        self.client = Some(Arc::new(Mutex::new(client)));
        self.client_id = Some(id);
        if has_token {
            self.library = LibraryStatus::Ready;
            self.load_playlists();
        } else {
            self.library = LibraryStatus::LoggedOut;
        }
    }

    /// Canción de Spotify que suena ahora.
    pub fn now(&self) -> Option<&SpotifyItem> {
        self.queue.get(self.index).filter(|_| self.playing)
    }

    // ——— Biblioteca ———————————————————————————————————————————

    /// Corre una consulta en otro hilo y manda su resultado a `poll`.
    fn query(&self, f: impl FnOnce(&mut AuthCodePkceSpotify) -> Fetch + Send + 'static) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut client = client.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = tx.send(f(&mut client));
        });
    }

    pub fn login(&mut self) {
        self.library = LibraryStatus::LoginPending;
        self.login_started = Some(Instant::now());
        self.query(|client| match auth::login_blocking(client) {
            Ok(()) => Fetch::LoggedIn,
            Err(err) => Fetch::LibraryErr(format!("{err:#}")),
        });
    }

    /// Abandona el login pendiente y libera su puerto local.
    pub fn cancel_login(&mut self, status: LibraryStatus) {
        self.login_started = None;
        self.library = status;
        auth::cancel_login(auth::LIBRARY_PORT);
    }

    fn load_playlists(&self) {
        self.query(|client| {
            let pages = all_pages(|offset| {
                client.current_user_playlists_manual(Some(50), Some(offset))
            });
            match pages {
                Ok(items) => Fetch::Playlists(
                    items
                        .into_iter()
                        .map(|p| Playlist { uri: Some(p.id.uri()), name: p.name })
                        .collect(),
                ),
                Err(err) => Fetch::LibraryErr(err),
            }
        });
    }

    /// Abre una lista para ver sus canciones; no cambia lo que suena.
    pub fn open(&mut self, playlist: Playlist) {
        let uri = playlist.uri.clone();
        self.open = Some(OpenList { playlist, items: None });
        self.query(move |client| {
            let items = match &uri {
                None => all_pages(|offset| {
                    client.current_user_saved_tracks_manual(None, Some(50), Some(offset))
                })
                .map(|saved| saved.into_iter().filter_map(|s| to_item(s.track)).collect()),
                Some(uri) => playlist_items(client, uri),
            };
            Fetch::Items(uri, items)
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

    /// Carga la canción `i` de la cola, conectando si hace falta. `flush`
    /// corta lo que suena; sin él, la anterior termina completa.
    pub fn play(&mut self, i: usize, flush: bool) -> Option<Arc<SpotifyRing>> {
        let item = self.queue.get(i)?;
        let (uri, art_url) = (item.uri.clone(), item.art_url.clone());
        if self.device.is_none() {
            self.connect(true);
        }
        let (device, _) = self.device.as_ref()?;
        device.load(&uri, flush);
        self.index = i;
        self.playing = true;
        self.position_ms = 0;

        if let Some(url) = art_url {
            let tx = self.tx.clone();
            std::thread::spawn(move || match fetch_bytes(&url) {
                Ok(bytes) => {
                    let _ = tx.send(Fetch::Cover(uri, bytes));
                }
                Err(err) => log::warn!("Spotify: portada: {err:#}"),
            });
        }
        Some(device.ring.clone())
    }

    pub fn seek(&mut self, position_ms: u32) {
        if let Some((device, _)) = &self.device {
            device.seek(position_ms);
            self.position_ms = position_ms;
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        if let Some((device, _)) = &self.device {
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
            self.on_device_event(event, &mut updates);
        }
        let fetches: Vec<Fetch> = self.rx.try_iter().collect();
        for fetch in fetches {
            self.on_fetch(fetch, &mut updates);
        }
        updates
    }

    fn on_device_event(&mut self, event: DeviceEvent, updates: &mut Vec<Update>) {
        match event {
            DeviceEvent::WaitingLogin => self.playback = PlaybackStatus::WaitingLogin,
            DeviceEvent::Connected => self.playback = PlaybackStatus::Ready,
            DeviceEvent::Error(msg) => {
                log::error!("Spotify: {msg}");
                self.device = None;
                self.playback = PlaybackStatus::Failed(msg);
                if std::mem::take(&mut self.playing) {
                    updates.push(Update::Stopped);
                }
            }
            DeviceEvent::Position(ms) => {
                self.position_ms = ms;
                self.failures = 0;
            }
            // Un evento atrasado de otra canción no debe cambiar la actual.
            DeviceEvent::EndOfTrack(uri) => {
                if self.now().is_some_and(|t| t.uri == uri) {
                    updates.push(Update::Advance);
                }
            }
            DeviceEvent::Unavailable(uri) => {
                let Some(title) = self.now().filter(|t| t.uri == uri).map(|t| t.title.clone())
                else {
                    return;
                };
                self.failures += 1;
                if self.failures < MAX_FAILURES {
                    updates.push(Update::Notice(format!("\"{title}\" no está disponible")));
                    updates.push(Update::Advance);
                } else {
                    self.failures = 0;
                    self.playing = false;
                    updates.push(Update::Stopped);
                    updates.push(Update::Notice(
                        "Spotify no entregó las últimas canciones. Revisa tu conexión y que \
                         la cuenta sea Premium."
                            .into(),
                    ));
                }
            }
        }
    }

    fn on_fetch(&mut self, fetch: Fetch, updates: &mut Vec<Update>) {
        match fetch {
            Fetch::LoggedIn => {
                self.login_started = None;
                self.library = LibraryStatus::Ready;
                self.load_playlists();
            }
            Fetch::Playlists(playlists) => self.playlists = playlists,
            Fetch::Items(uri, result) => {
                // Ignorar la respuesta si ya se abrió otra lista.
                let Some(open) = self.open.as_mut().filter(|o| o.playlist.uri == uri) else {
                    return;
                };
                open.items = Some(result.unwrap_or_else(|err| {
                    log::warn!("Spotify: {err}");
                    updates.push(Update::Notice(format!(
                        "No se pudo abrir \"{}\": {err}",
                        open.playlist.name
                    )));
                    Vec::new()
                }));
            }
            Fetch::Cover(uri, bytes) => {
                if self.now().is_some_and(|t| t.uri == uri) {
                    updates.push(Update::Cover(bytes));
                }
            }
            Fetch::LibraryErr(msg) => {
                log::warn!("Spotify: {msg}");
                // Si el usuario canceló, el estado ya es otro.
                if matches!(self.library, LibraryStatus::LoginPending | LibraryStatus::Ready) {
                    self.login_started = None;
                    self.library = LibraryStatus::Failed(msg);
                }
            }
        }
    }
}

/// Junta todas las páginas de una consulta.
fn all_pages<T: serde::de::DeserializeOwned>(fetch: impl Fn(u32) -> ClientResult<Page<T>>) -> Result<Vec<T>, String> {
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let page = fetch(offset).map_err(|err| err.to_string())?;
        let count = page.items.len();
        offset += count as u32;
        items.extend(page.items);
        if count == 0 || page.next.is_none() || items.len() >= MAX_ITEMS {
            return Ok(items);
        }
    }
}

fn playlist_items(client: &AuthCodePkceSpotify, uri: &str) -> Result<Vec<SpotifyItem>, String> {
    let id = PlaylistId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let items = all_pages(|offset| {
        client.playlist_items_manual(id.as_ref(), None, None, Some(100), Some(offset))
    })?;
    Ok(items
        .into_iter()
        .filter_map(|i| match i.item {
            Some(PlayableItem::Track(track)) => to_item(track),
            _ => None,
        })
        .collect())
}

fn to_item(track: FullTrack) -> Option<SpotifyItem> {
    Some(SpotifyItem {
        uri: track.id?.uri(),
        title: track.name,
        artists: track
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        album: track.album.name,
        duration_ms: track.duration.num_milliseconds() as u32,
        art_url: track.album.images.first().map(|i| i.url.clone()),
    })
}

fn fetch_bytes(url: &str) -> anyhow::Result<Vec<u8>> {
    Ok(ureq::get(url).call()?.body_mut().read_to_vec()?)
}
