//! Estado de la app y reproducción. La interfaz vive en `ui`.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use veeet::viz::{AnalysisFrame, AnalysisSettings, Analyzer, VisualCfg, VisualPreset};

use crate::art::{self, ArtCache};
use crate::avatar::{self, Avatar};
use crate::config::{write_file, Config, UiPrefs};
use crate::themes::Colors;
use crate::engine::{Engine, Track};
use crate::eq::EQ_RANGE;
use crate::library::{self, ScanEvent};
use crate::playlist;
use crate::presets::{self, PresetEntry};
use crate::scene_shuffle::SceneShuffle;
use crate::lyrics::Lyrics;
use crate::queue::{Queue, Repeat, Snapshot};
use crate::smtc::{Smtc, SmtcCommand};
use crate::song::{self, fold, Group, Song};
#[cfg(windows)]
use crate::taskbar::Taskbar;
use crate::tray::{self, Hotkeys, Tray};
use crate::spotify::device::PlayerOptions;
use crate::spotify::{RemoteItem, Run, Spotify, SpotifyRing, Update};
use crate::ui::songs::LIKED_ART;
use crate::ui::theme::{self, Palette};
use crate::ui::tag_editor::TagForm;
use crate::ui::tracks::Tracks;
use crate::tags::{self, CoverEdit, TagEdit};
use crate::online::{self, CoverEvent};
use crate::ui::widgets::Live;
use crate::ui::COMPACT;
use crate::update;
use crate::watch::FolderWatcher;
use crate::text;

mod collection;
mod input;
mod playback;
mod session;

const TICK: Duration = Duration::from_millis(16);
/// Giro de la carátula en disco: 8 vueltas por minuto, en radianes por segundo.
const DISC_SPEED: f32 = 8.0 / 60.0 * std::f32::consts::TAU;
/// Ritmo en pausa: el visor se mueve despacio.
const IDLE_TICK: Duration = Duration::from_millis(33);
/// Ritmo con la ventana minimizada: solo avanza la música.
const HIDDEN_TICK: Duration = Duration::from_millis(100);
/// Con cuánto tiempo se abre el archivo que sigue, en segundos.
const NEXT_LEAD: f32 = 15.0;
/// Espera tras la última tecla antes de buscar en el catálogo.
const SEARCH_DELAY: Duration = Duration::from_millis(350);
/// Lo que falta por sonar cuando Spotify avisa que terminó una canción.
const SPOTIFY_TAIL: Duration = Duration::from_millis(350);
/// Espera tras el último cambio a la cola antes de pasársela a Spotify.
const QUEUE_SYNC_DELAY: Duration = Duration::from_millis(1000);
/// Lo que tarda Veeet en guardar una escena, con margen.
const SCENES_SAVE_WAIT: Duration = Duration::from_millis(1500);
/// Cada cuánto se vuelve a leer la lista de salidas de audio.
const OUTPUTS_REREAD: Duration = Duration::from_secs(3);
/// Espera mínima entre intentos de abrir la salida de audio.
const OUTPUT_RETRY: Duration = Duration::from_secs(2);
/// Tiempo sin avanzar, con música sonando, para dar por detenida la salida.
const OUTPUT_STALL: Duration = Duration::from_secs(5);
/// Lo que cambian ↑ y ↓ el volumen.
const VOLUME_STEP: f32 = 0.05;
/// Espera desde el primer cambio de ajustes hasta escribir la config.
const SAVE_DELAY: Duration = Duration::from_millis(1000);
/// Lo que tarda en cambiar de tema.
const THEME_FADE: f32 = 0.35;
/// Canciones que recuerda el historial.
const MAX_RECENTS: usize = 100;
/// Cada cuánto se buscan versiones nuevas, para la que vive en la bandeja.
const UPDATE_EVERY: Duration = Duration::from_secs(12 * 60 * 60);

/// Página del centro, debajo del visor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Home,
    Search,
    Songs,
    /// El álbum o la lista de `opened`.
    Opened,
    Equalizer,
    Settings,
    Themes,
}

/// Pestaña de la columna derecha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Queue,
    Recents,
    Lyrics,
}

/// Lo que muestra la biblioteca de la columna izquierda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Playlists,
    Albums,
    Artists,
    /// Podcasts guardados en Spotify.
    Podcasts,
    Folders,
    Genres,
    Years,
}

