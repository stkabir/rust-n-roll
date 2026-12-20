//! Spotify como fuente de la biblioteca: sesión de la Web API, canciones
//! guardadas, playlists, búsqueda y conexión del reproductor. No toca el audio
//! ni la UI: `poll` devuelve lo que la app tiene que hacer.

use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rspotify::model::{
    AdditionalType, FullEpisode, PlayableId, RepeatState, AlbumId, AlbumType, ArtistId, FullTrack, Image, LibraryId, Page, PlayableItem, PlaylistId,
    SearchResult, SearchType, ShowId, SimplifiedArtist, SimplifiedEpisode, SimplifiedTrack,
    TrackId,
};
use rspotify::prelude::*;
use rspotify::{AuthCodePkceSpotify, ClientResult};

use super::auth;
use super::device::{Device, DeviceEvent, PlayerOptions, Run, SpotifyRing, DEVICE_NAME};
use crate::config::Config;
use crate::song::Song;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(120);
/// Lanzamientos recientes que se juntan en la página de un artista.
const ARTIST_RELEASES: u32 = 20;
/// Tope por lista, para no encadenar peticiones sin fin.
const MAX_ITEMS: usize = 3000;
/// Fallas seguidas antes de dejar de saltar a la siguiente canción.
const MAX_FAILURES: u32 = 3;
/// Lo que puede tardar Spotify en cumplir una orden antes de darla por perdida.
const ORDER_TIMEOUT: Duration = Duration::from_secs(10);
/// El volumen se envía cuando deja de moverse.
const VOLUME_DELAY: Duration = Duration::from_millis(200);
/// Cada cuánto se pregunta qué suena en el otro equipo.
const REMOTE_POLL: Duration = Duration::from_secs(2);
/// Tras mandar la música a otro equipo, Spotify tarda en reportarlo.
const REMOTE_GRACE: Duration = Duration::from_secs(8);
/// Lo que se ignora el volumen del otro equipo tras moverlo aquí.
const REMOTE_VOLUME_HOLD: Duration = Duration::from_secs(3);
/// Errores seguidos al consultar antes de dejar de seguir al otro equipo.
const REMOTE_MAX_ERRORS: u32 = 5;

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
    /// Se cayó la conexión y se está recuperando sola.
    Reconnecting,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct RemotePlaylist {
    pub uri: String,
    pub name: String,
    pub owner: String,
    /// Id del dueño, para saber si la lista es tuya.
    pub owner_id: String,
    pub collaborative: bool,
    /// Canciones que Spotify dice que tiene.
    pub total: u32,
    pub art: Option<String>,
}

