//! Estado de la app y reproducción. La interfaz vive en `ui`.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use veeet::viz::{AnalysisFrame, AnalysisSettings, Analyzer, VisualCfg, VisualPreset};

use crate::art::{self, ArtCache};
use crate::avatar::{self, Avatar};
use crate::config::{write_file, Config};
use crate::themes::{Appearance, Colors, Theme};
use crate::engine::{Engine, Track};
use crate::eq::EQ_RANGE;
use crate::library::{self, ScanEvent};
use crate::playlist;
use crate::presets::{self, PresetEntry};
use crate::scene_shuffle::{SceneShuffle, SceneShuffleCfg};
use crate::lyrics::Lyrics;
use crate::queue::{Queue, Repeat, Snapshot};
use crate::smtc::{Smtc, SmtcCommand};
use crate::song::{self, fold, Group, Song, Sort};
use crate::taskbar::Taskbar;
use crate::tray::{self, Hotkeys, Tray};
use crate::spotify::device::PlayerOptions;
use crate::spotify::{RemoteItem, Run, Spotify, SpotifyRing, Update};
use crate::ui::songs::LIKED_ART;
use crate::ui::theme::{self, Palette};
use crate::ui::tracks::Tracks;
use crate::ui::widgets::Live;
use crate::ui::COMPACT;
use crate::update;
use crate::watch::FolderWatcher;

const TICK: Duration = Duration::from_millis(16);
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
    /// "Lista", "Álbum", "Artista", "Podcast" o "Carpeta".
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
    pub(crate) engine: Option<Engine>,
    analyzer: Analyzer,
    analysis: AnalysisFrame,
    pub(crate) visual: VisualCfg,
    pub(crate) active_preset_id: Option<String>,
    pub(crate) presets: Vec<PresetEntry>,
    scene_shuffle: SceneShuffle,
    pub(crate) shuffle_cfg: SceneShuffleCfg,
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
    /// Segundos que se mezclan dos archivos seguidos.
    pub(crate) crossfade: f32,
    wants_play: bool,
    /// Bandeja del sistema y atajos globales.
    pub(crate) tray: Option<Tray>,
    pub(crate) hotkeys: Option<Hotkeys>,
    pub(crate) autostart: bool,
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
    taskbar: Option<Taskbar>,
    /// Portada original de la canción actual, para SMTC.
    cover_tx: mpsc::Sender<(String, Vec<u8>)>,
    cover_rx: mpsc::Receiver<(String, Vec<u8>)>,

    /// Lo último que sonó, primero lo más nuevo.
    pub(crate) recents: Vec<Song>,
    pub(crate) lyrics: Lyrics,

    // Biblioteca.
    pub(crate) music_folders: Vec<String>,
    library: Option<library::Library>,
    scan_rx: Option<mpsc::Receiver<ScanEvent>>,
    /// Avisa cuando cambian archivos en las carpetas de música.
    folder_watch: Option<FolderWatcher>,
    pub(crate) scan_progress: Option<(usize, usize)>,
    pub(crate) library_dirty: bool,
    playlists_dirty: bool,
    pub(crate) songs: Vec<Song>,
    pub(crate) albums: Vec<Group>,
    pub(crate) artists: Vec<Group>,
    pub(crate) folders: Vec<Group>,
    /// Listas fijadas, por su identidad; la más nueva al final.
    pins: Vec<String>,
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
    veeet_exe: Option<String>,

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
    pub(crate) tab: Tab,
    pub(crate) opened: Option<Opened>,
    /// `None` si la música no salió de una lista de la barra lateral.
    pub(crate) playing_from: Option<PlayingFrom>,
    pub(crate) tracks: Tracks,
    pub(crate) sort: Sort,
    pub(crate) focus_search: bool,
    pub(crate) list_name: String,
    /// Canciones para las que se está eligiendo una lista.
    pub(crate) picking: Option<Vec<Song>>,
    pub(crate) notice: Option<Notice>,
    pub(crate) colors: Colors,
    pub(crate) saved_colors: Colors,
    /// Tema de cada modo, claro u oscuro.
    pub(crate) appearance: Appearance,
    /// Colores en pantalla, que se acercan a los elegidos.
    pub(crate) shown: Colors,
    fade: (Colors, Colors, Instant),
    pub(crate) themes: Vec<Theme>,
    pub(crate) theme_name: String,
    /// La interfaz se mueve con la música.
    pub(crate) animate: bool,
    pub(crate) sidebar_open: bool,
    /// La columna izquierda está reducida a iconos.
    pub(crate) mini_sidebar: bool,
    /// El título de la canción no se quita del visor.
    pub(crate) keep_title: bool,
    /// La biblioteca de la columna izquierda se ve en cuadrícula.
    pub(crate) grid_library: bool,
    /// Las canciones de la página se ven en cuadrícula.
    pub(crate) grid_songs: bool,
    /// La letra ocupa toda la pantalla.
    pub(crate) karaoke: bool,
    /// En el karaoke, el visor ocupa todo el fondo.
    pub(crate) karaoke_scene: bool,
    /// Última vez que el mouse se movió sobre el visor.
    pub(crate) scene_hover: Option<Instant>,
    /// Ancho elegido para las columnas izquierda y derecha.
    pub(crate) columns: [f32; 2],
    /// Colores con los que se aplicó el estilo vigente.
    styled: Option<Colors>,
    pub(crate) fullscreen: bool,
    pub(crate) last_input: Instant,
    last_tick: Instant,
    last_dir: Option<String>,
    window_size: [f32; 2],
    window_pos: Option<[f32; 2]>,
}

impl RnrApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: Config) -> Self {
        let (system_tx, system_rx) = mpsc::channel();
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