impl Tab {
    pub(crate) const ALL: [Tab; 7] =
        [Tab::Playlists, Tab::Albums, Tab::Artists, Tab::Podcasts, Tab::Folders, Tab::Genres, Tab::Years];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Tab::Playlists => "Listas",
            Tab::Albums => "Álbumes",
            Tab::Artists => "Artistas",
            Tab::Podcasts => "Podcasts",
            Tab::Folders => "Carpetas",
            Tab::Genres => "Géneros",
            Tab::Years => "Años",
        }
    }

    /// Nombre estable con que se guarda en la configuración.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Tab::Playlists => "playlists",
            Tab::Albums => "albums",
            Tab::Artists => "artists",
            Tab::Podcasts => "podcasts",
            Tab::Folders => "folders",
            Tab::Genres => "genres",
            Tab::Years => "years",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum PlaylistSource {
    Liked,
    Spotify(String),
    File(PathBuf),
}

impl PlaylistSource {
    /// Identidad de la lista, para recordar las fijadas.
    pub fn id(&self) -> String {
        match self {
            Self::Liked => "liked".into(),
            Self::Spotify(uri) => uri.clone(),
            Self::File(path) => path.to_string_lossy().into_owned(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Playlist {
    pub name: String,
    pub author: String,
    pub art: Option<String>,
    pub source: PlaylistSource,
}

/// Álbum o lista abierta en la biblioteca.
pub(crate) struct Opened {
    /// "Lista", "Álbum", "Artista", "Podcast", "Carpeta", "Género" o "Año".
    pub kind: &'static str,
    pub title: String,
    pub author: String,
    pub art: Option<String>,
    /// De dónde salió, si es una lista.
    pub source: Option<PlaylistSource>,
    /// `None` mientras carga.
    pub songs: Option<Vec<Song>>,
    /// Página a la que se regresa.
    pub from: Page,
}

/// Lista de la barra lateral de donde salió la música que suena.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum PlayingFrom {
    /// "Todas tus canciones".
    All,
    /// Una lista, por nombre.
    Playlist(String),
    /// Álbum, artista o carpeta: tipo, título y autor.
    Group(&'static str, String, String),
}

pub(crate) enum Undo {
    Queue(Snapshot),
    Playlist(PathBuf, Vec<u8>),
}

pub(crate) struct Notice {
    pub text: String,
    pub since: Instant,
    pub undo: Option<Undo>,
}

/// Archivo que sonará al terminar el actual.
struct NextFile {
    id: String,
    /// Ya está abierto y el motor lo tiene.
    ready: bool,
    duration: Option<Duration>,
}

pub struct RnrApp {
    /// Preferencias que se guardan tal cual en la config.
    pub(crate) prefs: UiPrefs,
    /// Cuándo toca escribir la config pedida con `save_config`.
    save_due: std::cell::Cell<Option<Instant>>,
    pub(crate) engine: Option<Engine>,
    analyzer: Analyzer,
    analysis: AnalysisFrame,
    pub(crate) visual: VisualCfg,
    pub(crate) active_preset_id: Option<String>,
    pub(crate) presets: Vec<PresetEntry>,
    scene_shuffle: SceneShuffle,
    pub(crate) presets_root_cfg: Option<String>,
    scene_time: f32,
    /// Tamaño del área donde se pinta el visor.
    pub(crate) scene_rect: egui::Rect,

    // Reproducción.
    pub(crate) queue: Queue,
    pub(crate) spotify: Spotify,
    /// Duración leída del archivo que suena.
    file_duration: Option<Duration>,
    next_file: Option<NextFile>,
    next_tx: mpsc::Sender<(String, Track)>,
    next_rx: mpsc::Receiver<(String, Track)>,
    wants_play: bool,
    /// Bandeja del sistema y atajos globales.
    pub(crate) tray: Option<Tray>,
    pub(crate) hotkeys: Option<Hotkeys>,
    system_tx: mpsc::Sender<tray::Command>,
    system_rx: mpsc::Receiver<tray::Command>,
    /// Se pidió salir de verdad: cerrar ya no esconde la ventana.
    quitting: bool,
    /// Actualizador: búsqueda en curso, estado, si la pidió el usuario y cuándo fue.
    update_rx: Option<mpsc::Receiver<update::Event>>,
    pub(crate) update_status: update::Status,
    update_manual: bool,
    update_checked: Instant,
    /// Consulta de red en curso y cuándo fue la última.
    net_probe: Option<mpsc::Receiver<bool>>,
    net_checked: Instant,
    /// El modo sin conexión lo puso la app por falta de red, no el usuario.
    auto_offline: bool,
    /// La salida de audio está conectada a Spotify.
    spotify_output: Option<Arc<SpotifyRing>>,
    /// Arranque pendiente, mientras termina de sonar la canción anterior.
    play_at: Option<Instant>,
    /// Cambio a la cola que Spotify aún no conoce.
    queue_edited: Option<Instant>,
    pub(crate) started_at: Option<Instant>,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    /// Posición elegida mientras se arrastra la barra de progreso.
    pub(crate) seek_value: Option<f32>,
    smtc: Option<(Smtc, mpsc::Receiver<SmtcCommand>)>,
    smtc_time_at: Instant,
    #[cfg(windows)]
    taskbar: Option<Taskbar>,
    /// Portada original de la canción actual, para SMTC.
    cover_tx: mpsc::Sender<(String, Vec<u8>)>,
    cover_rx: mpsc::Receiver<(String, Vec<u8>)>,

    /// Lo último que sonó, primero lo más nuevo.
    pub(crate) recents: Vec<Song>,
    pub(crate) lyrics: Lyrics,

    // Biblioteca.
    library: Option<library::Library>,
    /// La biblioteca que se está armando en otro hilo.
    library_rx: Option<mpsc::Receiver<anyhow::Result<LibraryView>>>,
    /// Texto de búsqueda de cada canción de `songs`, en el mismo orden.
    search_keys: Vec<song::SearchKey>,
    /// Posición en `songs` de cada canción, por su id.
    song_index: HashMap<String, usize>,
    /// Portada de cada lista guardada, con la fecha del archivo al leerla.
    playlist_art: HashMap<PathBuf, (Option<std::time::SystemTime>, Option<String>)>,
    scan_rx: Option<mpsc::Receiver<ScanEvent>>,
    /// Búsqueda de portadas faltantes y su avance.
    cover_job: Option<(mpsc::Receiver<CoverEvent>, (usize, usize))>,
    /// Avisa cuando cambian archivos en las carpetas de música.
    folder_watch: Option<FolderWatcher>,
    pub(crate) scan_progress: Option<(usize, usize)>,
    pub(crate) library_dirty: bool,
    playlists_dirty: bool,
    pub(crate) songs: Vec<Song>,
    pub(crate) albums: Vec<Group>,
    pub(crate) artists: Vec<Group>,
    pub(crate) folders: Vec<Group>,
    pub(crate) genres: Vec<Group>,
    pub(crate) years: Vec<Group>,
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) search: String,
    /// Resultados: primero la biblioteca; desde `found_split`, el catálogo.
    pub(crate) found: Vec<Song>,
    pub(crate) found_split: usize,
    /// Álbumes, artistas y podcasts de Spotify que coinciden con la búsqueda.
    pub(crate) found_items: Vec<(&'static str, RemoteItem)>,
    search_at: Option<Instant>,
    /// Releer las escenas: Veeet pudo cambiarlas mientras la ventana no
    /// tenía el foco.
    rescan_at: Option<Instant>,
    was_focused: bool,

    // Interfaz.
    pub(crate) art: ArtCache,
    pub(crate) avatar: Avatar,
    pub(crate) logo: egui::TextureHandle,
    hwnd: Option<isize>,
    pub(crate) page: Page,
    pub(crate) side: Side,
    pub(crate) side_open: bool,
    /// El visor ocupa toda la ventana, salvo las columnas que se abran.
    pub(crate) scene_big: bool,
    /// La página está minimizada; las columnas y la barra siguen igual.
    pub(crate) page_hidden: bool,
    /// Columnas abiertas antes de ampliarlo: la izquierda y la derecha.
    columns_before: (bool, bool),
    /// La pantalla completa fue la que amplió el visor.
    fullscreen_enlarged: bool,
    /// La ventana estaba maximizada al entrar a pantalla completa.
    fullscreen_maximized: bool,
    pub(crate) tab: Tab,
    pub(crate) opened: Option<Opened>,
    /// `None` si la música no salió de una lista de la barra lateral.
    pub(crate) playing_from: Option<PlayingFrom>,
    pub(crate) tracks: Tracks,
    pub(crate) focus_search: bool,
    /// La lista de atajos está abierta.
    pub(crate) show_help: bool,
    pub(crate) list_name: String,
    /// Canciones para las que se está eligiendo una lista.
    pub(crate) picking: Option<Vec<Song>>,
    /// Formulario para cambiar las etiquetas de archivos locales.
    pub(crate) editing: Option<TagForm>,
    pub(crate) notice: Option<Notice>,
    pub(crate) saved_colors: Colors,
    /// Colores en pantalla, que se acercan a los elegidos.
    pub(crate) shown: Colors,
    fade: (Colors, Colors, Instant),
    pub(crate) theme_name: String,
    pub(crate) sidebar_open: bool,
    /// Giro de la carátula en forma de disco, en radianes.
    pub(crate) disc_angle: f32,
    /// Sección abierta en los ajustes.
    pub(crate) settings_tab: crate::ui::SettingsTab,
    /// La letra ocupa toda la pantalla.
    pub(crate) karaoke: bool,
    /// Última vez que el mouse se movió sobre el visor.
    pub(crate) scene_hover: Option<Instant>,
    /// Colores con los que se aplicó el estilo vigente.
    styled: Option<Colors>,
    pub(crate) fullscreen: bool,
    pub(crate) last_input: Instant,
    last_tick: Instant,
    window_size: [f32; 2],
    window_pos: Option<[f32; 2]>,
    window_maximized: bool,
    /// Cuándo pausar la música (temporizador de apagado).
    pub(crate) sleep_at: Option<Instant>,
    /// Salidas de audio conectadas y cuándo se leyeron.
    audio_outputs: (Option<Instant>, Vec<String>),
    /// Último intento de abrir la salida de audio.
    engine_opened: Instant,
    /// Última posición de la salida y cuándo cambió.
    output_moved: (Duration, Instant),
}

impl RnrApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        primary: crate::instance::Primary,
        files: Vec<PathBuf>,
    ) -> Self {
        let (system_tx, system_rx) = mpsc::channel();
        #[cfg(target_os = "macos")]
        crate::finder::listen(cc.egui_ctx.clone(), system_tx.clone());
        primary.serve(cc.egui_ctx.clone(), system_tx.clone());
        // Los archivos de la línea de comandos se abren en el primer cuadro,
        // ya con todo listo.
        if !files.is_empty() {
            let _ = system_tx.send(tray::Command::Open(files));
        }
        theme::install_fonts(&cc.egui_ctx);

        if let Some(render_state) = cc.wgpu_render_state.as_ref() {
            let renderer = veeet::viz::render::WaveRenderer::new(
                &render_state.device,
                &render_state.adapter,
                render_state.target_format,
            );
            render_state
                .renderer
                .write()
                .callback_resources
                .insert(renderer);
        } else {
            log::error!("El backend wgpu no está disponible");
        }

        let engine = Engine::new(config.prefs.output_device.as_deref())
            .inspect_err(|err| log::error!("No se pudo abrir el dispositivo de audio: {err:#}"))
            .ok();
        if let Some(engine) = &engine {
            let mut gains = [0.0f32; 10];
            for (gain, saved) in gains.iter_mut().zip(&config.eq.gains) {
                *gain = saved.clamp(-EQ_RANGE, EQ_RANGE);
            }
            engine.eq().set(config.eq.enabled, gains);
            engine.set_crossfade(config.prefs.crossfade);
        }

        let presets = presets::scan(&config.presets_root());
        let mut visual = presets.first().map(|entry| entry.cfg.clone()).unwrap_or_default();
        let mut active_preset_id = None;
        if let Some(preset) =
            std::env::var("RNR_PRESET").ok().and_then(|name| VisualPreset::from_alias(&name))
        {
            // RNR_PRESET manda sobre la config guardada.
            visual = VisualCfg::defaults_for(preset);
        } else if let Some(id) = config.preset.as_ref()
            && let Some(entry) = presets.iter().find(|entry| entry.id == *id)
        {
            visual = entry.cfg.clone();
            active_preset_id = Some(id.clone());
        }

        let library = library::Library::open(&Config::dir().join("library.db"))
            .inspect_err(|err| log::error!("No se pudo abrir library.db: {err:#}"))
            .ok();
        // La última cola, en pausa.
        let session = playlist::load(&session_path()).unwrap_or_default();

        // SMTC: enganchar a la ventana de la app.
        let hwnd = cc.window_handle().ok().and_then(|h| match h.as_raw() {
            RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
            _ => None,
        });
        let smtc = Smtc::for_window(hwnd)
            .inspect_err(|err| log::warn!("Controles multimedia no disponibles: {err:#}"))
            .ok();
        #[cfg(windows)]
        let taskbar = hwnd.and_then(|hwnd| {
            Taskbar::new(hwnd, config.prefs.colors.accent)
                .inspect_err(|err| log::warn!("Miniatura de la barra de tareas: {err}"))
                .ok()
        });
        let (cover_tx, cover_rx) = mpsc::channel();
        let (next_tx, next_rx) = mpsc::channel();

        let mut app = Self {
            analyzer: Analyzer::new(engine.as_ref().map_or(48_000, |e| e.output_rate())),
            engine,
            analysis: AnalysisFrame::default(),
            visual,
            active_preset_id,
            presets,
            scene_shuffle: SceneShuffle::new(),
            presets_root_cfg: config.presets_root,
            scene_time: 0.0,
            scene_rect: egui::Rect::ZERO,
            queue: Queue::new(session, config.session_index),
            spotify: Spotify::new(
                config.spotify_client_id,
                config.volume,
                PlayerOptions {
                    cache_mb: config.spotify_cache_mb,
                    kbps: config.spotify_kbps,
                    normalize: config.spotify_normalize,
                },
                config.offline,
            ),
            file_duration: None,
            next_file: None,
            next_tx,
            next_rx,
            wants_play: false,
            tray: config.tray.then(|| Tray::new(&cc.egui_ctx, system_tx.clone())).flatten(),
            hotkeys: config
                .global_hotkeys
                .then(|| Hotkeys::new(&cc.egui_ctx, system_tx.clone()))
                .flatten(),
            system_tx,
            system_rx,
            quitting: false,
            update_rx: None,
            update_status: update::Status::Idle,
            update_manual: false,
            update_checked: Instant::now(),
            net_probe: None,
            net_checked: Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now),
            auto_offline: false,
            spotify_output: None,
            play_at: None,
            queue_edited: None,
            started_at: None,
            volume: config.volume.clamp(0.0, 1.0),
            muted: false,
            seek_value: None,
            smtc,
            #[cfg(windows)]
            taskbar,
            smtc_time_at: Instant::now(),
            cover_tx,
            cover_rx,
            recents: playlist::load(&recents_path()).unwrap_or_default(),
            lyrics: Lyrics::new(),
            library,
            scan_rx: None,
            cover_job: None,
            folder_watch: None,
            scan_progress: None,
            library_dirty: true,
            library_rx: None,
            search_keys: Vec::new(),
            song_index: HashMap::new(),
            playlist_art: HashMap::new(),
            playlists_dirty: false,
            songs: Vec::new(),
            albums: Vec::new(),
            artists: Vec::new(),
            folders: Vec::new(),
            genres: Vec::new(),
            years: Vec::new(),
            playlists: Vec::new(),
            search: String::new(),
            found: Vec::new(),
            found_split: 0,
            found_items: Vec::new(),
            search_at: None,
            rescan_at: None,
            was_focused: true,
            art: ArtCache::new(),
            avatar: Avatar::new(&cc.egui_ctx),
            logo: load_logo(&cc.egui_ctx),
            hwnd,
            page: Page::Home,
            side: Side::Queue,
            side_open: true,
            scene_big: false,
            page_hidden: false,
            columns_before: (false, false),
            fullscreen_enlarged: false,
            fullscreen_maximized: false,
            tab: Tab::Playlists,
            opened: None,
            playing_from: None,
            tracks: Tracks::default(),
            focus_search: false,
            show_help: false,
            list_name: String::new(),
            picking: None,
            editing: None,
            notice: None,
            saved_colors: config.prefs.colors,
            shown: config.prefs.colors,
            fade: (config.prefs.colors, config.prefs.colors, Instant::now()),
            theme_name: String::new(),
            sidebar_open: !config.hide_sidebar,
            prefs: config.prefs,
            save_due: std::cell::Cell::new(None),
            disc_angle: 0.0,
            settings_tab: Default::default(),
            karaoke: false,
            scene_hover: None,
            styled: None,
            fullscreen: false,
            last_input: Instant::now(),
            last_tick: Instant::now(),
            window_size: [
                config.window.width.unwrap_or(1280.0),
                config.window.height.unwrap_or(760.0),
            ],
            window_pos: config.window.x.zip(config.window.y).map(|(x, y)| [x, y]),
            window_maximized: config.window.maximized,
            sleep_at: None,
            audio_outputs: (None, Vec::new()),
            engine_opened: Instant::now(),
            output_moved: (Duration::ZERO, Instant::now()),
        };
        if config.damaged {
            app.notify(
                "La configuración estaba dañada y se usó la de fábrica. Hay una copia en \
                 config.bak.toml."
                    .into(),
            );
        }
        if !app.prefs.music_folders.is_empty() {
            app.start_scan();
        }
        app.restart_watch();
        // En desarrollo no se instala nada; solo se busca a mano.
        if update::SELF_UPDATES && !cfg!(debug_assertions) {
            app.check_updates(false);
        }
        app
    }

    // ——— Actualizaciones ——————————————————————————————————————————

    /// Busca una versión nueva y, si la hay, la instala para el próximo arranque.
    pub(crate) fn check_updates(&mut self, manual: bool) {
        let busy = matches!(
            self.update_status,
            update::Status::Checking | update::Status::Downloading(_) | update::Status::Ready(_)
        );
        if busy {
            return;
        }
        let (tx, rx) = mpsc::channel();
        update::spawn_check(tx);
        self.update_rx = Some(rx);
        self.update_status = update::Status::Checking;
        self.update_manual = manual;
        self.update_checked = Instant::now();
    }

    fn poll_updates(&mut self) {
        if update::SELF_UPDATES
            && self.update_rx.is_none()
            && !cfg!(debug_assertions)
            && self.update_checked.elapsed() >= UPDATE_EVERY
        {
            self.check_updates(false);
        }
        let Some(rx) = &self.update_rx else {
            return;
        };
        let events: Vec<_> = rx.try_iter().collect();
        for event in events {
            match event {
                update::Event::UpToDate => {
                    self.update_status = update::Status::UpToDate;
                    self.update_rx = None;
                    if self.update_manual {
                        self.notify("Tienes la versión más reciente.".into());
                    }
                }
                update::Event::Downloading(tag) => {
                    self.update_status = update::Status::Downloading(tag);
                }
                update::Event::Ready(tag) => {
                    self.notify(format!(
                        "Se instaló la versión {tag}. Reinicia desde Ajustes para usarla."
                    ));
                    self.update_status = update::Status::Ready(tag);
                    self.update_rx = None;
                }
                update::Event::Failed(err) => {
                    log::warn!("Actualización: {err}");
                    if self.update_manual {
                        self.notify(format!("No se pudo actualizar: {err}"));
                    }
                    self.update_status = update::Status::Failed(err);
                    self.update_rx = None;
                }
            }
        }
    }

    /// Cierra de verdad y abre la versión instalada.
    pub(crate) fn restart_for_update(&mut self, ctx: &egui::Context) {
        update::RESTART.store(true, Ordering::Relaxed);
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Muestra un aviso breve en la interfaz.
    pub(crate) fn notify(&mut self, text: String) {
        log::info!("{text}");
        self.notice = Some(Notice { text, since: Instant::now(), undo: None });
    }

    pub(crate) fn notify_undo(&mut self, text: String, undo: Undo) {
        self.notice = Some(Notice { text, since: Instant::now(), undo: Some(undo) });
    }

    pub(crate) fn undo(&mut self, undo: Undo) {
        match undo {
            Undo::Queue(snapshot) => {
                self.queue.restore(snapshot);
                self.queue_changed();
            }
            Undo::Playlist(path, bytes) => {
                if let Err(err) = write_file(&path, &bytes) {
                    self.notify(format!("No se pudo recuperar la lista: {err}"));
                }
                self.playlist_changed(&path);
            }
        }
    }

    fn tick(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let now = Instant::now();
        // `stable_dt` supone 60 cuadros por segundo, y el ritmo cambia.
        let dt = (now - self.last_tick).as_secs_f32().clamp(0.001, 0.1);
        self.last_tick = now;
        // Gira lento, solo mientras suena.
        if self.is_playing() {
            self.disc_angle = (self.disc_angle + dt * DISC_SPEED) % std::f32::consts::TAU;
        }
        let hidden = ctx.input(|i| i.viewport().visible()) == Some(false);
        self.poll_system(ctx);
        self.flush_config();
        self.watch_output();
        self.check_sleep();

        // Cualquier entrada de input retrasa el auto-ocultado de los controles.
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_input = now;
        }

        // Los colores se funden con los nuevos, en vez de saltar.
        let target = self.mode_colors(ctx);
        if self.fade.1 != target {
            // Al arrastrar, el color cambia en cada cuadro: la transición volvería a
            // empezar siempre y no se vería nada hasta soltar.
            let dragging = ctx.input(|i| i.pointer.any_down());
            let from = if dragging { target } else { self.shown };
            self.fade = (from, target, now);
        }
        let t = self.fade.2.elapsed().as_secs_f32() / THEME_FADE;
        self.shown = self.fade.0.lerp(target, t.min(1.0));
        if self.styled != Some(self.shown) {
            self.styled = Some(self.shown);
            let palette = Palette::center(self.shown);
            theme::apply(ctx, &palette);
            if let Some(hwnd) = self.hwnd {
                theme::frame_window(hwnd, &palette);
            }
        }

        // Geometría de la ventana, para recordar posición y tamaño. Minimizada,
        // Windows la reporta fuera de la pantalla. Maximizada no cuenta: es el
        // tamaño al que vuelve al restaurar.
        if !self.fullscreen
            && !hidden
            && let Some(window) = frame.winit_window()
        {
            self.window_maximized = window.is_maximized();
            if !self.window_maximized {
                let ppp = ctx.pixels_per_point() as f64;
                let size = window.inner_size().to_logical::<f32>(ppp);
                self.window_size = [size.width, size.height];
                if let Ok(pos) = window.outer_position() {
                    let pos = pos.to_logical::<f32>(ppp);
                    self.window_pos = Some([pos.x, pos.y]);
                }
            }
        }

        if let Some(engine) = &self.engine {
            let rate = engine.output_rate();
            let want = ((dt * rate as f32) * 2.0).round() as usize + 256;
            let samples = engine.tap().drain_upto(want);
            if samples.is_empty() {
                let frames = ((dt * rate as f32).round() as usize).clamp(0, 4096);
                self.analyzer.push_samples(&vec![0.0; frames]);
            } else {
                self.analyzer.push_samples(&samples);
            }
            self.spotify.sync_volume(&mut self.volume);
            engine.set_volume(if self.muted { 0.0 } else { self.volume });
        }

        self.poll_next_file();
        // El archivo terminó por sí solo (Spotify avisa con sus eventos).
        if !self.spotify.is_active()
            && !self.spotify.is_remote()
            && self.is_playing()
            && self.engine.as_ref().is_some_and(|e| e.ended())
        {
            self.advance();
        }
        if self.play_at.is_some_and(|at| now >= at) {
            self.play_or_skip();
        }

        self.poll_scan();
        self.poll_covers();
        self.poll_updates();
        // Con un escaneo en curso, el cambio espera al siguiente.
        if self.scan_rx.is_none()
            && let Some(watch) = &mut self.folder_watch
            && watch.due()
        {
            watch.clear();
            self.start_scan();
        }
        self.poll_spotify();
        // Aleatorio y repetir se leen del otro equipo, donde también se cambian.
        if let Some(remote) = &self.spotify.remote {
            self.queue.mark_shuffle(remote.shuffle);
            self.queue.repeat = match remote.repeat {
                (_, true) => Repeat::One,
                (true, _) => Repeat::All,
                _ => Repeat::Off,
            };
        }
        self.poll_network();
        if self.queue_edited.is_some_and(|at| at.elapsed() >= QUEUE_SYNC_DELAY) {
            self.sync_spotify_queue();
        }
        self.poll_controls(ctx.pixels_per_point());
        self.art.poll(ctx);
        match self.avatar.poll(ctx) {
            Some(Ok(())) => self.notify("Se cambió tu foto.".into()),
            Some(Err(err)) => self.notify(format!("No se pudo usar la foto: {err}.")),
            None => {}
        }
        self.poll_library();
        if self.library_dirty && self.library_rx.is_none() {
            self.rebuild_library();
        } else if self.playlists_dirty {
            self.rebuild_playlists();
        }
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            // Veeet guarda un segundo después del último cambio.
            self.rescan_at = Some(now + SCENES_SAVE_WAIT);
        }
        self.was_focused = focused;
        if self.rescan_at.is_some_and(|at| now >= at) {
            self.rescan_at = None;
            self.rescan_presets();
        }
        if self.search_at.is_some_and(|at| now >= at) {
            self.search_at = None;
            self.spotify.search(self.search.trim().to_owned());
        }

        let settings = AnalysisSettings {
            spectrum_smoothing: self.visual.spectrum_smoothing,
            beat_sensitivity: self.visual.beat_sensitivity,
            motion_smoothing: self.visual.smoothing,
            freq_influence: self.visual.freq_influence,
        };
        self.analysis = self.analyzer.analyze(dt, &settings);
        let live = if self.prefs.animate && self.is_playing() {
            Live::new(&self.analysis.bands, self.analysis.beat_env)
        } else {
            Live::default()
        };
        live.set(ctx);
        let active = self.active_scene_id().unwrap_or_default();
        let duration = self.prefs.scene_shuffle.duration_for(&active);
        let step = self.scene_shuffle.step(dt, &self.prefs.scene_shuffle, duration, self.analysis.beat);
        if step.switch {
            self.shuffle_scene();
        }
        let scene_dt = dt * self.visual.time_scale.clamp(0.0, 4.0);
        self.scene_time += scene_dt;

        let ppp = ctx.pixels_per_point();
        let size_px = self.scene_rect.size() * ppp;

        if !hidden
            && let Some(render_state) = frame.wgpu_render_state()
            && let Some(renderer) = render_state
                .renderer
                .write()
                .callback_resources
                .get_mut::<veeet::viz::render::WaveRenderer>()
        {
            let input = veeet::viz::SceneInput {
                size_px: [size_px.x, size_px.y],
                pixels_per_point: ppp,
                time: self.scene_time,
                dt: scene_dt,
                fade: step.fade,
            };
            renderer.update_scene(&self.analysis, &self.visual, &input);
        }

        self.handle_keys(ctx);
        self.handle_drops(ctx);
        ctx.request_repaint_after(match () {
            _ if hidden => HIDDEN_TICK,
            _ if self.is_playing() || t < 1.0 => TICK,
            _ => IDLE_TICK,
        });
    }
}