/// Álbum guardado, artista seguido o podcast guardado. Su `uri` dice cuál es:
/// `spotify:album:…`, `spotify:artist:…` o `spotify:show:…`.
#[derive(Clone, Debug)]
pub struct RemoteItem {
    pub uri: String,
    pub name: String,
    /// El artista de un álbum; vacío en artistas y podcasts.
    pub detail: String,
    pub art: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub id: String,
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

/// Lo que se sabe de la música que suena en otro equipo de la cuenta.
#[derive(Clone, Debug)]
pub struct Remote {
    pub device_id: String,
    pub device_name: String,
    pub song: Song,
    pub playing: bool,
    position_ms: u32,
    since: Instant,
    /// Volumen del otro equipo, en la misma escala que el de la app.
    volume: u16,
    pub shuffle: bool,
    pub repeat: (bool, bool),
}

impl Remote {
    /// Posición de ahora: lo último que dijo Spotify más lo que ha corrido.
    pub fn position_ms(&self) -> u32 {
        let elapsed = if self.playing { self.since.elapsed().as_millis() as u32 } else { 0 };
        let end = (self.song.duration * 1000.0) as u32;
        let now = self.position_ms.saturating_add(elapsed);
        if end > 0 { now.min(end) } else { now }
    }
}

/// Respuesta de `current_playback`, ya sin tipos de rspotify.
struct RemoteSnapshot {
    device_id: Option<String>,
    device_name: String,
    song: Option<Song>,
    playing: bool,
    position_ms: u32,
    volume: Option<u16>,
    shuffle: bool,
    repeat: (bool, bool),
}

/// Lo que la app debe hacer tras un `poll`.
pub enum Update {
    /// Cambiaron las canciones guardadas o las playlists.
    Library,
    /// Canciones de la playlist con esa URI.
    Playlist(String, Result<Vec<Song>, String>),
    /// Resultados del catálogo para esa búsqueda.
    Search(String, Vec<Song>),
    /// Álbumes, artistas y podcasts de esa búsqueda, con su tipo.
    SearchItems(String, Vec<(&'static str, RemoteItem)>),
    /// El álbum o artista de una canción, para abrirlo.
    Origin(&'static str, RemoteItem),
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
    /// Otro equipo empezó esta canción.
    Remote(Box<Song>),
    /// Lo que sigue en el otro equipo.
    RemoteQueue(Vec<Song>),
    /// Ya no suena nada en el otro equipo, o volvió a esta app.
    RemoteEnded,
    Notice(String),
}

/// Resultados de los hilos de fondo.
enum Fetch {
    LoggedIn,
    Liked(Vec<Song>),
    Playlists(Vec<RemotePlaylist>),
    Albums(Vec<RemoteItem>),
    Artists(Vec<RemoteItem>),
    Shows(Vec<RemoteItem>),
    Playlist(String, Result<Vec<Song>, String>),
    Search(String, Vec<Song>),
    SearchItems(String, Vec<(&'static str, RemoteItem)>),
    Origin(&'static str, RemoteItem),
    Profile(Profile),
    Outputs(Vec<Output>),
    /// La música se mandó a otro equipo.
    Transferred,
    Remote(Result<Option<RemoteSnapshot>, String>),
    RemoteQueue(Vec<Song>),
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
    pub albums: Vec<RemoteItem>,
    pub artists: Vec<RemoteItem>,
    pub shows: Vec<RemoteItem>,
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
    /// Caché, calidad y normalización. Cuentan desde la próxima conexión.
    pub options: PlayerOptions,
    /// Sin conexión: no se habla con Spotify y sus listas no se ven.
    offline: bool,
    /// Hay una sesión guardada, pero le faltan permisos que la app ahora pide.
    pub needs_permissions: bool,
    /// La música suena en otro equipo y la app la muestra y controla.
    pub remote: Option<Remote>,
    watching: Option<Instant>,
    remote_poll_at: Instant,
    remote_inflight: bool,
    remote_errors: u32,
    remote_volume_set: Option<Instant>,
}

impl Spotify {
    /// Recupera las sesiones guardadas, sin abrir el navegador.
    pub fn new(
        client_id: Option<String>,
        volume: f32,
        options: PlayerOptions,
        offline: bool,
    ) -> Self {
        let mut spotify = Self::disconnected(volume);
        spotify.options = options;
        spotify.offline = offline;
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
            albums: Vec::new(),
            artists: Vec::new(),
            shows: Vec::new(),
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
            options: PlayerOptions::default(),
            offline: false,
            needs_permissions: false,
            remote: None,
            watching: None,
            remote_poll_at: Instant::now(),
            remote_inflight: false,
            remote_errors: 0,
            remote_volume_set: None,
        }
    }

    pub fn set_client_id(&mut self, id: String) {
        let client = auth::build_client(&id, Config::dir().join("token.json"));
        let has_token = auth::restore_token(&client);
        self.needs_permissions = !has_token && Config::dir().join("token.json").is_file();
        self.api = Some(Api(Arc::new(Mutex::new(client))));
        self.client_id = Some(id);
        if has_token {
            self.library = LibraryStatus::Ready;
            self.load_library();
        } else {
            self.library = LibraryStatus::LoggedOut;
        }
    }

    pub fn is_offline(&self) -> bool {
        self.offline
    }

    /// Entra o sale del modo sin conexión. Al entrar se cierra el reproductor
    /// y se olvida lo traído de Spotify; al salir, se vuelve a pedir.
    pub fn set_offline(&mut self, on: bool) {
        if self.offline == on {
            return;
        }
        if on {
            self.stop();
            self.shutdown();
            self.offline = true;
            self.playback = PlaybackStatus::Off;
            self.liked.clear();
            self.playlists.clear();
            self.albums.clear();
            self.artists.clear();
            self.shows.clear();
            self.outputs = None;
        } else {
            self.offline = false;
            if self.library == LibraryStatus::Ready {
                self.load_library();
            }
            if Device::has_credentials(&Config::dir()) {
                self.connect(false);
            }
        }
    }

    /// La fuente activa de la app es Spotify.
    pub fn is_active(&self) -> bool {
        self.playing.is_some()
    }

    // ——— Biblioteca ———————————————————————————————————————————

    /// Corre una consulta en otro hilo; sus resultados llegan a `poll`.
    fn query(&self, f: impl FnOnce(&Api, &mpsc::Sender<Fetch>) + Send + 'static) {
        if self.offline {
            return;
        }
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
        self.load_collections();
        self.query(|api, tx| match api.call(|c| c.me()) {
            Ok(user) => {
                let name = user.display_name.unwrap_or_default();
                let art = user.images.as_deref().and_then(pick_image);
                let id = user.id.id().to_owned();
                let _ = tx.send(Fetch::Profile(Profile { id, name, art }));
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
                            owner_id: p.owner.id.id().to_owned(),
                            collaborative: p.collaborative,
                            total: p.items.total,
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

    /// Álbumes, artistas y podcasts. Si falla alguno (por ejemplo, falta un
    /// permiso de una sesión anterior), solo se queda sin esa sección.
    fn load_collections(&self) {
        self.query(|api, tx| {
            let albums = all_pages(
                |offset| api.call(|c| c.current_user_saved_albums_manual(None, Some(50), Some(offset))),
                |_| {},
            );
            match albums {
                Ok(items) => {
                    let items = items
                        .into_iter()
                        .map(|a| RemoteItem {
                            uri: a.album.id.uri(),
                            detail: artist_names(&a.album.artists),
                            art: pick_image(&a.album.images),
                            name: a.album.name,
                        })
                        .collect();
                    let _ = tx.send(Fetch::Albums(items));
                }
                Err(err) => log::warn!("Spotify: álbumes: {err}"),
            }
        });
        self.query(|api, tx| match followed_artists(api) {
            Ok(items) => {
                let items = items
                    .into_iter()
                    .map(|a| RemoteItem {
                        uri: a.id.uri(),
                        art: pick_image(&a.images),
                        name: a.name,
                        detail: String::new(),
                    })
                    .collect();
                let _ = tx.send(Fetch::Artists(items));
            }
            Err(err) => log::warn!("Spotify: artistas: {err}"),
        });
        self.query(|api, tx| {
            let shows = all_pages(
                |offset| api.call(|c| c.get_saved_show_manual(Some(50), Some(offset))),
                |_| {},
            );
            match shows {
                Ok(items) => {
                    let items = items
                        .into_iter()
                        .map(|s| RemoteItem {
                            uri: s.show.id.uri(),
                            // Spotify ya no entrega quién lo publica.
                            detail: String::new(),
                            art: pick_image(&s.show.images),
                            name: s.show.name,
                        })
                        .collect();
                    let _ = tx.send(Fetch::Shows(items));
                }
                Err(err) => log::warn!("Spotify: podcasts: {err}"),
            }
        });
    }

    /// Canciones de una lista, un álbum, un artista o un podcast, según su URI.
    pub fn load_playlist(&self, uri: String) {
        self.query(move |api, tx| {
            let songs = collection_songs(api, &uri);
            let _ = tx.send(Fetch::Playlist(uri, songs));
        });
    }

    /// Busca el álbum (o el primer artista) de una canción para abrirlo.
    pub fn find_origin(&self, song: String, artist: bool) {
        self.query(move |api, tx| {
            let Ok(id) = TrackId::from_id_or_uri(&song) else {
                return;
            };
            let track = match api.call(|c| c.track(id.as_ref(), None)) {
                Ok(track) => track,
                Err(err) => {
                    log::warn!("Spotify: canción: {err}");
                    let _ = tx.send(Fetch::Notice("No se pudo abrir desde Spotify.".into()));
                    return;
                }
            };
            let item = if artist {
                track.artists.first().and_then(|a| {
                    let uri = a.id.as_ref()?.uri();
                    Some(("Artista", RemoteItem { uri, name: a.name.clone(), detail: String::new(), art: None }))
                })
            } else {
                track.album.id.as_ref().map(|id| {
                    ("Álbum", RemoteItem {
                        uri: id.uri(),
                        name: track.album.name.clone(),
                        detail: artist_names(&track.album.artists),
                        art: pick_image(&track.album.images),
                    })
                })
            };
            if let Some((kind, item)) = item {
                let _ = tx.send(Fetch::Origin(kind, item));
            }
        });
    }

    /// ¿Puedes cambiar esta lista? Es tuya o colaborativa.
    pub fn can_edit(&self, uri: &str) -> bool {
        self.library == LibraryStatus::Ready
            && !self.offline
            && self.playlists.iter().any(|p| {
                p.uri == uri && (p.collaborative || (!p.owner_id.is_empty() && p.owner_id == self.profile.id))
            })
    }

    /// ¿La lista abierta tiene todas sus canciones a la vista? Si Spotify
    /// esconde algunas, las posiciones no coinciden y no se puede reordenar.
    pub fn is_complete(&self, uri: &str, shown: usize) -> bool {
        self.playlists.iter().any(|p| p.uri == uri && p.total as usize == shown)
    }

    /// Cambia una lista de Spotify y, al terminar, la vuelve a pedir.
    fn edit_playlist(
        &self,
        uri: String,
        f: impl FnOnce(&AuthCodePkceSpotify, PlaylistId<'_>) -> ClientResult<()> + Send + 'static,
    ) {
        self.query(move |api, tx| {
            let Ok(id) = PlaylistId::from_id_or_uri(&uri) else {
                return;
            };
            match api.call(|c| f(c, id.as_ref())) {
                Ok(()) => {
                    let songs = playlist_songs(api, &uri);
                    let _ = tx.send(Fetch::Playlist(uri, songs));
                }
                Err(err) => {
                    log::warn!("Spotify: editar lista: {err}");
                    let _ = tx.send(Fetch::Notice("No se pudo cambiar la lista en Spotify.".into()));
                }
            }
        });
    }

    /// Agrega canciones (por URI) al final de una lista de Spotify.
    pub fn add_to_playlist(&self, uri: String, songs: Vec<String>) {
        self.edit_playlist(uri, move |c, id| {
            let ids: Vec<TrackId> = songs.iter().filter_map(|s| TrackId::from_id_or_uri(s).ok()).collect();
            if ids.is_empty() {
                return Ok(());
            }
            c.playlist_add_items(id, ids.into_iter().map(PlayableId::Track), None).map(|_| ())
        });
    }

    /// Quita una canción de una lista de Spotify, donde esté.
    pub fn remove_from_playlist(&self, uri: String, song: String) {
        self.edit_playlist(uri, move |c, id| {
            let Ok(track) = TrackId::from_id_or_uri(&song) else {
                return Ok(());
            };
            c.playlist_remove_all_occurrences_of_items(id, [PlayableId::Track(track)], None).map(|_| ())
        });
    }

    /// Mueve la canción de la posición `from` a la posición `to` de la lista.
    pub fn move_in_playlist(&self, uri: String, from: usize, to: usize) {
        // Spotify cuenta el lugar de inserción antes de quitar la canción.
        let before = if to > from { to + 1 } else { to };
        self.edit_playlist(uri, move |c, id| {
            c.playlist_reorder_items(id, Some(from as i32), Some(before as i32), Some(1), None).map(|_| ())
        });
    }

    /// Busca en el catálogo. Sin sesión no hace nada.
    pub fn search(&self, text: String) {
        if self.library != LibraryStatus::Ready {
            return;
        }
        let words = text.clone();
        self.query(move |api, tx| {
            let kinds = [SearchType::Album, SearchType::Artist, SearchType::Show];
            let result = api.call(|c| c.search_multiple(&words, kinds, None, None, Some(5), None));
            match result {
                Ok(found) => {
                    let mut items = Vec::new();
                    for album in found.albums.into_iter().flat_map(|p| p.items) {
                        let Some(id) = album.id else { continue };
                        items.push(("Álbum", RemoteItem {
                            uri: id.uri(),
                            detail: artist_names(&album.artists),
                            art: pick_image(&album.images),
                            name: album.name,
                        }));
                    }
                    for artist in found.artists.into_iter().flat_map(|p| p.items) {
                        items.push(("Artista", RemoteItem {
                            uri: artist.id.uri(),
                            art: pick_image(&artist.images),
                            name: artist.name,
                            detail: String::new(),
                        }));
                    }
                    for show in found.shows.into_iter().flat_map(|p| p.items) {
                        items.push(("Podcast", RemoteItem {
                            uri: show.id.uri(),
                            art: pick_image(&show.images),
                            name: show.name,
                            detail: String::new(),
                        }));
                    }
                    let _ = tx.send(Fetch::SearchItems(words, items));
                }
                Err(err) => log::warn!("Spotify: búsqueda de álbumes: {err}"),
            }
        });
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
        self.refresh_outputs();
    }

    /// Vuelve a consultar los equipos sin vaciar la lista que se ve.
    pub fn refresh_outputs(&self) {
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
            match api.call(|c| c.transfer_playback(&output.id, Some(true))) {
                // Si vuelve a esta app, el reproductor propio se encarga.
                Ok(()) if !output.is_this_app() => {
                    let _ = tx.send(Fetch::Transferred);
                }
                Ok(()) => {}
                Err(err) => {
                    log::warn!("Spotify: transferir: {err}");
                    let text = format!("No se pudo mandar la música a {}.", output.name);
                    let _ = tx.send(Fetch::Notice(text));
                }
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
        let far = self.remote.as_ref().map(|r| r.volume);
        let remote = match (far, &self.device) {
            (Some(far), _) => far,
            (None, Some((device, _))) => device.volume(),
            _ => return,
        };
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
            if far.is_some() {
                self.remote_set_volume(local);
            } else if let Some((device, _)) = &self.device {
                device.set_volume(local);
            }
        }
    }

    // ——— Música en otro equipo ———————————————————————————————————

    /// Empieza a mostrar y controlar lo que suena en otro equipo.
    pub fn watch_remote(&mut self) {
        if self.api.is_none() || self.offline {
            return;
        }
        self.watching = Some(Instant::now());
        self.remote_poll_at = Instant::now();
        self.remote_errors = 0;
    }

    /// Deja de seguir al otro equipo; lo que suene allá sigue sonando.
    pub fn unwatch_remote(&mut self) {
        self.watching = None;
        self.remote = None;
        self.remote_inflight = false;
    }

    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    fn poll_remote(&mut self) {
        if self.watching.is_none() || self.remote_inflight || Instant::now() < self.remote_poll_at {
            return;
        }
        self.remote_inflight = true;
        self.remote_poll_at = Instant::now() + REMOTE_POLL;
        self.query(|api, tx| {
            let result = api
                .call(|c| c.current_playback(None, Some(&[AdditionalType::Episode])))
                .map(|playback| playback.map(snapshot))
                .map_err(|err| err.to_string());
            let _ = tx.send(Fetch::Remote(result));
        });
    }

    /// Lo que sigue en el otro equipo.
    fn load_remote_queue(&self) {
        self.query(|api, tx| match api.call(|c| c.current_user_queue()) {
            Ok(queue) => {
                let songs = queue.queue.into_iter().take(MAX_ITEMS).filter_map(playable_song).collect();
                let _ = tx.send(Fetch::RemoteQueue(songs));
            }
            Err(err) => log::warn!("Spotify: cola remota: {err}"),
        });
    }

    /// Manda una orden al otro equipo y vuelve a preguntar pronto.
    fn remote_command(
        &mut self,
        f: impl FnOnce(&AuthCodePkceSpotify, &str) -> ClientResult<()> + Send + 'static,
    ) {
        let Some(remote) = &self.remote else {
            return;
        };
        let id = remote.device_id.clone();
        self.remote_poll_at = Instant::now() + Duration::from_millis(600);
        self.query(move |api, tx| {
            if let Err(err) = api.call(|c| f(c, &id)) {
                log::warn!("Spotify: control remoto: {err}");
                let _ = tx.send(Fetch::Notice("No se pudo controlar el otro equipo.".into()));
            }
        });
    }

    pub fn remote_play(&mut self) {
        if let Some(remote) = &mut self.remote {
            remote.playing = true;
            remote.since = Instant::now();
        }
        self.remote_command(|c, id| c.resume_playback(Some(id), None));
    }

    pub fn remote_pause(&mut self) {
        if let Some(remote) = &mut self.remote {
            remote.position_ms = remote.position_ms();
            remote.playing = false;
        }
        self.remote_command(|c, id| c.pause_playback(Some(id)));
    }

    pub fn remote_next(&mut self) {
        self.remote_command(|c, id| c.next_track(Some(id)));
    }

    pub fn remote_previous(&mut self) {
        self.remote_command(|c, id| c.previous_track(Some(id)));
    }

    pub fn remote_seek(&mut self, position_ms: u32) {
        if let Some(remote) = &mut self.remote {
            remote.position_ms = position_ms;
            remote.since = Instant::now();
        }
        let position = chrono::Duration::milliseconds(position_ms as i64);
        self.remote_command(move |c, id| c.seek_track(position, Some(id)));
    }

    pub fn remote_shuffle(&mut self, on: bool) {
        if let Some(remote) = &mut self.remote {
            remote.shuffle = on;
        }
        self.remote_command(move |c, id| c.shuffle(on, Some(id)));
    }

    pub fn remote_repeat(&mut self, all: bool, one: bool) {
        if let Some(remote) = &mut self.remote {
            remote.repeat = (all, one);
        }
        let state = match (all, one) {
            (_, true) => RepeatState::Track,
            (true, _) => RepeatState::Context,
            _ => RepeatState::Off,
        };
        self.remote_command(move |c, id| c.repeat(state, Some(id)));
    }

    fn remote_set_volume(&mut self, volume: u16) {
        let percent = (volume as u32 * 100 / u16::MAX as u32) as u8;
        if let Some(remote) = &mut self.remote {
            remote.volume = volume;
        }
        self.remote_volume_set = Some(Instant::now());
        self.remote_command(move |c, id| c.volume(percent, Some(id)));
    }

    /// Una consulta de `current_playback` llegó.
    fn on_remote(&mut self, result: Result<Option<RemoteSnapshot>, String>) -> Option<Update> {
        self.remote_inflight = false;
        let since = self.watching?;
        let snapshot = match result {
            Ok(snapshot) => {
                self.remote_errors = 0;
                snapshot
            }
            Err(err) => {
                log::warn!("Spotify: estado remoto: {err}");
                self.remote_errors += 1;
                if self.remote_errors < REMOTE_MAX_ERRORS {
                    return None;
                }
                None
            }
        };
        let valid = snapshot
            .filter(|s| s.device_name != DEVICE_NAME && s.device_id.is_some() && s.song.is_some());
        let Some(snap) = valid else {
            // Justo después de mandarla, todavía no aparece.
            if self.remote.is_none() && since.elapsed() < REMOTE_GRACE && self.remote_errors == 0 {
                return None;
            }
            self.watching = None;
            return self.remote.take().map(|_| Update::RemoteEnded);
        };
        let (song, device_id) = (snap.song?, snap.device_id?);
        let changed = self.remote.as_ref().is_none_or(|r| r.song.id != song.id);
        let held = self.remote_volume_set.is_some_and(|at| at.elapsed() < REMOTE_VOLUME_HOLD);
        let volume = match (&self.remote, snap.volume) {
            (Some(old), _) if held => old.volume,
            (_, Some(volume)) => volume,
            (Some(old), None) => old.volume,
            (None, None) => self.volume,
        };
        self.remote = Some(Remote {
            device_id,
            device_name: snap.device_name,
            song: song.clone(),
            playing: snap.playing,
            position_ms: snap.position_ms,
            since: Instant::now(),
            volume,
            shuffle: snap.shuffle,
            repeat: snap.repeat,
        });
        if changed {
            self.load_remote_queue();
            return Some(Update::Remote(Box::new(song)));
        }
        None
    }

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
        self.poll_remote();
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

fn collection_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    if uri.starts_with("spotify:album:") {
        album_songs(api, uri)
    } else if uri.starts_with("spotify:artist:") {
        artist_songs(api, uri)
    } else if uri.starts_with("spotify:show:") {
        show_songs(api, uri)
    } else {
        playlist_songs(api, uri)
    }
}

fn album_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    let id = AlbumId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let album = api.call(|c| c.album(id.as_ref(), None)).map_err(|err| err.to_string())?;
    let (artists, art) = (artist_names(&album.artists), pick_image(&album.images));
    let tracks = all_pages(
        |offset| api.call(|c| c.album_track_manual(id.as_ref(), None, Some(50), Some(offset))),
        |_| {},
    )?;
    Ok(tracks
        .into_iter()
        .filter_map(|track| album_song(track, &album.name, &artists, art.clone()))
        .collect())
}

/// Últimos lanzamientos del artista. Spotify quitó sus canciones más
/// populares, así que se juntan las pistas de sus discos más recientes.
fn artist_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    let id = ArtistId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let releases = api
        .call(|c| {
            let kinds = [AlbumType::Album, AlbumType::Single];
            c.artist_albums_manual(id.as_ref(), kinds, None, Some(ARTIST_RELEASES), Some(0))
        })
        .map_err(|err| err.to_string())?;
    let mut songs = Vec::new();
    for album in releases.items {
        let Some(album_id) = album.id else {
            continue;
        };
        let (artists, art) = (artist_names(&album.artists), pick_image(&album.images));
        match api.call(|c| c.album_track_manual(album_id.as_ref(), None, Some(50), Some(0))) {
            Ok(page) => songs.extend(
                page.items
                    .into_iter()
                    .filter_map(|track| album_song(track, &album.name, &artists, art.clone())),
            ),
            Err(err) => log::warn!("Spotify: pistas de {}: {err}", album.name),
        }
    }
    Ok(songs)
}

fn show_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    let id = ShowId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let show = api.call(|c| c.get_a_show(id.as_ref(), None)).map_err(|err| err.to_string())?;
    let art = pick_image(&show.images);
    let episodes = all_pages(
        |offset| {
            api.call(|c| c.get_shows_episodes_manual(id.as_ref(), None, Some(50), Some(offset)))
        },
        |_| {},
    )?;
    Ok(episodes
        .into_iter()
        .map(|episode| episode_song(episode, &show.name, art.clone()))
        .collect())
}

/// Artistas seguidos. Spotify los pagina con un cursor, no con posiciones.
fn followed_artists(api: &Api) -> Result<Vec<rspotify::model::FullArtist>, String> {
    let mut items = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = api
            .call(|c| c.current_user_followed_artists(after.as_deref(), Some(50)))
            .map_err(|err| err.to_string())?;
        let next = page.cursors.and_then(|cursor| cursor.after);
        let empty = page.items.is_empty();
        items.extend(page.items);
        match next {
            Some(next) if !empty && items.len() < MAX_ITEMS => after = Some(next),
            _ => return Ok(items),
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

fn snapshot(playback: rspotify::model::CurrentPlaybackContext) -> RemoteSnapshot {
    let repeat = match playback.repeat_state {
        RepeatState::Track => (false, true),
        RepeatState::Context => (true, false),
        RepeatState::Off => (false, false),
    };
    RemoteSnapshot {
        device_id: playback.device.id,
        device_name: playback.device.name,
        song: playback.item.and_then(playable_song),
        playing: playback.is_playing,
        position_ms: playback.progress.map_or(0, |p| p.num_milliseconds().max(0) as u32),
        volume: playback.device.volume_percent.map(|v| (v.min(100) * u16::MAX as u32 / 100) as u16),
        shuffle: playback.shuffle_state,
        repeat,
    }
}

fn playable_song(item: PlayableItem) -> Option<Song> {
    match item {
        PlayableItem::Track(track) => to_song(track),
        PlayableItem::Episode(episode) => Some(full_episode_song(episode)),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

fn full_episode_song(episode: FullEpisode) -> Song {
    let show = episode.show.name.clone();
    Song {
        id: episode.id.uri(),
        artist: show.clone(),
        artists: vec![show.clone()],
        album: show,
        art: pick_image(&episode.images).or_else(|| pick_image(&episode.show.images)),
        title: episode.name,
        duration: episode.duration.num_milliseconds() as f32 / 1000.0,
        ..Default::default()
    }
}

fn artist_names(artists: &[SimplifiedArtist]) -> String {
    artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Pista de un álbum: el álbum y la portada vienen del álbum, no de la pista.
fn album_song(
    track: SimplifiedTrack,
    album: &str,
    album_artist: &str,
    art: Option<String>,
) -> Option<Song> {
    Some(Song {
        id: track.id?.uri(),
        artist: artist_names(&track.artists),
        artists: track.artists.iter().map(|a| a.name.clone()).collect(),
        album_artist: album_artist.to_owned(),
        album: album.to_owned(),
        art,
        title: track.name,
        track: Some(track.track_number),
        duration: track.duration.num_milliseconds() as f32 / 1000.0,
        quality: None,
    })
}

/// Episodio de un podcast: el show va de artista y de álbum.
fn episode_song(episode: SimplifiedEpisode, show: &str, show_art: Option<String>) -> Song {
    Song {
        id: episode.id.uri(),
        artist: show.to_owned(),
        artists: vec![show.to_owned()],
        album: show.to_owned(),
        art: pick_image(&episode.images).or(show_art),
        title: episode.name,
        duration: episode.duration.num_milliseconds() as f32 / 1000.0,
        ..Default::default()
    }
}

fn to_song(track: FullTrack) -> Option<Song> {
    Some(Song {
        id: track.id?.uri(),
        artist: artist_names(&track.artists),
        artists: track.artists.iter().map(|a| a.name.clone()).collect(),
        album_artist: artist_names(&track.album.artists),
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
    fn album_track_takes_album_and_cover_from_the_album() {
        let track: SimplifiedTrack = serde_json::from_str(
            r#"{"artists":[{"name":"Ana","external_urls":{}},{"name":"Beto","external_urls":{}}],"disc_number":1,"duration_ms":61500,
                "explicit":false,"external_urls":{},"id":"4uLU6hMCjMI75M1A2tKUQC","is_local":false,
                "name":"Canción","track_number":3}"#,
        )
        .unwrap();
        let song = album_song(track, "Disco", "Ana", Some("cover".into())).unwrap();
        assert_eq!(song.id, "spotify:track:4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!((song.album.as_str(), song.album_artist.as_str()), ("Disco", "Ana"));
        assert_eq!(song.artist, "Ana, Beto");
        assert_eq!((song.art.as_deref(), song.track), (Some("cover"), Some(3)));
        assert_eq!(song.duration, 61.5);
    }

    #[test]
    fn episode_uses_the_show_as_artist_and_album() {
        let episode: SimplifiedEpisode = serde_json::from_str(
            r#"{"description":"","duration_ms":90000,"explicit":false,"external_urls":{},
                "href":"","id":"512ojhOuo1ktJprKbVcKyQ","images":[],"is_externally_hosted":false,
                "is_playable":true,"language":"es","languages":[],"name":"Episodio 1",
                "release_date":"2025-01-01","release_date_precision":"day"}"#,
        )
        .unwrap();
        let song = episode_song(episode, "Mi podcast", Some("cover".into()));
        assert_eq!(song.id, "spotify:episode:512ojhOuo1ktJprKbVcKyQ");
        assert_eq!((song.artist.as_str(), song.album.as_str()), ("Mi podcast", "Mi podcast"));
        assert_eq!(song.art.as_deref(), Some("cover"));
        assert_eq!(song.web_url().unwrap(), "https://open.spotify.com/episode/512ojhOuo1ktJprKbVcKyQ");
    }

    fn snap(device: &str, id: &str, playing: bool) -> Result<Option<RemoteSnapshot>, String> {
        Ok(Some(RemoteSnapshot {
            device_id: Some("dev".into()),
            device_name: device.into(),
            song: Some(song(id, id, 100)),
            playing,
            position_ms: 5_000,
            volume: Some(u16::MAX / 2),
            shuffle: false,
            repeat: (false, false),
        }))
    }

    #[test]
    fn music_on_another_device_is_followed_until_it_ends_or_comes_back() {
        let mut spotify = Spotify::disconnected(0.5);
        spotify.watching = Some(Instant::now());
        // Aún no aparece: se espera.
        assert!(spotify.on_remote(Ok(None)).is_none());
        assert!(spotify.watching.is_some());

        assert!(matches!(spotify.on_remote(snap("Celular", "a", true)), Some(Update::Remote(s)) if s.id == "a"));
        assert!(spotify.is_remote());
        // La misma canción no avisa otra vez, pero sí actualiza el estado.
        assert!(spotify.on_remote(snap("Celular", "a", false)).is_none());
        assert!(!spotify.remote.as_ref().unwrap().playing);
        assert!(matches!(spotify.on_remote(snap("Celular", "b", true)), Some(Update::Remote(s)) if s.id == "b"));

        // Volvió a esta app: se deja de seguir.
        assert!(matches!(spotify.on_remote(snap(DEVICE_NAME, "b", true)), Some(Update::RemoteEnded)));
        assert!(!spotify.is_remote() && spotify.watching.is_none());
    }

    #[test]
    fn offline_mode_drops_spotify_content_and_stops_asking() {
        let mut spotify = own_run();
        spotify.liked = vec![song("a", "a", 1)];
        spotify.albums = vec![RemoteItem { uri: "x".into(), name: "x".into(), detail: String::new(), art: None }];
        spotify.set_offline(true);
        assert!(spotify.is_offline() && !spotify.is_active());
        assert!(spotify.liked.is_empty() && spotify.albums.is_empty());
        // Sin conexión, pedir una canción no conecta nada.
        assert!(spotify.load(Run {
            uris: vec!["a".into()],
            index: 0,
            repeat_all: false,
            repeat_one: false,
            shuffle: false,
            seek_ms: 0,
            start_playing: true,
        })
        .is_none());
        assert_eq!(spotify.playback, PlaybackStatus::Off);
    }

    #[test]
    fn a_reconnection_keeps_the_song_and_its_queue() {
        let mut spotify = own_run();
        spotify.on_device_event(playing("a"));
        assert!(matches!(spotify.on_device_event(DeviceEvent::Reconnecting), Some(Update::Notice(_))));
        assert!(spotify.is_playing("a"));
        assert!(spotify.on_device_event(DeviceEvent::Reconnected).is_none());
        assert!(spotify.loading);
        assert!(matches!(spotify.on_device_event(playing("a")), Some(Update::Playing(_))));
        assert!(!spotify.loading);
        assert!(!spotify.is_following());
        assert!(spotify.continues_with(Some(&song("b", "b", 1))));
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