        let engine = Engine::new()
            .inspect_err(|err| log::error!("No se pudo abrir el dispositivo de audio: {err:#}"))
            .ok();
        if let Some(engine) = &engine {
            let mut gains = [0.0f32; 10];
            for (gain, saved) in gains.iter_mut().zip(&config.eq.gains) {
                *gain = saved.clamp(-EQ_RANGE, EQ_RANGE);
            }
            engine.eq().set(config.eq.enabled, gains);
            engine.set_crossfade(config.crossfade);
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
            RawWindowHandle::Win32(w) => Some(w.hwnd.get() as isize),
            _ => None,
        });
        let smtc = hwnd.and_then(|hwnd| {
            Smtc::for_window(hwnd)
                .inspect_err(|err| log::warn!("SMTC no disponible: {err:#}"))
                .ok()
        });
        let taskbar = hwnd.and_then(|hwnd| {
            Taskbar::new(hwnd, config.colors.accent)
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
            shuffle_cfg: config.scene_shuffle.clone(),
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
            crossfade: config.crossfade,
            wants_play: false,
            tray: config.tray.then(|| Tray::new(&cc.egui_ctx, system_tx.clone())).flatten(),
            hotkeys: config
                .global_hotkeys
                .then(|| Hotkeys::new(&cc.egui_ctx, system_tx.clone()))
                .flatten(),
            autostart: config.autostart,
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
            taskbar,
            smtc_time_at: Instant::now(),
            cover_tx,
            cover_rx,
            recents: playlist::load(&recents_path()).unwrap_or_default(),
            lyrics: Lyrics::new(),
            music_folders: config.music_folders,
            library,
            scan_rx: None,
            folder_watch: None,
            scan_progress: None,
            library_dirty: true,
            playlists_dirty: false,
            songs: Vec::new(),
            albums: Vec::new(),
            artists: Vec::new(),
            folders: Vec::new(),
            pins: config.pins,
            playlists: Vec::new(),
            search: String::new(),
            found: Vec::new(),
            found_split: 0,
            found_items: Vec::new(),
            search_at: None,
            rescan_at: None,
            was_focused: true,
            veeet_exe: config.veeet_exe.clone(),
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
            tab: Tab::Playlists,
            opened: None,
            playing_from: None,
            tracks: Tracks::default(),
            sort: config.sort,
            focus_search: false,
            list_name: String::new(),
            picking: None,
            notice: None,
            colors: config.colors,
            saved_colors: config.colors,
            appearance: config.appearance.clone(),
            shown: config.colors,
            fade: (config.colors, config.colors, Instant::now()),
            themes: config.themes,
            theme_name: String::new(),
            animate: config.animate,
            sidebar_open: !config.hide_sidebar,
            mini_sidebar: config.mini_sidebar,
            keep_title: config.keep_title,
            grid_library: config.grid_library,
            grid_songs: config.grid_songs,
            karaoke: false,
            karaoke_scene: config.karaoke_scene,
            scene_hover: None,
            columns: config.columns,
            styled: None,
            fullscreen: false,
            last_input: Instant::now(),
            last_tick: Instant::now(),
            last_dir: config.last_dir,
            window_size: [
                config.window.width.unwrap_or(1280.0),
                config.window.height.unwrap_or(760.0),
            ],
            window_pos: config.window.x.zip(config.window.y).map(|(x, y)| [x, y]),
        };
        if config.damaged {
            app.notify(
                "La configuración estaba dañada y se usó la de fábrica. Hay una copia en \
                 config.bak.toml."
                    .into(),
            );
        }
        if !app.music_folders.is_empty() {
            app.start_scan();
        }
        app.restart_watch();
        // En desarrollo no se instala nada; solo se busca a mano.
        if !cfg!(debug_assertions) {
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
        if self.update_rx.is_none()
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
        let hidden = ctx.input(|i| i.viewport().visible()) == Some(false);
        self.poll_system(ctx);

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
            && !window.is_maximized()
        {
            let ppp = ctx.pixels_per_point() as f64;
            let size = window.inner_size().to_logical::<f32>(ppp);
            self.window_size = [size.width, size.height];
            if let Ok(pos) = window.outer_position() {
                let pos = pos.to_logical::<f32>(ppp);
                self.window_pos = Some([pos.x, pos.y]);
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
        if self.library_dirty {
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
        let live = if self.animate && self.is_playing() {
            Live::new(&self.analysis.bands, self.analysis.beat_env)
        } else {
            Live::default()
        };
        live.set(ctx);
        let active = self.active_scene_id().unwrap_or_default();
        let duration = self.shuffle_cfg.duration_for(&active);
        let step = self.scene_shuffle.step(dt, &self.shuffle_cfg, duration, self.analysis.beat);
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

    // ——— Reproducción ————————————————————————————————————————————

    /// Sin red, Spotify pasa solo a modo sin conexión y vuelve cuando regresa.
    fn poll_network(&mut self) {
        if let Some(rx) = &self.net_probe {
            match rx.try_recv() {
                Ok(online) => {
                    self.net_probe = None;
                    self.net_checked = Instant::now();
                    if !online && !self.spotify.is_offline() {
                        self.auto_offline = true;
                        self.set_offline(true);
                        self.notify("Sin conexión a internet: solo suena tu música de este equipo.".into());
                    } else if online && self.auto_offline && self.spotify.is_offline() {
                        self.auto_offline = false;
                        self.set_offline(false);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.net_probe = None,
            }
        }
        let failed = matches!(self.spotify.playback, crate::spotify::PlaybackStatus::Failed(_));
        let wanted = (failed && !self.spotify.is_offline()) || (self.auto_offline && self.spotify.is_offline());
        let wait = Duration::from_secs(if self.auto_offline { 15 } else { 30 });
        if wanted && self.net_probe.is_none() && self.net_checked.elapsed() >= wait {
            let (tx, rx) = mpsc::channel();
            self.net_probe = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(has_internet());
            });
        }
    }

    /// Bandeja y atajos globales: lo que piden se hace aquí.
    fn poll_system(&mut self, ctx: &egui::Context) {
        use egui::ViewportCommand as Cmd;
        // Con la bandeja activa, cerrar solo esconde la ventana.
        if self.tray.is_some() && !self.quitting && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(Cmd::CancelClose);
            ctx.send_viewport_cmd(Cmd::Visible(false));
        }
        while let Ok(command) = self.system_rx.try_recv() {
            match command {
                tray::Command::Toggle => self.toggle_play(),
                tray::Command::Next => self.skip_next(),
                tray::Command::Previous => self.skip_prev(),
                tray::Command::Show => {
                    ctx.send_viewport_cmd(Cmd::Visible(true));
                    ctx.send_viewport_cmd(Cmd::Minimized(false));
                    ctx.send_viewport_cmd(Cmd::Focus);
                }
                tray::Command::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(Cmd::Close);
                }
            }
        }
    }

    /// Activa o apaga el icono de la bandeja.
    pub(crate) fn set_tray(&mut self, ctx: &egui::Context, on: bool) {
        self.tray = if on { Tray::new(ctx, self.system_tx.clone()) } else { None };
        if on && self.tray.is_none() {
            self.notify("No se pudo crear el icono de la bandeja.".into());
        }
        self.save_config();
    }

    pub(crate) fn set_hotkeys(&mut self, ctx: &egui::Context, on: bool) {
        self.hotkeys = None;
        if on {
            self.hotkeys = Hotkeys::new(ctx, self.system_tx.clone());
            if self.hotkeys.is_none() {
                self.notify("No se pudieron registrar los atajos globales.".into());
            }
        }
        self.save_config();
    }

    pub(crate) fn set_autostart(&mut self, on: bool) {
        match tray::set_autostart(on) {
            Ok(()) => self.autostart = on,
            Err(err) => self.notify(format!("No se pudo cambiar el inicio con Windows: {err}")),
        }
        self.save_config();
    }

    /// El usuario eligió el modo sin conexión: ya no lo cambia la red.
    pub(crate) fn set_offline_by_user(&mut self, on: bool) {
        self.auto_offline = false;
        self.set_offline(on);
    }

    /// Entra o sale del modo sin conexión.
    pub(crate) fn set_offline(&mut self, on: bool) {
        if on && self.spotify.is_active() {
            if let Some(engine) = &self.engine {
                engine.stop();
            }
            self.spotify_output = None;
            self.finish();
        }
        self.spotify.set_offline(on);
        self.library_dirty = true;
        self.save_config();
        let text = if on { "Sin conexión: solo suena música de este equipo." } else { "Conectando con Spotify…" };
        self.notify(text.into());
    }

    /// Colores que se ven ahora: los del tema elegido para el modo claro u
    /// oscuro, o los predeterminados si ese modo no tiene tema.
    pub(crate) fn mode_colors(&self, ctx: &egui::Context) -> Colors {
        let dark = ctx.system_theme().map(|theme| theme == egui::Theme::Dark);
        self.appearance.colors(dark, &self.themes).unwrap_or(self.colors)
    }

    /// Reemplaza la cola y reproduce desde `start`.
    pub(crate) fn play_list(&mut self, songs: Vec<Song>, start: usize) {
        // Quien llama desde una lista de la barra lateral lo vuelve a poner.
        self.playing_from = None;
        self.queue.play_from(songs, start);
        self.play_current();
    }

    /// Reproduce la lista entera: con el aleatorio, desde una al azar.
    pub(crate) fn play_all(&mut self, songs: Vec<Song>) {
        let start = self.random_start(songs.len());
        self.play_list(songs, start);
    }

    /// Dónde empieza una lista entera: al azar si el aleatorio está activado.
    pub(crate) fn random_start(&mut self, len: usize) -> usize {
        if self.queue.shuffle() && len > 0 { self.queue.random(len) } else { 0 }
    }

    /// Reproduce la canción actual de la cola, sea archivo o de Spotify.
    pub(crate) fn play_current(&mut self) {
        self.try_play();
    }

    /// Reproduce la actual. Salta los archivos que no se puedan abrir.
    fn play_or_skip(&mut self) {
        for _ in 0..self.queue.items().len() {
            if self.try_play() {
                return;
            }
            if self.queue.next(true).is_none() {
                break;
            }
        }
        self.finish();
    }

    /// Devuelve `false` si el archivo no se pudo abrir.
    fn try_play(&mut self) -> bool {
        self.play_at = None;
        self.next_file = None;
        let Some(song) = self.queue.current().cloned() else {
            return true;
        };
        // Reproducir aquí deja de seguir al otro equipo.
        self.spotify.unwatch_remote();
        let Some(engine) = &self.engine else {
            self.notify("No hay dispositivo de audio.".into());
            return true;
        };
        if song.is_spotify() && self.spotify.is_offline() {
            // Sin red no hay claves para descifrar: ni la caché sirve.
            self.notify(format!("\"{}\" es de Spotify y estás sin conexión.", song.title));
            return false;
        }
        if song.is_spotify() {
            self.queue_edited = None;
            let Some(ring) = self.spotify.load(self.spotify_run(0, true)) else {
                self.notify("No se pudo conectar con Spotify.".into());
                return true;
            };
            connect_output(engine, &mut self.spotify_output, ring);
            self.file_duration = None;
        } else {
            self.spotify_output = None;
            match engine.play_file(Path::new(&song.id)) {
                Ok(duration) => {
                    self.spotify.stop();
                    self.file_duration = duration;
                }
                Err(err) => {
                    engine.stop();
                    self.spotify.stop();
                    self.wants_play = false;
                    self.notify(format!("No se pudo reproducir \"{}\": {err:#}", song.title));
                    return false;
                }
            }
        }
        self.song_started(song);
        true
    }

    /// Las canciones de Spotify de la cola alrededor de la actual.
    fn spotify_run(&self, seek_ms: u32, start_playing: bool) -> Run {
        let (uris, index) = self.queue.spotify_run();
        let whole = uris.len() == self.queue.items().len();
        Run {
            uris,
            index,
            repeat_all: whole && self.queue.repeat == Repeat::All,
            repeat_one: self.queue.repeat == Repeat::One,
            shuffle: self.queue.shuffle(),
            seek_ms,
            start_playing,
        }
    }

    /// Se quitó, movió o agregó algo en la cola. Spotify no deja editar la
    /// suya, así que en un momento se le vuelve a cargar entera.
    pub(crate) fn queue_changed(&mut self) {
        if self.spotify.is_active() {
            self.queue_edited = Some(Instant::now());
        }
    }

    /// Le pasa a Spotify la cola como se ve, sin cortar la canción que suena.
    /// Así no reproduce lo que se quitó, y los otros dispositivos ven la misma.
    fn sync_spotify_queue(&mut self) {
        self.queue_edited = None;
        let current = self.queue.current().is_some_and(Song::is_spotify);
        if !current || !self.wants_play || !self.spotify.is_active() || self.play_at.is_some() {
            return;
        }
        let (uris, index) = self.queue.spotify_run();
        if self.spotify.plays_run(&uris, index) {
            return;
        }
        let playing = self.engine.as_ref().is_some_and(|e| !e.is_paused());
        let run = self.spotify_run(self.spotify.position_ms, playing);
        // Sigue la misma canción: Spotify solo cambia lo que viene después.
        if uris.get(index).is_some_and(|uri| self.spotify.is_playing(uri)) && !self.spotify.loading {
            self.spotify.requeue(run);
            return;
        }
        if let (Some(ring), Some(engine)) = (self.spotify.load(run), &self.engine) {
            connect_output(engine, &mut self.spotify_output, ring);
            if !playing {
                engine.pause();
            }
        }
    }

    /// Abre con tiempo el archivo que sigue, para pasar a él sin pausa, y
    /// reconoce cuándo empezó a sonar.
    fn poll_next_file(&mut self) {
        let Some(engine) = &self.engine else {
            return;
        };
        if engine.switched() && let Some(next) = self.next_file.take() {
            if self.queue.peek(true).is_some_and(|s| s.id == next.id) {
                self.queue.next(true);
            } else if !self.queue.select_id(&next.id) {
                // Se quitó de la cola justo cuando empezaba.
                self.advance();
                return;
            }
            self.file_duration = next.duration;
            if let Some(song) = self.queue.current().cloned() {
                self.song_started(song);
            }
            return;
        }
        for (id, track) in self.next_rx.try_iter() {
            if let Some(next) = self.next_file.as_mut().filter(|n| n.id == id && !n.ready) {
                next.ready = true;
                next.duration = track.duration();
                engine.set_next(track);
            }
        }

        let left = self.duration_secs() - self.position_secs();
        let due = self.wants_play
            && self.play_at.is_none()
            && !self.spotify.is_active()
            && !self.spotify.is_remote()
            && left <= NEXT_LEAD + self.crossfade;
        let wanted = self.queue.peek(true).filter(|s| due && !s.is_spotify()).map(|s| s.id.clone());
        if self.next_file.as_ref().map(|n| &n.id) == wanted.as_ref() {
            return;
        }
        if self.next_file.as_ref().is_some_and(|n| n.ready) && !engine.clear_next() {
            // Acaba de empezar: se atiende en el próximo cuadro.
            return;
        }
        if let Some(id) = &wanted {
            let (tx, id, format) = (self.next_tx.clone(), id.clone(), engine.format());
            std::thread::spawn(move || match Track::open(Path::new(&id), format) {
                Ok(track) => {
                    let _ = tx.send((id, track));
                }
                Err(err) => log::warn!("No se pudo preparar {id}: {err:#}"),
            });
        }
        self.next_file = wanted.map(|id| NextFile { id, ready: false, duration: None });
    }

    pub(crate) fn set_crossfade(&mut self, secs: f32) {
        self.crossfade = secs;
        if let Some(engine) = &self.engine {
            engine.set_crossfade(secs);
        }
        self.save_config();
    }

    /// Publica y recuerda la canción que empezó.
    fn song_started(&mut self, song: Song) {
        self.wants_play = true;
        self.seek_value = None;
        self.started_at = Some(Instant::now());
        self.publish_song(None);
        self.save_session();

        self.recents.retain(|s| s.id != song.id);
        self.recents.insert(0, song.clone());
        self.recents.truncate(MAX_RECENTS);
        if let Err(err) = playlist::save(&recents_path(), &self.recents) {
            log::warn!("No se pudo guardar el historial: {err}");
        }

        if let Some(key) = song.art {
            let tx = self.cover_tx.clone();
            std::thread::spawn(move || {
                if let Some(bytes) = art::load(&key) {
                    let _ = tx.send((song.id, bytes));
                }
            });
        }
    }

    /// Suena una canción de Spotify: la que pidió la app, la siguiente, o una
    /// elegida en otro dispositivo.
    fn on_spotify_playing(&mut self, song: Song) {
        // Llegó junto con el fin de la anterior y la app ya pidió otra.
        if !self.spotify.is_playing(&song.id) {
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        self.play_at = None;
        if let Some(ring) = self.spotify.ring() {
            connect_output(engine, &mut self.spotify_output, ring);
        }
        let same = self.queue.current().is_some_and(|s| s.id == song.id);
        if same && self.wants_play {
            return;
        }
        self.file_duration = None;
        if !self.queue.select_id(&song.id) {
            // La eligieron en otro dispositivo: ya no sale de una lista de aquí.
            self.playing_from = None;
            self.queue.play_from(vec![song.clone()], 0);
        }
        self.song_started(self.queue.current().cloned().unwrap_or(song));
    }

    /// La canción terminó: seguir con la que toque.
    fn advance(&mut self) {
        if self.queue_edited.take().is_some() {
            // Spotify sigue con su lista vieja: elegir aquí la que toca.
            match self.queue.next(true) {
                Some(_) => self.play_or_skip(),
                None => self.finish(),
            }
            return;
        }
        let was_spotify = self.spotify.is_active();
        let next = self.queue.peek(true);
        // El reproductor ya va por ella, o ya la está tocando: su aviso llegó
        // en la misma tanda que el fin de la anterior y la selecciona.
        if was_spotify
            && (self.spotify.continues_with(next)
                || next.is_some_and(|song| self.spotify.is_playing(&song.id)))
        {
            return;
        }
        // Si el reproductor sigue con otra cosa, hay que ganarle.
        let hurry = self.spotify.continues();
        match self.queue.next(true) {
            // Los últimos milisegundos de Spotify siguen sonando.
            Some(_) if was_spotify && !hurry => self.play_at = Some(Instant::now() + SPOTIFY_TAIL),
            Some(_) => self.play_or_skip(),
            None => self.finish(),
        }
    }

    /// Se terminó la música.
    fn finish(&mut self) {
        self.wants_play = false;
        self.spotify.stop();
        if let Some((smtc, _)) = &self.smtc {
            smtc.clear();
        }
    }

    /// Hay una canción en curso, aunque esté en pausa.
    pub(crate) fn wants_play(&self) -> bool {
        self.wants_play
    }

    pub(crate) fn is_playing(&self) -> bool {
        if let Some(remote) = &self.spotify.remote {
            return self.wants_play && remote.playing;
        }
        self.wants_play && self.engine.as_ref().is_some_and(|e| !e.is_paused())
    }

    pub(crate) fn duration_secs(&self) -> f32 {
        match self.file_duration {
            Some(duration) => duration.as_secs_f32(),
            None => self.queue.current().map_or(0.0, |s| s.duration),
        }
    }

    pub(crate) fn position_secs(&self) -> f32 {
        if !self.wants_play {
            0.0
        } else if let Some(remote) = &self.spotify.remote {
            remote.position_ms() as f32 / 1000.0
        } else if self.spotify.is_active() {
            self.spotify.position_ms as f32 / 1000.0
        } else {
            self.engine.as_ref().map_or(0.0, |e| e.position().as_secs_f32())
        }
    }

    pub(crate) fn seek(&mut self, secs: f32) {
        if !self.wants_play {
            return;
        }
        if self.spotify.is_remote() {
            self.spotify.remote_seek((secs * 1000.0) as u32);
        } else if self.spotify.is_active() {
            self.spotify.seek((secs * 1000.0) as u32);
        } else if let Some(engine) = &self.engine
            && let Err(err) = engine.seek(Duration::from_secs_f32(secs))
        {
            log::warn!("No se pudo adelantar: {err}");
        }
    }

    /// Con Spotify se pausa su reproductor, y la salida cuando este confirma.
    /// Al revés, quedaría bloqueado esperando espacio en el anillo.
    pub(crate) fn toggle_play(&mut self) {
        if let Some(remote) = &self.spotify.remote {
            if remote.playing {
                self.spotify.remote_pause();
            } else {
                self.spotify.remote_play();
            }
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        match (engine.is_paused(), self.spotify.is_active()) {
            _ if !self.wants_play => self.play_current(),
            (true, true) => self.spotify.play(),
            (false, true) => self.spotify.pause(),
            (true, false) => engine.play(),
            (false, false) => engine.pause(),
        }
    }

    pub(crate) fn skip_next(&mut self) {
        if self.spotify.is_remote() {
            self.spotify.remote_next();
            return;
        }
        if self.queue_edited.is_some() {
            self.sync_spotify_queue();
        }
        if self.spotify.is_following() {
            self.spotify.next();
        } else if self.queue.next(false).is_some() {
            self.play_current();
        }
    }

    /// Vuelve al inicio de la canción; si va empezando, pasa a la anterior.
    pub(crate) fn skip_prev(&mut self) {
        if self.spotify.is_remote() {
            if self.position_secs() > 3.0 {
                self.seek(0.0);
            } else {
                self.spotify.remote_previous();
            }
            return;
        }
        if self.queue_edited.is_some() {
            self.sync_spotify_queue();
        }
        if self.spotify.is_following() {
            self.spotify.previous();
        } else if self.position_secs() > 3.0 {
            self.seek(0.0);
        } else {
            self.queue.prev();
            self.play_current();
        }
    }

    pub(crate) fn toggle_shuffle(&mut self) {
        if let Some(remote) = &self.spotify.remote {
            // El orden lo lleva el otro equipo; aquí solo se enciende el botón.
            let on = !remote.shuffle;
            self.spotify.remote_shuffle(on);
            self.queue.mark_shuffle(on);
            return;
        }
        let on = !self.queue.shuffle();
        if self.spotify.is_following() {
            self.spotify.set_shuffle(on);
        } else {
            self.queue.set_shuffle(on);
            self.queue_changed();
        }
    }

    pub(crate) fn cycle_repeat(&mut self) {
        self.queue.repeat = self.queue.repeat.cycle();
        if self.spotify.is_remote() {
            let (all, one) = (self.queue.repeat == Repeat::All, self.queue.repeat == Repeat::One);
            self.spotify.remote_repeat(all, one);
        } else if self.spotify.is_active() {
            let whole = self.queue.items().iter().all(Song::is_spotify);
            let all = self.queue.repeat == Repeat::All && whole;
            self.spotify.set_repeat(all, self.queue.repeat == Repeat::One);
        }
    }

    fn poll_spotify(&mut self) {
        for update in self.spotify.poll() {
            match update {
                Update::Library => self.library_dirty = true,
                Update::Playlist(uri, songs) => {
                    let Some(opened) = self.opened.as_mut().filter(|o| {
                        matches!(&o.source, Some(PlaylistSource::Spotify(open)) if *open == uri)
                    }) else {
                        continue;
                    };
                    self.tracks.refresh();
                    match songs {
                        Ok(songs) => {
                            opened.songs = Some(songs);
                        }
                        Err(err) => {
                            let text = format!("No se pudo abrir \"{}\": {err}", opened.title);
                            opened.songs = Some(Vec::new());
                            self.notify(text);
                        }
                    }
                }
                Update::Search(text, songs) => {
                    if text == self.search.trim() {
                        self.found.truncate(self.found_split);
                        let known: Vec<&str> = self.songs.iter().map(|s| s.id.as_str()).collect();
                        self.found
                            .extend(songs.into_iter().filter(|s| !known.contains(&s.id.as_str())));
                    }
                }
                Update::Origin(kind, item) => self.open_remote(kind, &item),
                Update::SearchItems(text, items) => {
                    if text == self.search.trim() {
                        self.found_items = items;
                    }
                }
                Update::Playing(song) => self.on_spotify_playing(*song),
                Update::Paused => {
                    if let Some(engine) = &self.engine {
                        engine.pause();
                    }
                }
                Update::Ended => self.advance(),
                Update::Stopped => match self.queue.next(true) {
                    Some(_) if !self.spotify.is_following() => self.play_or_skip(),
                    _ => self.finish(),
                },
                Update::Released => {
                    if let Some(engine) = &self.engine {
                        engine.stop();
                    }
                    self.spotify_output = None;
                    self.wants_play = false;
                    self.spotify.load_outputs();
                    self.spotify.watch_remote();
                    self.notify("La música pasó a otro dispositivo.".into());
                }
                Update::Upcoming(uri, songs) => {
                    if self.queue.current().is_some_and(|s| s.id == uri) {
                        self.queue.set_upcoming(songs);
                    }
                }
                // Siguiendo a otro dispositivo, el orden nuevo llega en `Upcoming`.
                Update::Shuffle(on) if self.spotify.is_following() => self.queue.set_shuffle(on),
                // Lo cambiaron en otro dispositivo, pero la lista es de la app:
                // la revuelve aquí y se la pasa a Spotify con el orden nuevo.
                Update::Shuffle(on) => {
                    if self.queue.shuffle() != on {
                        self.queue.set_shuffle(on);
                        self.sync_spotify_queue();
                    }
                }
                Update::Repeat { all, one } => {
                    self.queue.repeat = match (all, one) {
                        (_, true) => Repeat::One,
                        (true, _) => Repeat::All,
                        _ => Repeat::Off,
                    };
                }
                Update::Unavailable(give_up) => {
                    if give_up {
                        self.finish();
                        self.notify(
                            "Spotify no entregó las últimas canciones. Revisa tu conexión y que \
                             la cuenta sea Premium."
                                .into(),
                        );
                    } else {
                        let title = self.queue.current().map_or("", |s| &s.title);
                        self.notify(format!("\"{title}\" no está disponible en Spotify."));
                    }
                }
                Update::Disconnected(msg) => {
                    if let Some(engine) = &self.engine {
                        engine.stop();
                    }
                    self.spotify_output = None;
                    self.finish();
                    self.notify(format!("Spotify se desconectó: {msg}"));
                }
                Update::Remote(song) => {
                    self.playing_from = None;
                    self.file_duration = None;
                    self.queue.mark_shuffle(self.spotify.remote.as_ref().is_some_and(|r| r.shuffle));
                    self.queue.play_from(vec![(*song).clone()], 0);
                    self.song_started(*song);
                }
                Update::RemoteQueue(songs) => {
                    // Solo si todavía es la misma canción.
                    if self.spotify.remote.as_ref().is_some_and(|r| self.queue.current().is_some_and(|s| s.id == r.song.id)) {
                        self.queue.set_upcoming(songs);
                    }
                }
                Update::RemoteEnded => {
                    self.wants_play = false;
                    self.notify("Se terminó la música del otro dispositivo.".into());
                    self.spotify.load_outputs();
                }
                Update::Notice(text) => self.notify(text),
            }
        }
    }

    // ——— Controles del sistema y del teclado ——————————————————————

    fn poll_controls(&mut self, ppp: f32) {
        if let Ok((id, bytes)) = self.cover_rx.try_recv()
            && self.queue.current().is_some_and(|s| s.id == id)
        {
            self.publish_song(Some(&bytes));
        }
        let playing = self.is_playing();
        let mut commands: Vec<SmtcCommand> = self
            .smtc
            .as_ref()
            .map(|(_, rx)| rx.try_iter().collect())
            .unwrap_or_default();
        if let Some(taskbar) = &mut self.taskbar {
            commands.extend(taskbar.poll());
            let area = self.scene_rect * ppp;
            let area = [area.left(), area.top(), area.right(), area.bottom()];
            taskbar.update(playing, area.map(|side| side.round() as i32));
        }
        for command in commands {
            match command {
                SmtcCommand::Toggle => self.toggle_play(),
                SmtcCommand::Play if !self.is_playing() => self.toggle_play(),
                SmtcCommand::Pause if self.is_playing() => self.toggle_play(),
                SmtcCommand::Play | SmtcCommand::Pause => {}
                SmtcCommand::Next => self.skip_next(),
                SmtcCommand::Previous => self.skip_prev(),
            }
        }
        // Estado y posición, con un ritmo moderado.
        if let Some((smtc, _)) = &self.smtc
            && self.wants_play
            && self.smtc_time_at.elapsed() >= Duration::from_millis(400)
        {
            self.smtc_time_at = Instant::now();
            smtc.update_status(
                self.is_playing(),
                Duration::from_secs_f32(self.duration_secs()),
                Duration::from_secs_f32(self.position_secs()),
            );
        }
    }

    /// Publica en SMTC la canción actual.
    fn publish_song(&self, cover: Option<&[u8]>) {
        if let (Some((smtc, _)), Some(song)) = (&self.smtc, self.queue.current()) {
            let duration = Duration::from_secs_f32(self.duration_secs());
            smtc.update_track(&song.title, &song.artist, &song.album, cover, Some(duration));
        }
    }

    pub(crate) fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        self.karaoke = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        if on {
            self.fullscreen_enlarged = !self.scene_big;
            self.enlarge_scene();
        } else if std::mem::take(&mut self.fullscreen_enlarged) {
            self.shrink_scene();
        }
    }

    /// El karaoke siempre va en pantalla completa.
    pub(crate) fn set_karaoke(&mut self, ctx: &egui::Context, on: bool) {
        if self.fullscreen != on {
            self.set_fullscreen(ctx, on);
        }
        self.karaoke = on;
    }

    /// Deja solo el visor, cerrando las columnas.
    pub(crate) fn enlarge_scene(&mut self) {
        if !self.scene_big {
            self.scene_big = true;
            self.columns_before = (self.sidebar_open, self.side_open);
            (self.sidebar_open, self.side_open) = (false, false);
        }
    }

    /// Vuelve a mostrar la página, con las columnas que había.
    pub(crate) fn show_content(&mut self) {
        self.karaoke = false;
        self.page_hidden = false;
        self.shrink_scene();
        // En ventanas angostas, la cola ocupa el lugar de la página.
        if self.window_size[0] < COMPACT {
            self.side_open = false;
        }
    }

    /// Deshace `enlarge_scene`. Una página minimizada sigue así.
    pub(crate) fn shrink_scene(&mut self) {
        if std::mem::take(&mut self.scene_big) {
            let (left, right) = std::mem::take(&mut self.columns_before);
            self.sidebar_open |= left;
            self.side_open |= right;
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let pressed = |key| ctx.input(|i| i.key_pressed(key) && !i.modifiers.any());
        let ctrl = |key| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key));

        // Estos aplican siempre.
        if pressed(Key::F11) {
            self.set_fullscreen(ctx, !self.fullscreen);
        }
        if self.fullscreen && pressed(Key::Escape) {
            self.set_fullscreen(ctx, false);
        }
        if ctrl(Key::F) {
            self.open_search();
        }
        if ctrl(Key::O) {
            self.open_file();
        }
        if ctrl(Key::Comma) {
            self.open_settings();
        }
        if pressed(Key::F5) {
            self.rescan_library();
        }

        // Mientras se escribe, los atajos de letras se desactivan.
        if ctx.egui_wants_keyboard_input() || self.picking.is_some() {
            return;
        }
        if pressed(Key::Space) {
            // Soltar el foco, para que no dispare también el botón enfocado.
            if let Some(id) = ctx.memory(|mem| mem.focused()) {
                ctx.memory_mut(|mem| mem.surrender_focus(id));
            }
            self.toggle_play();
        }
        for (key, step) in [(Key::ArrowRight, 5.0), (Key::ArrowLeft, -5.0)] {
            if pressed(key) {
                let end = (self.duration_secs() - 1.0).max(0.0);
                self.seek((self.position_secs() + step).clamp(0.0, end));
            }
        }
        if pressed(Key::N) {
            self.skip_next();
        }
        if pressed(Key::B) {
            self.skip_prev();
        }
        if pressed(Key::K) {
            self.set_karaoke(ctx, !self.karaoke);
        }
        if pressed(Key::M) {
            self.muted = !self.muted;
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let mut songs = Vec::new();
        for path in dropped {
            if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("toml")) {
                if let Some(entry) = presets::parse_file(&path) {
                    self.apply_preset(entry);
                }
            } else if library::is_audio_file(&path) {
                songs.push(self.song_for(&path));
            }
        }
        if songs.is_empty() {
        } else if self.wants_play {
            self.notify(format!("{} en la cola.", song_count(songs.len())));
            self.queue.add(songs);
            self.queue_changed();
        } else {
            self.play_all(songs);
        }
    }

    // ——— Biblioteca ———————————————————————————————————————————————

    /// Canción de la biblioteca para ese archivo, o una mínima si no está.
    fn song_for(&self, path: &Path) -> Song {
        let id = path.to_string_lossy();
        self.songs
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .unwrap_or_else(|| Song::from_path(path))
    }

    /// Junta archivos, canciones guardadas en Spotify y listas.
    fn rebuild_library(&mut self) {
        self.library_dirty = false;
        let local = self.library.as_ref().map(|lib| lib.songs()).unwrap_or_default();
        // Antes de juntar, que descarta las canciones repetidas.
        self.folders = song::folders(&local);
        self.songs = song::merge(local.into_iter().chain(self.spotify.liked.iter().cloned()));
        self.albums = song::albums(&self.songs);
        // Un álbum guardado en Spotify ya trae todas sus pistas: no repetir el
        // que solo sale de las canciones favoritas.
        let saved: std::collections::HashSet<String> =
            self.spotify.albums.iter().map(|album| fold(&album.name)).collect();
        self.albums.retain(|group| {
            !(group.songs.iter().all(Song::is_spotify) && saved.contains(&fold(&group.title)))
        });
        self.artists = song::artists(&self.songs);
        self.rebuild_playlists();
        self.tracks.refresh();
        self.filter_library();
    }

    fn rebuild_playlists(&mut self) {
        self.playlists_dirty = false;
        let remote = self.spotify.playlists.iter().map(|p| Playlist {
            name: p.name.clone(),
            author: p.owner.clone(),
            art: p.art.clone(),
            source: PlaylistSource::Spotify(p.uri.clone()),
        });
        let files = std::fs::read_dir(playlists_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_playlist(path))
            .map(|path| Playlist {
                name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                author: "En este equipo".into(),
                // La de su primera canción que tenga.
                art: playlist::load(&path)
                    .ok()
                    .and_then(|songs| songs.into_iter().find_map(|s| s.art)),
                source: PlaylistSource::File(path),
            });
        self.playlists = remote.chain(files).collect();
        self.playlists.sort_by_cached_key(|p| fold(&p.name));
        if !self.spotify.liked.is_empty() {
            let liked = Playlist {
                name: "Canciones favoritas".into(),
                author: self.spotify.profile.name.clone(),
                art: Some(LIKED_ART.into()),
                source: PlaylistSource::Liked,
            };
            self.playlists.insert(0, liked);
        }
        self.playlists.sort_by_cached_key(|p| pin_order(&self.pins, &p.source.id()));
        // Las favoritas abiertas siguen los cambios del corazón.
        if let Some(opened) = &mut self.opened
            && matches!(opened.source, Some(PlaylistSource::Liked))
        {
            opened.songs = Some(self.spotify.liked.clone());
        }
    }

    pub(crate) fn is_pinned(&self, source: &PlaylistSource) -> bool {
        self.pins.contains(&source.id())
    }

    pub(crate) fn toggle_pin(&mut self, source: &PlaylistSource) {
        let id = source.id();
        if self.is_pinned(source) {
            self.pins.retain(|pin| *pin != id);
        } else {
            self.pins.push(id);
        }
        self.playlists_dirty = true;
        self.save_config();
    }

    /// Canciones de la biblioteca que coinciden con la búsqueda.
    fn filter_library(&mut self) {
        let words: Vec<String> = fold(&self.search).split_whitespace().map(str::to_owned).collect();
        let catalog = self.found.split_off(self.found_split.min(self.found.len()));
        self.found = if words.is_empty() {
            Vec::new()
        } else {
            self.songs.iter().filter(|s| s.matches(&words)).cloned().collect()
        };
        self.found_split = self.found.len();
        self.found.extend(catalog);
    }

    pub(crate) fn open_search(&mut self) {
        self.page = Page::Search;
        self.show_content();
        self.focus_search = true;
    }

    /// Cambió el texto del buscador.
    pub(crate) fn search_changed(&mut self) {
        self.found.clear();
        self.found_split = 0;
        self.found_items.clear();
        self.filter_library();
        let long_enough = self.search.trim().chars().count() >= 2;
        self.search_at = long_enough.then(|| Instant::now() + SEARCH_DELAY);
    }

    /// Abre un álbum, un artista o una carpeta.
    pub(crate) fn open_group(&mut self, kind: &'static str, group: &Group) {
        self.show_opened(Opened {
            kind,
            title: group.title.clone(),
            author: group.detail.clone(),
            art: group.songs.iter().find_map(|s| s.art.clone()),
            source: None,
            songs: Some(group.songs.clone()),
            from: self.page,
        });
    }

    fn show_opened(&mut self, mut opened: Opened) {
        if let Some(old) = self.opened.as_ref().filter(|_| self.page == Page::Opened) {
            opened.from = old.from;
        }
        self.opened = Some(opened);
        self.show_tracks(Page::Opened);
    }

    /// Muestra la lista abierta o toda la biblioteca, sin filtro.
    pub(crate) fn show_tracks(&mut self, page: Page) {
        self.page = page;
        self.show_content();
        self.tracks = Tracks::default();
    }

    /// Abre el álbum de una canción, si está en la biblioteca.
    pub(crate) fn open_artist_of(&mut self, song: &Song) {
        if song.is_spotify() && !self.spotify.is_offline() {
            self.spotify.find_origin(song.id.clone(), true);
        }
    }

    pub(crate) fn open_album_of(&mut self, song: &Song) {
        if song.is_spotify() && !self.spotify.is_offline() {
            self.spotify.find_origin(song.id.clone(), false);
            return;
        }
        let has_song = |a: &&Group| a.songs.iter().any(|s| s.id == song.id);
        if let Some(album) = self.albums.iter().find(has_song).cloned() {
            self.open_group("Álbum", &album);
        } else {
            self.notify(format!("\"{}\" no está en tus álbumes.", song.album));
        }
    }

    /// Abre un álbum, artista o podcast de Spotify; sus canciones llegan después.
    pub(crate) fn open_remote(&mut self, kind: &'static str, item: &RemoteItem) {
        self.spotify.load_playlist(item.uri.clone());
        self.show_opened(Opened {
            kind,
            title: item.name.clone(),
            author: item.detail.clone(),
            art: item.art.clone(),
            source: Some(PlaylistSource::Spotify(item.uri.clone())),
            songs: None,
            from: self.page,
        });
    }

    pub(crate) fn open_playlist(&mut self, playlist: &Playlist) {
        let songs = match &playlist.source {
            PlaylistSource::Liked => Some(self.spotify.liked.clone()),
            PlaylistSource::Spotify(uri) => {
                self.spotify.load_playlist(uri.clone());
                None
            }
            PlaylistSource::File(path) => match playlist::load(path) {
                Ok(songs) => Some(songs),
                Err(err) => {
                    self.notify(format!("No se pudo abrir \"{}\": {err}", playlist.name));
                    return;
                }
            },
        };
        self.show_opened(Opened {
            kind: "Lista",
            title: playlist.name.clone(),
            author: playlist.author.clone(),
            art: playlist.art.clone(),
            source: Some(playlist.source.clone()),
            songs,
            from: self.page,
        });
    }

    pub(crate) fn delete_playlist(&mut self, name: &str, path: &Path) {
        let result = std::fs::read(path).and_then(|bytes| {
            std::fs::remove_file(path)?;
            Ok(bytes)
        });
        match result {
            Ok(bytes) => {
                let undo = Undo::Playlist(path.to_path_buf(), bytes);
                self.notify_undo(format!("Se borró la lista \"{name}\"."), undo);
            }
            Err(err) => self.notify(format!("No se pudo borrar \"{name}\": {err}")),
        }
        self.playlists_dirty = true;
    }

    /// Cambió el archivo de una lista: si está abierta, se vuelve a leer.
    fn playlist_changed(&mut self, path: &Path) {
        self.playlists_dirty = true;
        if let Some(opened) = &mut self.opened
            && matches!(&opened.source, Some(PlaylistSource::File(open)) if open == path)
            && let Ok(songs) = playlist::load(path)
        {
            opened.songs = Some(songs);
            self.tracks.refresh();
        }
    }

    /// Modifica una lista guardada, con opción de deshacer.
    fn edit_playlist(&mut self, path: &Path, text: String, edit: impl FnOnce(&mut Vec<Song>)) {
        let result = std::fs::read(path).and_then(|bytes| {
            let mut songs = playlist::load(path)?;
            edit(&mut songs);
            playlist::save(path, &songs)?;
            Ok(bytes)
        });
        match result {
            Ok(bytes) => {
                self.notify_undo(text, Undo::Playlist(path.to_path_buf(), bytes));
                self.playlist_changed(path);
            }
            Err(err) => self.notify(format!("No se pudo cambiar la lista: {err}")),
        }
    }

    pub(crate) fn add_to_playlist(&mut self, name: &str, path: &Path, songs: Vec<Song>) {
        let text = match &songs[..] {
            [song] => format!("\"{}\" se agregó a \"{name}\".", song.title),
            songs => format!("{} en \"{name}\".", song_count(songs.len())),
        };
        self.edit_playlist(path, text, |list| list.extend(songs));
    }

    /// Quita la canción que se ve en el lugar `i`, que cambia con el orden.
    pub(crate) fn remove_from_playlist(&mut self, path: &Path, song: &Song, i: usize) {
        self.edit_playlist(path, format!("Se quitó \"{}\".", song.title), |list| {
            let here = list.get(i).is_some_and(|s| s.id == song.id).then_some(i);
            if let Some(i) = here.or_else(|| list.iter().position(|s| s.id == song.id)) {
                list.remove(i);
            }
        });
    }

    pub(crate) fn move_in_playlist(&mut self, path: &Path, song: &Song, from: usize, to: usize) {
        self.edit_playlist(path, format!("Se movió \"{}\".", song.title), |list| {
            if to < list.len() && list.get(from).is_some_and(|s| s.id == song.id) {
                let song = list.remove(from);
                list.insert(to, song);
            }
        });
    }

    pub(crate) fn rename_playlist(&mut self, path: &Path, name: &str) {
        let Some((name, new)) = playlist_file(name) else {
            return;
        };
        // Cambiar solo mayúsculas apunta al mismo archivo.
        let same = fold(&path.to_string_lossy()) == fold(&new.to_string_lossy());
        if new.exists() && !same {
            self.notify(format!("Ya tienes una lista llamada \"{name}\"."));
            return;
        }
        if let Err(err) = std::fs::rename(path, &new) {
            self.notify(format!("No se pudo cambiar el nombre: {err}"));
            return;
        }
        // Deshacer un cambio anterior recrearía el archivo con el nombre viejo.
        self.notice = None;
        let (old, source) = (path.to_string_lossy(), PlaylistSource::File(new));
        for pin in self.pins.iter_mut().filter(|pin| **pin == old) {
            *pin = source.id();
        }
        if let Some(opened) = &mut self.opened {
            opened.title = name;
            opened.source = Some(source);
        }
        self.playlists_dirty = true;
        self.save_config();
    }

    /// Guarda la cola como lista con el nombre escrito en el panel.
    pub(crate) fn save_queue(&mut self) {
        let songs = self.queue.items().to_vec();
        self.create_playlist(&songs);
    }

    /// Crea una lista con el nombre escrito. Devuelve si se pudo.
    pub(crate) fn create_playlist(&mut self, songs: &[Song]) -> bool {
        let Some((name, path)) = playlist_file(&self.list_name) else {
            return false;
        };
        if path.exists() {
            self.notify(format!("Ya tienes una lista llamada \"{name}\"."));
            return false;
        }
        let _ = std::fs::create_dir_all(playlists_dir());
        let result = playlist::save(&path, songs);
        match &result {
            Ok(()) => {
                self.notify(format!("Se guardó la lista \"{name}\"."));
                self.list_name.clear();
                self.playlists_dirty = true;
            }
            Err(err) => self.notify(format!("No se pudo guardar la lista: {err}")),
        }
        result.is_ok()
    }

    pub(crate) fn import_playlist(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Importar lista")
            .add_filter("Lista M3U", &["m3u8", "m3u"])
            .pick_file()
        else {
            return;
        };
        // Guardarla de nuevo deja rutas absolutas: las relativas se romperían.
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let dest = playlists_dir().join(format!("{name}.m3u8"));
        if dest.exists() {
            self.notify(format!("Ya tienes una lista llamada \"{name}\"."));
            return;
        }
        let _ = std::fs::create_dir_all(playlists_dir());
        match playlist::load(&path).and_then(|songs| playlist::save(&dest, &songs)) {
            Ok(()) => self.playlists_dirty = true,
            Err(err) => self.notify(format!("No se pudo importar la lista: {err}")),
        }
    }

    pub(crate) fn open_file(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Abrir audio")
            .add_filter("Audio", &library::AUDIO_EXTS);
        if let Some(dir) = self.last_dir.as_ref() {
            dialog = dialog.set_directory(dir);
        }
        let Some(paths) = dialog.pick_files() else {
            return;
        };
        self.last_dir = paths
            .first()
            .and_then(|p| p.parent())
            .map(|d| d.to_string_lossy().into_owned());
        let songs = paths.iter().map(|p| self.song_for(p)).collect();
        self.play_all(songs);
    }

    pub(crate) fn choose_avatar(&mut self) {
        let dialog = rfd::FileDialog::new()
            .set_title("Elegir foto")
            .add_filter("Imagen", &["png", "jpg", "jpeg"]);
        if let Some(path) = dialog.pick_file() {
            self.avatar.choose(avatar::Source::File(path));
        }
    }

    pub(crate) fn add_music_folder(&mut self) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Carpeta de música")
            .pick_folder()
        else {
            return;
        };
        let folder = folder.to_string_lossy().into_owned();
        if !self.music_folders.contains(&folder) {
            self.music_folders.push(folder);
            self.save_config();
            self.restart_watch();
        }
        self.start_scan();
    }

    /// Vuelve a leer las carpetas de música; solo lee lo que cambió.
    pub(crate) fn rescan_library(&mut self) {
        if self.music_folders.is_empty() {
            self.notify("Agrega una carpeta de música primero.".into());
        } else {
            self.start_scan();
        }
    }

    /// Vigila las carpetas de música de ahora.
    pub(crate) fn restart_watch(&mut self) {
        let folders: Vec<PathBuf> = self.music_folders.iter().map(PathBuf::from).collect();
        self.folder_watch = if folders.is_empty() { None } else { FolderWatcher::new(&folders) };
    }

    /// Actualiza el índice. Sin carpetas, lo vacía.
    pub(crate) fn start_scan(&mut self) {
        let (tx, rx) = mpsc::channel();
        library::spawn_scan(
            self.music_folders.iter().map(PathBuf::from).collect(),
            Config::dir().join("library.db"),
            tx,
        );
        self.scan_rx = Some(rx);
        self.scan_progress = Some((0, 0));
    }

    fn poll_scan(&mut self) {
        let Some(rx) = &self.scan_rx else {
            return;
        };
        for event in rx.try_iter().collect::<Vec<_>>() {
            match event {
                ScanEvent::Progress(done, total) => self.scan_progress = Some((done, total)),
                ScanEvent::Done(added, removed) => {
                    log::info!("Escaneo listo: +{added} actualizadas, -{removed} quitadas");
                    if added + removed > 0 {
                        self.notify(format!(
                            "Biblioteca actualizada: {added} nuevas o cambiadas, {removed} quitadas."
                        ));
                    }
                    self.library_dirty = true;
                    self.scan_rx = None;
                    self.scan_progress = None;
                }
                ScanEvent::Error(err) => {
                    self.scan_rx = None;
                    self.scan_progress = None;
                    self.notify(format!("No se pudieron leer tus carpetas: {err}"));
                }
            }
        }
    }

    // ——— Escenas y configuración ——————————————————————————————————

    pub(crate) fn apply_preset(&mut self, entry: PresetEntry) {
        self.visual = entry.cfg;
        self.active_preset_id = Some(entry.id);
        // Elegida a mano: el aleatorio cuenta desde ya.
        self.scene_shuffle.restart();
        self.save_config();
    }

    /// La escena que se ve; sin elección guardada, la primera.
    pub(crate) fn active_scene_id(&self) -> Option<String> {
        self.active_preset_id.clone().or_else(|| self.presets.first().map(|e| e.id.clone()))
    }

    /// Enciende o apaga las escenas aleatorias.
    pub(crate) fn set_scene_shuffle(&mut self, on: bool) {
        self.shuffle_cfg.enabled = on;
        self.scene_shuffle.restart();
        self.save_config();
    }

    /// Pasa ya a otra escena del aleatorio, con su fundido.
    pub(crate) fn next_scene(&mut self) {
        self.scene_shuffle.skip();
    }

    /// Pone otra de las escenas que entran en el aleatorio. No guarda la
    /// config: cambia seguido y la elegida a mano es la que se recuerda.
    fn shuffle_scene(&mut self) {
        let current = self.active_scene_id().unwrap_or_default();
        let ids: Vec<&str> = self.presets.iter().map(|e| e.id.as_str()).collect();
        let candidates = self.shuffle_cfg.candidates(&ids);
        let Some(id) = self.scene_shuffle.pick(&candidates, &current).map(str::to_owned) else {
            return;
        };
        if let Some(entry) = self.presets.iter().find(|e| e.id == id) {
            self.visual = entry.cfg.clone();
            self.active_preset_id = Some(id);
        }
    }

    /// Carpeta de escenas en uso.
    pub(crate) fn presets_root(&self) -> std::path::PathBuf {
        crate::config::presets_root_opt(self.presets_root_cfg.as_ref())
    }

    /// Vuelve a leer la carpeta compartida con Veeet.
    pub(crate) fn rescan_presets(&mut self) {
        self.presets = presets::scan(&self.presets_root());
        // La escena que se ve también pudo cambiar.
        if let Some(id) = &self.active_preset_id
            && let Some(entry) = self.presets.iter().find(|entry| entry.id == *id)
        {
            self.visual = entry.cfg.clone();
        }
    }

    /// Abre Veeet en la escena que se ve, para editarla ahí.
    pub(crate) fn open_in_veeet(&mut self) {
        let Some(exe) = self.find_veeet() else {
            self.notify("Descarga Veeet en veeet.staytruemx.com para editar escenas.".into());
            return;
        };
        let mut command = std::process::Command::new(&exe);
        if let Some(id) = self.active_scene_id() {
            command.env("VEEET_PRESET", id);
        }
        if let Err(err) = command.spawn() {
            self.notify(format!("No se pudo abrir Veeet: {err}"));
            // Quizá se movió: la próxima vez se vuelve a buscar.
            self.veeet_exe = None;
            self.save_config();
        }
    }

    /// El ejecutable de Veeet: el recordado, uno junto a esta app o en el
    /// PATH, o el que elija el usuario.
    fn find_veeet(&mut self) -> Option<PathBuf> {
        if let Some(path) = self.veeet_exe.as_ref().map(PathBuf::from)
            && path.is_file()
        {
            return Some(path);
        }
        let names = ["Veeet-x64.exe", "veeet.exe"];
        let here = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
        let path_dirs = std::env::var_os("PATH")
            .map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
            .unwrap_or_default();
        let found = here
            .into_iter()
            .chain(path_dirs)
            .flat_map(|dir| names.map(|name| dir.join(name)))
            .find(|path| path.is_file())
            .or_else(|| {
                rfd::FileDialog::new()
                    .set_title("¿Dónde está Veeet?")
                    .add_filter("Veeet", &["exe"])
                    .pick_file()
            })?;
        self.veeet_exe = Some(found.to_string_lossy().into_owned());
        self.save_config();
        Some(found)
    }

    /// Lee las escenas de otra carpeta, o de la de Veeet con `None`.
    pub(crate) fn set_presets_root(&mut self, root: Option<String>) {
        self.presets_root_cfg = root;
        self.rescan_presets();
        self.save_config();
    }

    /// Abre la carpeta de escenas en el Explorador, creándola si no existe.
    pub(crate) fn open_presets_root(&mut self) {
        let root = self.presets_root();
        let opened = std::fs::create_dir_all(&root)
            .and_then(|()| std::process::Command::new("explorer").arg(&root).spawn().map(drop));
        if let Err(err) = opened {
            self.notify(format!("No se pudo abrir {}: {err}", root.display()));
        }
    }

    /// Recuerda la cola y la canción actual para la próxima vez.
    fn save_session(&self) {
        if let Err(err) = playlist::save(&session_path(), self.queue.items()) {
            log::warn!("No se pudo guardar la sesión: {err}");
        }
        self.save_config();
    }

    pub(crate) fn save_config(&self) {
        let eq = self.engine.as_ref().map(|engine| {
            let eq = engine.eq();
            crate::config::EqCfg {
                enabled: eq.enabled.load(Ordering::Relaxed),
                gains: eq.gains().to_vec(),
            }
        });
        Config {
            volume: self.volume,
            colors: self.colors,
            appearance: self.appearance.clone(),
            themes: self.themes.clone(),
            pins: self.pins.clone(),
            animate: self.animate,
            crossfade: self.crossfade,
            spotify_cache_mb: self.spotify.options.cache_mb,
            spotify_kbps: self.spotify.options.kbps,
            spotify_normalize: self.spotify.options.normalize,
            offline: self.spotify.is_offline(),
            tray: self.tray.is_some(),
            global_hotkeys: self.hotkeys.is_some(),
            autostart: self.autostart,
            damaged: false,
            mini_sidebar: self.mini_sidebar,
            keep_title: self.keep_title,
            scene_shuffle: self.shuffle_cfg.clone(),
            veeet_exe: self.veeet_exe.clone(),
            grid_library: self.grid_library,
            grid_songs: self.grid_songs,
            karaoke_scene: self.karaoke_scene,
            hide_sidebar: !(self.sidebar_open || self.columns_before.0),
            columns: self.columns,
            sort: self.sort,
            preset: self.active_preset_id.clone(),
            presets_root: self.presets_root_cfg.clone(),
            last_dir: self.last_dir.clone(),
            music_folders: self.music_folders.clone(),
            spotify_client_id: self.spotify.client_id.clone(),
            session_index: self.queue.index().unwrap_or(0),
            eq: eq.unwrap_or_default(),
            window: crate::config::WindowCfg {
                width: Some(self.window_size[0]),
                height: Some(self.window_size[1]),
                x: self.window_pos.map(|p| p[0]),
                y: self.window_pos.map(|p| p[1]),
            },
        }
        .save();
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
        self.spotify.close();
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