impl eframe::App for RnrApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 1.0]
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.tick(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self) {
        self.save_session();
        self.save_config_now();
        self.spotify.close();
    }
}

/// La biblioteca lista para mostrar, armada fuera del hilo de la interfaz.
struct LibraryView {
    songs: Vec<Song>,
    search_keys: Vec<song::SearchKey>,
    index: HashMap<String, usize>,
    albums: Vec<Group>,
    artists: Vec<Group>,
    folders: Vec<Group>,
    genres: Vec<Group>,
    years: Vec<Group>,
}

impl LibraryView {
    /// `saved`: nombres plegados de los álbumes guardados en Spotify.
    fn build(local: Vec<Song>, liked: Vec<Song>, saved: &HashSet<String>) -> Self {
        // Antes de juntar, que descarta las canciones repetidas.
        let folders = song::folders(&local);
        let songs = song::merge(local.into_iter().chain(liked));
        let mut albums = song::albums(&songs);
        // Un álbum guardado en Spotify ya trae todas sus pistas: no repetir el
        // que solo sale de las canciones favoritas.
        albums.retain(|group| {
            !(group.songs.iter().all(Song::is_spotify) && saved.contains(&fold(&group.title)))
        });
        let artists = song::artists(&songs);
        let genres = song::genres(&songs);
        let years = song::years(&songs);
        let search_keys = songs.iter().map(Song::search_key).collect();
        let index = songs.iter().enumerate().map(|(i, song)| (song.id.clone(), i)).collect();
        Self { songs, search_keys, index, albums, artists, folders, genres, years }
    }
}

