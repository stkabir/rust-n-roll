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

mod convert;
mod devices;
mod events;
mod library;
mod playback;
use convert::*;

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