/// ¿Hay salida a internet? Abre una conexión al servicio de Spotify.
fn has_internet() -> bool {
    use std::net::ToSocketAddrs;
    ("apresolve.spotify.com", 443)
        .to_socket_addrs()
        .ok()
        .and_then(|mut addrs| addrs.next())
        .is_some_and(|addr| std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(4)).is_ok())
}

/// Deja sonando el anillo de Spotify, sin reiniciarlo si ya estaba conectado.
fn connect_output(
    engine: &Engine,
    output: &mut Option<Arc<SpotifyRing>>,
    ring: Arc<SpotifyRing>,
) {
    if !output.as_ref().is_some_and(|current| Arc::ptr_eq(current, &ring)) {
        engine.play_spotify(ring.clone());
        *output = Some(ring);
    }
    engine.play();
}

fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let bytes = include_bytes!("../assets/logo/app-icon-256.png");
    let image = image::load_from_memory(bytes).expect("logo incluido en el binario");
    // Cerca del tamaño en que se ve: reducirlo mucho al pintar deja bordes dentados.
    let image = image.resize(112, 112, image::imageops::FilterType::Lanczos3).to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
}

fn session_path() -> PathBuf {
    Config::dir().join("session.m3u8")
}

fn recents_path() -> PathBuf {
    Config::dir().join("recents.m3u8")
}

fn playlists_dir() -> PathBuf {
    Config::dir().join("playlists")
}

/// Nombre y archivo de una lista, sin lo que Windows no acepta.
fn playlist_file(name: &str) -> Option<(String, PathBuf)> {
    let name: String = name
        .trim()
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    let path = playlists_dir().join(format!("{name}.m3u8"));
    (!name.is_empty()).then_some((name, path))
}

/// Las fijadas van primero, empezando por la más nueva; las demás conservan su
/// orden.
fn pin_order(pins: &[String], id: &str) -> Reverse<Option<usize>> {
    Reverse(pins.iter().position(|pin| pin == id))
}

fn is_playlist(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8"))
}

pub(crate) fn song_count(count: usize) -> String {
    match count {
        1 => "1 canción".into(),
        n if n >= 1000 => format!("{},{:03} canciones", n / 1000, n % 1000),
        n => format!("{n} canciones"),
    }
}

/// Si el sistema usa el modo oscuro, cuando lo reporta.
pub(crate) fn system_dark(ctx: &egui::Context) -> Option<bool> {
    ctx.system_theme().map(|theme| theme == egui::Theme::Dark)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_pin_goes_first() {
        let pins = ["b".to_owned(), "d".to_owned()];
        let mut lists = ["a", "b", "c", "d"];
        lists.sort_by_key(|id| pin_order(&pins, id));
        assert_eq!(lists, ["d", "b", "a", "c"]);
    }
}
