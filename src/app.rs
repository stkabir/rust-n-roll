//! Aplicación de Rust'n'Roll (F3): visor de Veeet, cola, presets compartidos
//! con Veeet, portadas, tema claro/oscuro, biblioteca indexada en SQLite y
//! playlists M3U.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use lofty::file::TaggedFileExt;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rspotify::prelude::*;
use veeet::viz::{AnalysisFrame, AnalysisSettings, Analyzer, VisualCfg};

use crate::config::{Config, Theme};
use crate::engine::{Engine, TrackInfo};
use crate::eq::{preset_gains, EqShared, EQ_LABELS, EQ_RANGE};
use crate::library::{self, ScanEvent};
use crate::presets::{self, PresetEntry};
use crate::queue::Queue;
use crate::spotify::auth;
use crate::spotify::device::{Device, DeviceEvent, SpotifyRing};
use crate::spotify::{SpotifyFetch, SpotifyItem};
use crate::smtc::{Smtc, SmtcCommand};

const TICK: Duration = Duration::from_millis(16);

/// Vista activa de la barra de navegación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    NowPlaying,
    Library,
    Playlists,
    Spotify,
}

/// Estado de la conexión con Spotify.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpotifyStatus {
    Idle,
    NoClientId,
    LoginPending,
    Connecting,
    Pairing,
    LibraryReady,
    Ready(String),
    Failed(String),
}

pub struct RnrApp {
    pub(crate) engine: Option<Engine>,
    pub(crate) analyzer: Analyzer,
    pub(crate) analysis: AnalysisFrame,
    pub(crate) visual: VisualCfg,
    pub(crate) active_preset_id: Option<String>,
    pub(crate) presets: Vec<PresetEntry>,
    pub(crate) presets_root_cfg: Option<String>,
    pub(crate) presets_root: PathBuf,
    pub(crate) scene_time: f32,
    pub(crate) queue: Queue,
    pub(crate) track: Option<TrackInfo>,
    pub(crate) wants_play: bool,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    pub(crate) seek_value: Option<f32>,
    pub(crate) seeking: bool,
    pub(crate) fullscreen: bool,
    pub(crate) theme: Theme,
    pub(crate) cover: Option<egui::TextureHandle>,
    pub(crate) preset_menu_open: bool,
    pub(crate) queue_open: bool,
    pub(crate) last_dir: Option<String>,
    pub(crate) window_size: [f32; 2],
    pub(crate) window_pos: Option<[f32; 2]>,
    // ——— F3: biblioteca y listas ———
    pub(crate) view: View,
    pub(crate) music_folders: Vec<String>,
    pub(crate) library: Option<library::Library>,
    pub(crate) scan_rx: Option<mpsc::Receiver<ScanEvent>>,
    pub(crate) scan_progress: Option<(usize, usize)>,
    pub(crate) library_dirty: bool,
    pub(crate) track_cache: Vec<library::Track>,
    pub(crate) album_cache: Vec<library::Album>,
    pub(crate) search: String,
    pub(crate) album_filter: Option<(String, String)>,
    pub(crate) lib_mode_albums: bool,
    pub(crate) cover_cache: HashMap<String, Option<egui::TextureHandle>>,
    pub(crate) playlists_dirty: bool,
    pub(crate) playlist_list: Vec<(String, PathBuf)>,
    // fps
    pub(crate) fps_frames: u32,
    pub(crate) fps_at: Instant,
    pub(crate) fps: f32,
    // ——— F4: SMTC, pantalla completa del visor y EQ ———
    pub(crate) smtc: Option<Smtc>,
    pub(crate) smtc_rx: Option<mpsc::Receiver<SmtcCommand>>,
    /// Metadatos ya publicados en SMTC: (título, artista).
    pub(crate) smtc_display: Option<(String, String)>,
    pub(crate) smtc_time_at: Instant,
    /// Portada cruda de la pista actual (para la miniatura de SMTC).
    pub(crate) cover_bytes: Option<Vec<u8>>,
    /// Metadatos de la pista actual: (título, artista, álbum).
    pub(crate) now_meta: Option<(String, String, String)>,
    pub(crate) last_input: Instant,
    pub(crate) eq: Option<Arc<EqShared>>,
    pub(crate) eq_open: bool,
    /// Momento en que inició el login de Spotify (timeout de UI).
    pub(crate) login_started_at: Option<Instant>,
    // ——— F5: Spotify ———
    pub(crate) spotify_client: Option<Arc<Mutex<rspotify::AuthCodePkceSpotify>>>,
    pub(crate) spotify_client_id: Option<String>,
    pub(crate) spotify_status: SpotifyStatus,
    pub(crate) spotify_device: Option<Arc<Device>>,
    pub(crate) spotify_events: Option<mpsc::Receiver<DeviceEvent>>,
    pub(crate) spotify_fetch_tx: mpsc::Sender<SpotifyFetch>,
    pub(crate) spotify_fetch_rx: mpsc::Receiver<SpotifyFetch>,
    pub(crate) playing_spotify: bool,
    pub(crate) spotify_paused: bool,
    pub(crate) spotify_queue: Vec<SpotifyItem>,
    pub(crate) spotify_index: Option<usize>,
    pub(crate) spotify_now: Option<SpotifyItem>,
    pub(crate) spotify_last_pos: Option<u32>,
    pub(crate) playlists: Vec<(String, String)>,
    pub(crate) playlists_offset: u32,
    pub(crate) playlists_done: bool,
    pub(crate) spotify_client_input: String,
}

impl RnrApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: Config) -> Self {
        install_fonts(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx, config.theme);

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

        let engine = match Engine::new() {
            Ok(engine) => Some(engine),
            Err(err) => {
                log::error!("No se pudo abrir el dispositivo de audio: {err:#}");
                None
            }
        };

        let presets_root = config.presets_root();
        let presets = presets::scan(&presets_root);
        log::info!(
            "Presets: {} en {}",
            presets.len(),
            presets_root.display()
        );

        let mut visual = VisualCfg::default();
        let mut active_preset_id = None;
        if let Some(preset) = preset_from_env() {
            // RNR_PRESET manda sobre la config guardada.
            visual.preset = preset;
        } else if let Some(id) = config.preset.as_ref()
            && let Some(entry) = presets::find(&presets, id)
        {
            visual = entry.cfg.clone();
            active_preset_id = Some(id.clone());
        }

        let analyzer = Analyzer::new(
            engine
                .as_ref()
                .map(|e| e.output_rate())
                .unwrap_or(48_000),
        );

        let window_size = [
            config.window.width.unwrap_or(1024.0),
            config.window.height.unwrap_or(640.0),
        ];

        // Biblioteca: abrir índice y escanear si hay carpetas configuradas.
        let library = match library::Library::open(&Config::dir().join("library.db")) {
            Ok(lib) => {
                log::info!("Biblioteca: {} pistas indexadas", lib.track_count());
                Some(lib)
            }
            Err(err) => {
                log::error!("No se pudo abrir library.db: {err:#}");
                None
            }
        };
        let music_folders = config.music_folders.clone();
        let (spotify_fetch_tx, spotify_fetch_rx) = mpsc::channel();

        let mut app = Self {
            engine,
            analyzer,
            analysis: AnalysisFrame::default(),
            visual,
            active_preset_id,
            presets,
            presets_root_cfg: config.presets_root.clone(),
            presets_root,
            scene_time: 0.0,
            queue: Queue::new(),
            track: None,
            wants_play: false,
            volume: config.volume.clamp(0.0, 1.0).max(0.05),
            muted: false,
            seek_value: None,
            seeking: false,
            fullscreen: false,
            theme: config.theme,
            cover: None,
            preset_menu_open: false,
            queue_open: false,
            last_dir: config.last_dir.clone(),
            window_size,
            window_pos: config
                .window
                .x
                .zip(config.window.y)
                .map(|(x, y)| [x, y]),
            view: View::NowPlaying,
            music_folders,
            library,
            scan_rx: None,
            scan_progress: None,
            library_dirty: false,
            track_cache: Vec::new(),
            album_cache: Vec::new(),
            search: String::new(),
            album_filter: None,
            lib_mode_albums: true,
            cover_cache: HashMap::new(),
            playlists_dirty: false,
            playlist_list: Vec::new(),
            fps_frames: 0,
            fps_at: Instant::now(),
            fps: 0.0,
            smtc: None,
            smtc_rx: None,
            smtc_display: None,
            smtc_time_at: Instant::now(),
            cover_bytes: None,
            now_meta: None,
            last_input: Instant::now(),
            eq: None,
            eq_open: false,
            login_started_at: None,
            spotify_client: None,
            spotify_client_id: config.spotify_client_id.clone(),
            spotify_status: SpotifyStatus::Idle,
            spotify_device: None,
            spotify_events: None,
            spotify_fetch_tx,
            spotify_fetch_rx,
            playing_spotify: false,
            spotify_paused: false,
            spotify_queue: Vec::new(),
            spotify_index: None,
            spotify_now: None,
            spotify_last_pos: None,
            playlists: Vec::new(),
            playlists_offset: 0,
            playlists_done: false,
            spotify_client_input: String::new(),
        };

        // Ecualizador: aplicar lo guardado en la config.
        if let Some(eq) = app.engine.as_ref().map(|e| e.eq()) {
            let mut gains = [0.0f32; 10];
            for (i, g) in config.eq.gains.iter().take(10).enumerate() {
                gains[i] = g.clamp(-EQ_RANGE, EQ_RANGE);
            }
            eq.set(config.eq.enabled, gains);
            app.eq = Some(eq);
        }

        // Spotify: cliente PKCE para la biblioteca (Web API) y estado inicial.
        if let Some(client_id) = config.spotify_client_id.clone() {
            let client = Arc::new(Mutex::new(auth::build_client(
                &client_id,
                Config::dir().join("token.json"),
            )));
            app.spotify_client = Some(client.clone());
            app.spotify_status = SpotifyStatus::LibraryReady;
            match client.lock().unwrap().read_token_cache(true) {
                Ok(Some(token)) if !token.is_expired() => {
                    // Token vigente: la biblioteca está lista sin login.
                }
                Ok(_) => {
                    app.spotify_status = SpotifyStatus::Idle;
                }
                Err(err) => {
                    log::warn!("Cache de token de Spotify: {err}");
                    app.spotify_status = SpotifyStatus::Idle;
                }
            }
        } else {
            app.spotify_status = SpotifyStatus::NoClientId;
        }

        // SMTC: enganchar a la ventana del app.
        if let Some(hwnd) = cc
            .window_handle()
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(w) => Some(w.hwnd.get() as isize),
                _ => None,
            })
        {
            match Smtc::for_window(hwnd) {
                Ok((smtc, rx)) => {
                    log::info!("SMTC enganchado a la ventana");
                    app.smtc = Some(smtc);
                    app.smtc_rx = Some(rx);
                }
                Err(err) => log::warn!("SMTC no disponible: {err:#}"),
            }
        }

        if !app.music_folders.is_empty() {
            app.start_scan();
        }
        app
    }

    // ——— tick ————————————————————————————————————————————————

    pub(crate) fn tick(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
        let now = Instant::now();

        // Cualquier entrada de input retrasa el auto-ocultado del visor.
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_input = now;
        }

        // Geometría de la ventana, para recordar posición y tamaño.
        if let Some(window) = frame.winit_window() {
            let ppp = ctx.pixels_per_point() as f64;
            let size = window.inner_size().to_logical::<f32>(ppp);
            self.window_size = [size.width, size.height];
            let pos = window.outer_position().ok().map(|p| {
                let pos = p.to_logical::<f32>(ppp);
                [pos.x, pos.y]
            });
            if pos.is_some() {
                self.window_pos = pos;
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

            engine.set_volume(if self.muted { 0.0 } else { self.volume });
        }

        // Auto-avance: la pista local terminó por sí sola (Spotify avanza
        // con sus propios eventos EndOfTrack).
        if !self.playing_spotify
            && self.wants_play
            && self
                .engine
                .as_ref()
                .is_some_and(|e| e.ended() && !e.is_paused())
        {
            match self.queue.next(true) {
                Some(path) => {
                    if let Err(err) = self.play_path(ctx, &path) {
                        log::error!("No se pudo avanzar: {err:#}");
                        self.wants_play = false;
                    }
                }
                None => {
                    self.wants_play = false;
                    if let Some(smtc) = &self.smtc {
                        smtc.clear();
                    }
                }
            }
        }

        // Eventos del hilo de escaneo.
        self.poll_scan_events();

        // Spotify: eventos del dispositivo y resultados de los hilos de fondo.
        self.poll_spotify(ctx);

        // Comandos de SMTC (overlay de Windows y teclas de medios).
        self.poll_smtc(ctx);

        // Estado y posición hacia SMTC, con un ritmo moderado.
        if let Some(smtc) = &self.smtc
            && self.smtc_time_at.elapsed() >= Duration::from_millis(400)
        {
            self.smtc_time_at = now;
            if self.playing_spotify {
                let playing = !self.spotify_paused;
                let duration = self
                    .spotify_now
                    .as_ref()
                    .map(|t| Duration::from_millis(t.duration_ms as u64))
                    .unwrap_or(Duration::ZERO);
                let position = self
                    .spotify_last_pos
                    .map(|p| Duration::from_millis(p as u64))
                    .unwrap_or(Duration::ZERO);
                smtc.update_status(playing, duration, position);
            } else if let Some(engine) = &self.engine {
                let playing = self.wants_play && !engine.is_paused();
                let duration = self
                    .track
                    .as_ref()
                    .and_then(|t| t.duration)
                    .unwrap_or(Duration::ZERO);
                smtc.update_status(playing, duration, engine.position());
            }
        }

        let settings = AnalysisSettings {
            gain: self.visual.gain,
            spectrum_smoothing: self.visual.spectrum_smoothing,
            beat_sensitivity: self.visual.beat_sensitivity,
            motion_smoothing: self.visual.smoothing,
            freq_influence: self.visual.freq_influence,
        };
        self.analysis = self.analyzer.analyze(dt, &settings);
        self.scene_time += dt * self.visual.time_scale.clamp(0.0, 4.0);

        let ppp = ctx.pixels_per_point();
        let screen = ctx.content_rect();
        let width_px = screen.width() * ppp;
        let height_px = screen.height() * ppp;

        if let Some(render_state) = frame.wgpu_render_state()
            && let Some(renderer) = render_state
                .renderer
                .write()
                .callback_resources
                .get_mut::<veeet::viz::render::WaveRenderer>()
        {
            renderer.update_scene(
                &self.analysis,
                &self.visual,
                width_px,
                height_px,
                self.scene_time,
                ppp,
                1.0,
            );
        }

        self.handle_keys(ctx, frame);
        self.handle_drops(ctx);
        self.update_fps();
        ctx.request_repaint_after(TICK);
    }

    fn poll_scan_events(&mut self) {
        let mut finished: Option<(usize, usize)> = None;
        let mut errored: Option<String> = None;
        let mut progress: Option<(usize, usize)> = None;
        let mut disconnected = false;
        if let Some(rx) = &self.scan_rx {
            loop {
                match rx.try_recv() {
                    Ok(ScanEvent::Progress(a, b)) => progress = Some((a, b)),
                    Ok(ScanEvent::Done(added, removed)) => {
                        finished = Some((added, removed));
                        break;
                    }
                    Ok(ScanEvent::Error(err)) => {
                        errored = Some(err);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if let Some(p) = progress {
            self.scan_progress = Some(p);
        }
        if let Some((added, removed)) = finished {
            log::info!("Escaneo listo: +{added} actualizadas, -{removed} quitadas");
            self.scan_rx = None;
            self.scan_progress = None;
            self.library_dirty = true;
        }
        if let Some(err) = errored {
            log::error!("Escaneo: {err}");
            self.scan_rx = None;
            self.scan_progress = None;
        }
        if disconnected {
            self.scan_rx = None;
        }
    }

    // ——— Spotify (F5) ————————————————————————————————————————

    /// Levanta el dispositivo de librespot (emparejamiento zeroconf la
    /// primera vez; luego usa las credenciales cacheadas).
    pub(crate) fn connect_spotify(&mut self) {
        self.spotify_status = SpotifyStatus::Connecting;
        // Reemplazar el dispositivo anterior si lo hay (los reintentos no
        // deben apilar sesiones).
        if let Some(old) = self.spotify_device.take() {
            old.shutdown();
        }
        self.spotify_events = None;
        match Device::start(Config::dir(), 262_144) {
            Ok((device, events)) => {
                self.spotify_device = Some(device);
                self.spotify_events = Some(events);
                log::info!("Dispositivo Spotify iniciado");
            }
            Err(err) => {
                self.spotify_status = SpotifyStatus::Failed(format!("{err:#}"));
            }
        }
    }

    /// Login PKCE en hilo aparte (el navegador manda el redirect local).
    pub(crate) fn spotify_login(&mut self) {
        let Some(client) = self.spotify_client.clone() else {
            return;
        };
        self.spotify_status = SpotifyStatus::LoginPending;
        self.login_started_at = Some(Instant::now());
        let tx = self.spotify_fetch_tx.clone();
        std::thread::spawn(move || {
            log::info!("Spotify: hilo de login iniciado");
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut guard = match client.lock() {
                    Ok(guard) => guard,
                    Err(_) => {
                        let _ = tx.send(SpotifyFetch::Err("client lock".into()));
                        return;
                    }
                };
                match auth::login_blocking(&mut guard) {
                    Ok(token) => {
                        drop(guard);
                        let _ = tx.send(SpotifyFetch::Token(token));
                    }
                    Err(err) => {
                        let _ = tx.send(SpotifyFetch::Err(format!("login: {err:#}")));
                    }
                }
            }));
            if result.is_err() {
                log::error!("Spotify: panic durante el login");
                let _ = tx.send(SpotifyFetch::Err(
                    "panic durante el login (ver logs)".into(),
                ));
            }
        });
    }

    /// Primera página de playlists del usuario.
    pub(crate) fn spotify_load_playlists(&mut self) {
        let Some(client) = self.spotify_client.clone() else {
            return;
        };
        let offset = self.playlists_offset;
        let tx = self.spotify_fetch_tx.clone();
        std::thread::spawn(move || {
            use rspotify::prelude::*;
            let guard = match client.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            match guard.current_user_playlists_manual(Some(50), Some(offset)) {
                Ok(page) => {
                    let total = page.total;
                    let more =
                        total > 0 && (offset + page.items.len() as u32) < total;
                    let items = page
                        .items
                        .into_iter()
                        .map(|p| (p.id.uri(), p.name))
                        .collect();
                    let _ = tx.send(SpotifyFetch::Playlists(items, more));
                }
                Err(err) => {
                    let _ = tx.send(SpotifyFetch::Err(format!("playlists: {err}")));
                }
            }
        });
    }

    /// Carga una playlist (o "Me gusta") en la cola de Spotify.
    pub(crate) fn spotify_load_list(&mut self, playlist_id: Option<String>) {
        let Some(client) = self.spotify_client.clone() else {
            return;
        };
        let tx = self.spotify_fetch_tx.clone();
        std::thread::spawn(move || {
            use rspotify::prelude::*;
            let guard = match client.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            let result = match playlist_id {
                None => {
                    // Me gusta.
                    match guard.current_user_saved_tracks_manual(None, Some(100), Some(0)) {
                        Ok(page) => Ok(items_from_tracks(
                            page.items.into_iter().map(|s| s.track),
                        )),
                        Err(err) => Err(err.to_string()),
                    }
                }
                Some(id) => match rspotify::model::PlaylistId::from_id_or_uri(&id) {
                    Ok(pid) => {
                        match guard.playlist_items_manual(pid, None, None, Some(100), Some(0)) {
                            Ok(page) => {
                                let tracks = page
                                    .items
                                    .into_iter()
                                    .filter_map(|i| i.item)
                                    .filter_map(|item| match item {
                                        rspotify::model::PlayableItem::Track(track) => {
                                            Some(track)
                                        }
                                        _ => None,
                                    });
                                Ok(items_from_tracks(tracks))
                            }
                            Err(err) => Err(err.to_string()),
                        }
                    }
                    Err(err) => Err(err.to_string()),
                },
            };
            match result {
                Ok(items) => {
                    let _ = tx.send(SpotifyFetch::Items(items));
                }
                Err(err) => {
                    let _ = tx.send(SpotifyFetch::Err(format!("pistas: {err}")));
                }
            }
        });
    }

    /// Metadatos de la pista en reproducción (título, artista, portada).
    fn spotify_request_meta(&mut self, uri: String) {
        let Some(client) = self.spotify_client.clone() else {
            return;
        };
        let tx = self.spotify_fetch_tx.clone();
        std::thread::spawn(move || {
            use rspotify::prelude::*;
            let guard = match client.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            let meta = (|| -> anyhow::Result<SpotifyItem> {
                let track_id = rspotify::model::TrackId::from_uri(&uri)?;
                let track = guard.track(track_id, None)?;
                let artists = track
                    .artists
                    .iter()
                    .map(|a| a.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ");
                let album = track.album.name.clone();
                let art_url = track.album.images.first().map(|i| i.url.clone());
                Ok(SpotifyItem {
                    uri: uri.clone(),
                    title: track.name,
                    artists,
                    album,
                    duration_ms: track.duration.num_milliseconds() as u32,
                    art_url,
                })
            })();
            match meta {
                Ok(mut item) => {
                    let art = item
                        .art_url
                        .clone()
                        .and_then(|url| fetch_bytes(&url).ok());
                    let _ = tx.send(SpotifyFetch::Meta(item, art));
                }
                Err(err) => {
                    let _ = tx.send(SpotifyFetch::Err(format!("meta: {err:#}")));
                }
            }
        });
    }

    fn poll_spotify(&mut self, ctx: &egui::Context) {
        // Timeout del login: si no hay novedades en 2 minutos, avisar.
        if self.spotify_status == SpotifyStatus::LoginPending
            && let Some(started) = self.login_started_at
            && started.elapsed() > Duration::from_secs(120)
        {
            self.spotify_status = SpotifyStatus::Failed(
                "el login tardó demasiado; inténtalo de nuevo".into(),
            );
            self.login_started_at = None;
        }

        // Eventos del dispositivo.
        let mut events = Vec::new();
        if let Some(rx) = &self.spotify_events {
            while let Ok(event) = rx.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                DeviceEvent::Pairing => {
                    log::info!("Spotify: esperando emparejamiento");
                    self.spotify_status = SpotifyStatus::Pairing;
                }
                DeviceEvent::Connected(user) => {
                    log::info!("Spotify conectado: {}", if user.is_empty() { "(usuario)" } else { &user });
                    self.spotify_status = SpotifyStatus::Ready(if user.is_empty() {
                        "tu cuenta".to_string()
                    } else {
                        user
                    });
                    self.playlists.clear();
                    self.playlists_offset = 0;
                    self.playlists_done = false;
                    if self.spotify_client.is_some() {
                        self.spotify_load_playlists();
                    }
                }
                DeviceEvent::Error(msg) => {
                    log::error!("Spotify: {msg}");
                    self.spotify_status = SpotifyStatus::Failed(msg);
                    self.playing_spotify = false;
                }
                DeviceEvent::Playing(uri, pos) => {
                    self.playing_spotify = true;
                    self.spotify_paused = false;
                    self.spotify_last_pos = Some(pos);
                    if self
                        .spotify_now
                        .as_ref()
                        .is_none_or(|t| t.uri != uri)
                    {
                        self.spotify_now = None;
                        self.cover = None;
                        self.cover_bytes = None;
                        self.smtc_display = None;
                        self.spotify_request_meta(uri);
                    }                }
                DeviceEvent::Paused(_uri, pos) => {
                    self.spotify_paused = true;
                    self.spotify_last_pos = Some(pos);
                }
                DeviceEvent::EndOfTrack(uri) => {
                    if self
                        .spotify_now
                        .as_ref()
                        .is_none_or(|t| t.uri == uri)
                    {
                        self.spotify_advance(ctx);
                    }
                }
                DeviceEvent::Stopped => {}
            }
        }

        // Resultados de los hilos de fondo.
        let mut fetches = Vec::new();
        while let Ok(fetch) = self.spotify_fetch_rx.try_recv() {
            fetches.push(fetch);
        }
        for fetch in fetches {
            match fetch {
                SpotifyFetch::Token(token) => {
                    log::info!("Spotify: token recibido — biblioteca lista");
                    self.login_started_at = None;
                    self.spotify_status = SpotifyStatus::LibraryReady;
                }
                SpotifyFetch::Playlists(items, more) => {
                    self.playlists.extend(items);
                    self.playlists_offset += 50;
                    self.playlists_done = !more;
                }
                SpotifyFetch::Items(items) => {
                    self.spotify_queue = items;
                    self.spotify_index = Some(0);
                    self.spotify_now = None;
                    self.smtc_display = None;
                    self.playing_spotify = true;
                    self.spotify_paused = false;
                    self.wants_play = true;
                    if let (Some(device), Some(first)) =
                        (&self.spotify_device, self.spotify_queue.first())
                    {
                        device.load(&first.uri);
                        self.view = View::NowPlaying;
                    }
                }
                SpotifyFetch::Meta(item, art) => {
                    self.now_meta =
                        Some((item.title.clone(), item.artists.clone(), item.album.clone()));
                    if let Some(bytes) = art {
                        self.load_texture_from_bytes(ctx, &bytes);
                        self.cover_bytes = Some(bytes);
                    }
                    self.spotify_now = Some(item);
                    self.update_smtc_display();
                }
                SpotifyFetch::Err(msg) => {
                    log::warn!("Spotify: {msg}");
                    self.login_started_at = None;
                    if self.spotify_status == SpotifyStatus::LoginPending {
                        self.spotify_status = SpotifyStatus::Failed(msg);
                    }
                }
            }
        }
    }

    /// Siguiente pista de Spotify al terminar la actual.
    fn spotify_advance(&mut self, ctx: &egui::Context) {
        let next = self
            .spotify_index
            .map(|i| i + 1)
            .filter(|i| *i < self.spotify_queue.len());
        match next {
            Some(i) => {
                self.spotify_index = Some(i);
                if let (Some(device), Some(item)) =
                    (&self.spotify_device, self.spotify_queue.get(i))
                {
                    self.spotify_now = None;
                    self.smtc_display = None;
                    device.load(&item.uri);
                    self.playing_spotify = true;
                    self.spotify_paused = false;
                    self.wants_play = true;
                }
            }
            None => {
                self.playing_spotify = false;
                self.wants_play = false;
                self.spotify_last_pos = None;
                if let Some(device) = &self.spotify_device {
                    device.stop();
                }
                if let Some(smtc) = &self.smtc {
                    smtc.clear();
                }
            }
        }
    }

    /// Reproduce la pista i de la cola de Spotify.
    pub(crate) fn spotify_play_index(&mut self, i: usize) {
        let Some(item) = self.spotify_queue.get(i) else {
            return;
        };
        self.spotify_index = Some(i);
        self.spotify_now = None;
        self.smtc_display = None;
        self.playing_spotify = true;
        self.spotify_paused = false;
        self.wants_play = true;
        if let Some(device) = &self.spotify_device {
            device.load(&item.uri);
        }
    }

    /// Página siguiente de playlists.
    pub(crate) fn spotify_more_playlists(&mut self) {
        if !self.playlists_done {
            self.spotify_load_playlists();
        }
    }

    /// Portada de Spotify desde bytes (imagen ya descargada).
    fn load_texture_from_bytes(&mut self, ctx: &egui::Context, bytes: &[u8]) {
        if let Ok(img) = image::load_from_memory(bytes) {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels: Vec<egui::Color32> = rgba
                .as_raw()
                .chunks_exact(4)
                .map(|p| {
                    egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])
                })
                .collect();
            self.cover = Some(ctx.load_texture(
                "spotify-cover",
                egui::ColorImage {
                    size,
                    source_size: egui::Vec2::new(size[0] as f32, size[1] as f32),
                    pixels,
                },
                egui::TextureOptions::LINEAR,
            ));
        }
    }

    /// Comandos que llegan desde el overlay de Windows.
    /// Comandos que llegan desde el overlay de Windows.
    fn poll_smtc(&mut self, ctx: &egui::Context) {
        let mut commands = Vec::new();
        if let Some(rx) = &self.smtc_rx {
            while let Ok(command) = rx.try_recv() {
                commands.push(command);
            }
        }
        for command in commands {
            match command {
                SmtcCommand::Play => {
                    if let Some(engine) = &self.engine
                        && self.wants_play
                        && engine.is_paused()
                    {
                        engine.play();
                    }
                }
                SmtcCommand::Pause => {
                    if let Some(engine) = &self.engine {
                        engine.pause();
                    }
                }
                SmtcCommand::Next => self.skip_next(ctx),
                SmtcCommand::Previous => self.skip_prev(ctx),
            }
        }
    }

    /// Publica en SMTC los metadatos si la pista cambió.
    fn update_smtc_display(&mut self) {
        let Some(smtc) = &self.smtc else {
            return;
        };
        let Some(meta) = &self.now_meta else {
            return;
        };
        let changed = self
            .smtc_display
            .as_ref()
            .is_none_or(|d| d != &(meta.0.clone(), meta.1.clone()));
        if !changed {
            return;
        }
        self.smtc_display = Some((meta.0.clone(), meta.1.clone()));
        let duration = if self.playing_spotify {
            self.spotify_now
                .as_ref()
                .map(|t| Duration::from_millis(t.duration_ms as u64))
        } else {
            self.track.as_ref().and_then(|t| t.duration)
        };
        smtc.update_track(
            &meta.0,
            &meta.1,
            &meta.2,
            self.cover_bytes.as_deref(),
            duration,
        );
    }

    fn handle_keys(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // F11 y Esc aplican siempre.
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            self.fullscreen = !self.fullscreen;
            if let Some(window) = frame.winit_window() {
                use winit::window::Fullscreen;
                window.set_fullscreen(if self.fullscreen {
                    Some(Fullscreen::Borderless(None))
                } else {
                    None
                });
            }
        }
        // Esc sale del visor a pantalla completa.
        if self.fullscreen && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.fullscreen = false;
            if let Some(window) = frame.winit_window() {
                window.set_fullscreen(None);
            }
        }

        // Mientras se escribe (TextEdit enfocado), los atajos de letras se
        // desactivan para no interferir con el texto.
        if ctx.egui_wants_keyboard_input() {
            return;
        }

        // Space sobre un botón enfocado: soltar el foco para que no dispare
        // el botón y el toggle a la vez.
        if ctx.input(|i| i.key_pressed(egui::Key::Space))
            && let Some(id) = ctx.memory(|mem| mem.focused())
        {
            ctx.memory_mut(|mem| mem.surrender_focus(id));
        }
        if ctx.input(|i| {
            i.key_pressed(egui::Key::Space) && !i.modifiers.any()
        }) {
            self.toggle_play();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::O) && i.modifiers.ctrl) {
            self.open_file(ctx);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::N) && !i.modifiers.any()) {
            self.skip_next(ctx);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::B) && !i.modifiers.any()) {
            self.skip_prev(ctx);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::M) && !i.modifiers.any()) {
            self.muted = !self.muted;
            log::info!("Silencio: {}", self.muted);
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        let mut files: Vec<PathBuf> = Vec::new();
        for path in dropped {
            if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("toml")) {
                if let Some(entry) = presets::parse_file(&path, presets::Origin::Market) {
                    log::info!("Preset aplicado: {} ({})", entry.name, entry.id);
                    self.apply_preset(ctx, entry);
                }
                continue;
            }
            files.push(path);
        }
        if files.is_empty() {
            return;
        }
        if let Some(start) = self.queue.add(files)
            && !self.wants_play
        {
            self.queue.play_from(self.queue.items().to_vec(), Some(start));
            if let Some(path) = self.queue.current().cloned() {
                if let Err(err) = self.play_path(ctx, &path) {
                    log::error!("No se pudo abrir: {err:#}");
                }
            }
        }
    }

    // ——— reproducción ————————————————————————————————————————

    pub(crate) fn play_path(&mut self, ctx: &egui::Context, path: &Path) -> anyhow::Result<()> {
        let engine = self.engine.as_ref().ok_or_else(|| {
            anyhow::anyhow!("no hay dispositivo de audio")
        })?;
        let info = engine.play_file(path)?;
        self.load_cover(ctx, path);
        log::info!(
            "Reproduciendo {}: {} Hz · {} canales",
            info.title(),
            info.rate,
            info.channels
        );
        self.track = Some(info);
        self.now_meta = Some(self.lookup_meta(path));
        self.update_smtc_display();
        self.wants_play = true;
        self.seeking = false;
        self.seek_value = None;
        Ok(())
    }

    /// Metadatos de la pista: tags de la biblioteca si la conoce, o el
    /// nombre del archivo como respaldo.
    fn lookup_meta(&self, path: &Path) -> (String, String, String) {
        let path_str = path.to_string_lossy();
        if let Some(lib) = &self.library
            && let Some(t) = lib.track_by_path(&path_str)
            && !t.title.trim().is_empty()
        {
            return (t.title, t.artist, t.album);
        }
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Sin título".to_string());
        (title, "Artista desconocido".to_string(), "Álbum desconocido".to_string())
    }

    pub(crate) fn open_file(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Abrir audio")
            .add_filter(
                "Audio",
                &["mp3", "flac", "ogg", "oga", "wav", "m4a", "aac"],
            );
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
        self.queue.play_from(paths, Some(0));
        if let Some(path) = self.queue.current() {
            let path = path.clone();
            if let Err(err) = self.play_path(ctx, &path) {
                log::error!("No se pudo abrir el archivo: {err:#}");
            }
        }
    }

    pub(crate) fn skip_next(&mut self, ctx: &egui::Context) {
        if self.playing_spotify {
            let next = self
                .spotify_index
                .map(|i| i + 1)
                .filter(|i| *i < self.spotify_queue.len());
            if let (Some(device), Some(i)) = (&self.spotify_device, next) {
                self.spotify_index = Some(i);
                if let Some(item) = self.spotify_queue.get(i) {
                    self.spotify_now = None;
                    self.smtc_display = None;
                    device.load(&item.uri);
                    self.spotify_paused = false;
                    self.wants_play = true;
                }
            }
            return;
        }
        let Some(path) = self.queue.next(false) else {
            log::info!("Fin de la cola");
            return;
        };
        if let Err(err) = self.play_path(ctx, &path) {
            log::error!("No se pudo avanzar: {err:#}");
            self.wants_play = false;
        }
    }

    pub(crate) fn skip_prev(&mut self, ctx: &egui::Context) {
        if self.playing_spotify {
            let prev = match self.spotify_index {
                Some(0) => 0,
                Some(i) => i - 1,
                None => return,
            };
            if let (Some(device), Some(item)) =
                (&self.spotify_device, self.spotify_queue.get(prev))
            {
                self.spotify_index = Some(prev);
                self.spotify_now = None;
                self.smtc_display = None;
                device.load(&item.uri);
                self.spotify_paused = false;
                self.wants_play = true;
            }
            return;
        }
        let Some(path) = self.queue.prev() else {
            log::info!("La cola está vacía");
            return;
        };
        if let Err(err) = self.play_path(ctx, &path) {
            log::error!("No se pudo retroceder: {err:#}");
            self.wants_play = false;
        }
    }

    pub(crate) fn toggle_play(&mut self) {
        if self.playing_spotify {
            if let Some(device) = &self.spotify_device {
                if self.spotify_paused {
                    device.play();
                    self.spotify_paused = false;
                } else {
                    device.pause();
                    self.spotify_paused = true;
                }
            }
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        if engine.is_paused() {
            if self.wants_play {
                engine.play();
            } else {
                log::info!("No hay pista en la cola");
            }
        } else {
            engine.pause();
        }
    }

    /// Portada embebida de la pista (lofty + image → textura egui).
    fn load_cover(&mut self, ctx: &egui::Context, path: &Path) {
        self.cover = None;
        self.cover_bytes = None;
        let Ok(tagged) = lofty::read_from_path(path) else {
            return;
        };
        let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) else {
            return;
        };
        let Some(pic) = tag.pictures().first() else {
            return;
        };
        let raw = pic.data().to_vec();
        self.cover_bytes = Some(raw.clone());
        let Ok(img) = image::load_from_memory(&raw) else {
            return;
        };
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let pixels: Vec<egui::Color32> = rgba
            .as_raw()
            .chunks_exact(4)
            .map(|p| {
                egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])
            })
            .collect();
        let texture = ctx.load_texture(
            "cover",
            egui::ColorImage {
                size,
                source_size: egui::Vec2::new(size[0] as f32, size[1] as f32),
                pixels,
            },
            egui::TextureOptions::LINEAR,
        );
        self.cover = Some(texture);
    }

    // ——— biblioteca: escaneo ——————————————————————————————————

    pub(crate) fn start_scan(&mut self) {
        if self.music_folders.is_empty() {
            log::info!("Sin carpetas de música configuradas");
            return;
        }
        let (tx, rx) = mpsc::channel();
        library::spawn_scan(
            self.music_folders.iter().map(PathBuf::from).collect(),
            Config::dir().join("library.db"),
            Config::dir().join("covers"),
            tx,
        );
        self.scan_rx = Some(rx);
        self.scan_progress = Some((0, 0));
        log::info!(
            "Escaneo iniciado: {} carpeta(s)",
            self.music_folders.len()
        );
    }

    pub(crate) fn add_music_folder(&mut self, ctx: &egui::Context) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Carpeta de música")
            .pick_folder()
        else {
            return;
        };
        let folder_str = folder.to_string_lossy().into_owned();
        if !self.music_folders.contains(&folder_str) {
            self.music_folders.push(folder_str);
            self.save_config();
        }
        self.start_scan();
        ctx.request_repaint();
    }

    // ——— presets ——————————————————————————————————————————————

    fn apply_preset(&mut self, ctx: &egui::Context, entry: PresetEntry) {
        self.visual = entry.cfg.clone();
        self.active_preset_id = Some(entry.id.clone());
        log::info!("Preset activo: {} ({})", entry.name, presets::engine_label(&entry.cfg));
        ctx.request_repaint();
        self.save_config();
    }

    /// Vuelve a escanear la carpeta compartida con Veeet (por si guardaron
    /// presets nuevos con la app abierta).
    fn rescan_presets(&mut self) {
        self.presets_root = crate::config::presets_root_opt(self.presets_root_cfg.as_ref());
        self.presets = presets::scan(&self.presets_root);
        log::info!("Presets recargados: {}", self.presets.len());
    }

    // ——— config ———————————————————————————————————————————————

    pub(crate) fn save_config(&self) {
        let config = Config {
            volume: self.volume,
            theme: self.theme,
            preset: self.active_preset_id.clone(),
            presets_root: self.presets_root_cfg.clone(),
            last_dir: self.last_dir.clone(),
            music_folders: self.music_folders.clone(),
            spotify_client_id: self.spotify_client_id.clone(),
            eq: crate::config::EqCfg {
                enabled: self
                    .eq
                    .as_ref()
                    .is_some_and(|e| e.enabled.load(Ordering::Relaxed)),
                gains: self
                    .eq
                    .as_ref()
                    .map(|e| e.gains().to_vec())
                    .unwrap_or_else(|| vec![0.0; 10]),
            },
            window: crate::config::WindowCfg {
                width: Some(self.window_size[0]),
                height: Some(self.window_size[1]),
                x: self.window_pos.map(|p| p[0]),
                y: self.window_pos.map(|p| p[1]),
            },
        };
        config.save();
    }

    fn update_fps(&mut self) {
        self.fps_frames += 1;
        let elapsed = self.fps_at.elapsed();
        if elapsed >= Duration::from_secs(1) {
            self.fps = self.fps_frames as f32 / elapsed.as_secs_f32();
            self.fps_frames = 0;
            self.fps_at = Instant::now();
        }
    }

    pub(crate) fn fmt_time(secs: f32) -> String {
        let total = secs.max(0.0) as u32;
        format!("{:02}:{:02}", total / 60, total % 60)
    }

    pub(crate) fn track_line(&self) -> (String, String, String) {
        if self.playing_spotify {
            if let Some(item) = &self.spotify_now {
                return (
                    item.title.clone(),
                    Self::fmt_time(item.duration_ms as f32 / 1000.0),
                    format!("{} · Spotify", item.artists),
                );
            }
            return (
                "Spotify".to_string(),
                "--:--".to_string(),
                "cargando…".to_string(),
            );
        }
        self.track
            .as_ref()
            .map(|t| {
                (
                    t.title(),
                    t.duration
                        .map(|d| Self::fmt_time(d.as_secs_f32()))
                        .unwrap_or_else(|| "--:--".to_string()),
                    format!("{} Hz · {} ch", t.rate, t.channels),
                )
            })
            .unwrap_or_else(|| {
                (
                    "Rust'n'Roll".to_string(),
                    "--:--".to_string(),
                    "Ctrl+O para abrir audio".to_string(),
                )
            })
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
        let ctx = ui.ctx().clone();
        let full = ctx.content_rect();

        // La visualización cubre toda la ventana; la UI va encima.
        let painter = ui.painter();
        painter.rect_filled(full, 0.0, egui::Color32::BLACK);
        painter.add(eframe::egui_wgpu::Callback::new_paint_callback(
            full,
            veeet::viz::render::WaveCallback,
        ));

        // En el visor a pantalla completa, la UI se oculta tras 2.5 s sin
        // mover el mouse (como en Veeet).
        let idle_hide =
            self.fullscreen && self.last_input.elapsed() > Duration::from_millis(2500);
        if !idle_hide {
            self.draw_nav(&ctx);
            self.draw_track_info(&ctx);
            self.draw_preset_picker(&ctx);
            self.draw_queue_panel(&ctx);
            self.draw_transport(&ctx);
            self.draw_eq(&ctx);
            match self.view {
                View::NowPlaying => {}
                View::Library => self.draw_library(&ctx),
                View::Playlists => self.draw_playlists(&ctx),
                View::Spotify => self.draw_spotify(&ctx),
            }
        }
    }

    fn on_exit(&mut self) {
        if let Some(device) = &self.spotify_device {
            device.shutdown();
        }
        self.save_config();
    }
}

impl RnrApp {
    fn draw_track_info(&self, ctx: &egui::Context) {
        let (title, dur_txt, rate_txt) = self.track_line();
        egui::Area::new(egui::Id::unique("track-info"))
            .anchor(egui::Align2::LEFT_TOP, [116.0, 10.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(cover) = &self.cover {
                        ui.add(
                            egui::Image::new(cover)
                                .fit_to_exact_size(egui::vec2(56.0, 56.0))
                                .corner_radius(8),
                        );
                    }
                    ui.vertical(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&title)
                                    .family(egui::FontFamily::Name("outfit".into()))
                                    .size(20.0)
                                    .color(egui::Color32::WHITE),
                            )
                            .truncate(),
                        );
                        ui.add(egui::Label::new(
                            egui::RichText::new(format!(
                                "{dur_txt} · {rate_txt} · {:.0} fps",
                                self.fps
                            ))
                            .family(egui::FontFamily::Name("mono".into()))
                            .size(11.0)
                            .color(egui::Color32::GRAY),
                        ));
                    });
                });
            });
    }

    fn draw_preset_picker(&mut self, ctx: &egui::Context) {
        let active = self
            .active_preset_id
            .as_ref()
            .and_then(|id| presets::find(&self.presets, id))
            .map(|e| format!("{} — {}", e.name, presets::engine_label(&e.cfg)))
            .unwrap_or_else(|| "Visor".to_string());

        egui::Area::new(egui::Id::unique("preset-picker"))
            .anchor(egui::Align2::RIGHT_TOP, [-14.0, 10.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(150))
                    .corner_radius(8)
                    .inner_margin(6)
                    .show(ui, |ui| {
                        let btn = ui.add(
                            egui::Button::new(
                                egui::RichText::new(&active).size(12.0),
                            ),
                        );
                        if btn.clicked() {
                            self.preset_menu_open = !self.preset_menu_open;
                        }
                    });
            });

        if !self.preset_menu_open {
            return;
        }

        let presets = self.presets.clone();
        egui::Area::new(egui::Id::unique("preset-menu"))
            .anchor(egui::Align2::RIGHT_TOP, [-14.0, 46.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(225))
                    .corner_radius(10)
                    .inner_margin(8)
                    .show(ui, |ui| {
                        ui.set_width(240.0);
                        egui::ScrollArea::vertical()
                            .max_height(380.0)
                            .show(ui, |ui| {
                                for entry in &presets {
                                    let is_active = self
                                        .active_preset_id
                                        .as_deref()
                                        .is_some_and(|id| id == entry.id);
                                    let label = format!(
                                        "{}  ·  {}  ({})",
                                        entry.name,
                                        presets::engine_label(&entry.cfg),
                                        entry.origin.label(),
                                    );
                                    let mut text =
                                        egui::RichText::new(label).size(12.0);
                                    if is_active {
                                        text = text
                                            .color(egui::Color32::WHITE)
                                            .strong();
                                    }
                                    if ui
                                        .selectable_label(is_active, text)
                                        .clicked()
                                    {
                                        let entry = entry.clone();
                                        self.apply_preset(ctx, entry);
                                        self.preset_menu_open = false;
                                    }
                                }
                            });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Recargar").clicked() {
                                self.rescan_presets();
                            }
                        });
                    });
            });
    }

    fn draw_queue_panel(&mut self, ctx: &egui::Context) {
        if !self.queue_open || self.queue.len() == 0 {
            return;
        }
        let items: Vec<(usize, String, bool)> = self
            .queue
            .items()
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let name = p
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "?".to_string());
                let is_current = self.queue.current_index() == Some(i);
                (i, name, is_current)
            })
            .collect();

        egui::Area::new(egui::Id::unique("queue-panel"))
            .anchor(egui::Align2::RIGHT_TOP, [-14.0, 46.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(215))
                    .corner_radius(10)
                    .inner_margin(8)
                    .show(ui, |ui| {
                        ui.set_width(300.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Cola ({} · {})",
                                    self.queue.len(),
                                    if self.queue.shuffle { "aleatorio" } else { "en orden" }
                                ))
                                .size(12.5)
                                .strong(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Limpiar").clicked() {
                                    self.queue.clear();
                                    self.queue_open = false;
                                }
                            });
                        });
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .max_height(420.0)
                            .show(ui, |ui| {
                                for (i, name, is_current) in &items {
                                    let mut text = egui::RichText::new(name).size(12.0);
                                    if *is_current {
                                        text = text.color(egui::Color32::WHITE).strong();
                                    }
                                    if ui
                                        .selectable_label(*is_current, text)
                                        .clicked()
                                    {
                                        let path = self
                                            .queue
                                            .items()
                                            .get(*i)
                                            .cloned()
                                            .expect("índice válido");
                                        self.queue.play_from(
                                            self.queue.items().to_vec(),
                                            Some(*i),
                                        );
                                        if let Err(err) = self.play_path(ctx, &path) {
                                            log::error!("No se pudo reproducir: {err:#}");
                                        }
                                    }
                                }
                            });
                    });
            });
    }

    fn draw_transport(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("transport"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -14.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(170))
                    .corner_radius(10)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;

                            if ui.button("Abrir…").clicked() {
                                self.open_file(ctx);
                            }

                            let paused = if self.playing_spotify {
                                self.spotify_paused
                            } else {
                                self.engine
                                    .as_ref()
                                    .map_or(true, |e| e.is_paused() || !self.wants_play)
                            };
                            let play_label = if paused { "Play" } else { "Pausa" };
                            if ui
                                .add_sized([64.0, 30.0], egui::Button::new(play_label))
                                .clicked()
                            {
                                self.toggle_play();
                            }

                            if ui.button("◀◀").clicked() {
                                self.skip_prev(ctx);
                            }
                            if ui.button("▶▶").clicked() {
                                self.skip_next(ctx);
                            }

                            let (duration_secs, position_secs) = if self.playing_spotify {
                                (
                                    self.spotify_now
                                        .as_ref()
                                        .map(|t| t.duration_ms as f32 / 1000.0),
                                    self.spotify_last_pos.map(|p| p as f32 / 1000.0),
                                )
                            } else {
                                (
                                    self.track
                                        .as_ref()
                                        .and_then(|t| t.duration)
                                        .map(|d| d.as_secs_f32()),
                                    self.engine
                                        .as_ref()
                                        .map(|e| e.position().as_secs_f32()),
                                )
                            };
                            if let (Some(dur_secs), Some(pos_secs)) =
                                (duration_secs, position_secs)
                            {
                                let mut value = if self.seeking {
                                    self.seek_value.unwrap_or(0.0)
                                } else {
                                    pos_secs.min(dur_secs)
                                };
                                let resp = ui.add_sized(
                                    [360.0, 22.0],
                                    egui::Slider::new(&mut value, 0.0..=dur_secs)
                                        .show_value(false),
                                );
                                if resp.drag_started() {
                                    self.seeking = true;
                                    self.seek_value = Some(value);
                                }
                                if resp.changed() && self.seeking {
                                    self.seek_value = Some(value);
                                }
                                if resp.drag_stopped() {
                                    if self.playing_spotify {
                                        if let Some(device) = &self.spotify_device {
                                            device.seek((value * 1000.0) as u32);
                                        }
                                    } else if let Some(engine) = &self.engine {
                                        let _ = engine.seek(Duration::from_secs_f32(value));
                                    }
                                    self.seeking = false;
                                    self.seek_value = None;
                                }
                                let pos_txt = if self.seeking {
                                    Self::fmt_time(value)
                                } else {
                                    Self::fmt_time(pos_secs)
                                };
                                ui.label(
                                    egui::RichText::new(pos_txt)
                                        .family(egui::FontFamily::Name("mono".into()))
                                        .small()
                                        .color(egui::Color32::GRAY),
                                );
                            }

                            let vol_label = if self.muted { "Vol ×" } else { "Vol" };
                            if ui
                                .add_sized([48.0, 22.0], egui::Button::new(vol_label))
                                .clicked()
                            {
                                self.muted = !self.muted;
                            }
                            if ui
                                .add_sized(
                                    [100.0, 22.0],
                                    egui::Slider::new(&mut self.volume, 0.0..=1.0)
                                        .show_value(false),
                                )
                                .dragged()
                            {
                                self.muted = false;
                            }

                            if ui
                                .button(if self.queue.shuffle { "Aleatorio ✓" } else { "Aleatorio" })
                                .clicked()
                            {
                                self.queue.shuffle = !self.queue.shuffle;
                            }
                            if ui
                                .button(match self.queue.repeat {
                                    crate::queue::Repeat::Off => "Repetir",
                                    crate::queue::Repeat::All => "Repetir ✓",
                                })
                                .clicked()
                            {
                                self.queue.repeat = match self.queue.repeat {
                                    crate::queue::Repeat::Off => crate::queue::Repeat::All,
                                    crate::queue::Repeat::All => crate::queue::Repeat::Off,
                                };
                            }
                            if ui
                                .button(format!("Cola {}", self.queue.len()))
                                .clicked()
                            {
                                self.queue_open = !self.queue_open;
                                if self.queue_open {
                                    self.preset_menu_open = false;
                                    self.eq_open = false;
                                }
                            }
                            let eq_on = self
                                .eq
                                .as_ref()
                                .is_some_and(|e| e.enabled.load(Ordering::Relaxed));
                            let eq_label = if self.eq_open {
                                if eq_on { "EQ ✓" } else { "EQ" }
                            } else {
                                "EQ"
                            };
                            if ui.button(eq_label).clicked() {
                                self.eq_open = !self.eq_open;
                                if self.eq_open {
                                    self.queue_open = false;
                                    self.preset_menu_open = false;
                                }
                            }
                            if ui.button("Visor ▾").clicked() {
                                self.preset_menu_open = !self.preset_menu_open;
                                if self.preset_menu_open {
                                    self.queue_open = false;
                                }
                            }
                            let theme_label = format!("Tema: {}", self.theme.label());
                            if ui.button(theme_label).clicked() {
                                self.theme = self.theme.toggle();
                                apply_theme(ctx, self.theme);
                                self.save_config();
                            }
                        });
                    });
            });
    }

    /// Panel del ecualizador: 10 bandas verticales + presets.
    fn draw_eq(&mut self, ctx: &egui::Context) {
        if !self.eq_open {
            return;
        }
        let Some(eq) = self.eq.clone() else {
            return;
        };
        egui::Area::new(egui::Id::unique("eq-panel"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -104.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(205))
                    .corner_radius(12)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let enabled = eq.enabled.load(Ordering::Relaxed);
                            if ui
                                .button(if enabled { "EQ ✓" } else { "EQ apagado" })
                                .clicked()
                            {
                                let gains = eq.gains();
                                eq.set(!enabled, gains);
                                self.save_config();
                            }
                            ui.separator();
                            for (label, preset) in [
                                ("Plano", "Plano"),
                                ("Bajos", "Bajos"),
                                ("Agudos", "Agudos"),
                                ("Rock", "Rock"),
                                ("Vocal", "Vocal"),
                            ] {
                                if ui.small_button(label).clicked() {
                                    eq.set(true, preset_gains(preset));
                                    self.save_config();
                                }
                            }
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            let mut gains = eq.gains();
                            for (b, label) in EQ_LABELS.iter().enumerate() {
                                ui.vertical(|ui| {
                                    let mut g = gains[b];
                                    let resp = ui.add_sized(
                                        [30.0, 104.0],
                                        egui::Slider::new(&mut g, -EQ_RANGE..=EQ_RANGE)
                                            .vertical()
                                            .show_value(false)
                                            .smart_aim(false),
                                    );
                                    if resp.changed() {
                                        gains[b] = g;
                                        eq.bump(gains);
                                    }
                                    if resp.drag_stopped() {
                                        self.save_config();
                                    }
                                    ui.add(egui::Label::new(
                                        egui::RichText::new(*label)
                                            .family(egui::FontFamily::Name("mono".into()))
                                            .size(10.0)
                                            .color(egui::Color32::GRAY),
                                    ));
                                });
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::BOTTOM),
                                |ui| {
                                    if ui.button("Listo").clicked() {
                                        self.eq_open = false;
                                        self.save_config();
                                    }
                                },
                            );
                        });
                    });
            });
    }
}

/// Fuentes OFL de Veeet (Outfit, Instrument Sans, Geist Mono).
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "outfit".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../../music-player/assets/fonts/Outfit-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "instrument".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../../music-player/assets/fonts/InstrumentSans-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        "geist-mono".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../../music-player/assets/fonts/GeistMono-Regular.ttf"
        ))),
    );
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.insert(0, "instrument".to_owned());
    }
    fonts
        .families
        .insert(egui::FontFamily::Name("outfit".into()), vec!["outfit".to_owned()]);
    fonts
        .families
        .insert(egui::FontFamily::Name("mono".into()), vec!["geist-mono".to_owned()]);
    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context, theme: Theme) {
    match theme {
        Theme::Dark => {
            ctx.set_theme(egui::ThemePreference::Dark);
            ctx.set_visuals(egui::Visuals::dark());
        }
        Theme::Light => {
            ctx.set_theme(egui::ThemePreference::Light);
            ctx.set_visuals(egui::Visuals::light());
        }
    }
}

/// Convierte FullTracks de la Web API a los items de la cola.
fn items_from_tracks<I>(tracks: I) -> Vec<SpotifyItem>
where
    I: Iterator<Item = rspotify::model::FullTrack>,
{
    tracks
        .filter_map(|t| {
            let uri = t.id.as_ref().map(|id| id.uri())?;
            let artists = t
                .artists
                .iter()
                .map(|a| a.name.clone())
                .collect::<Vec<_>>()
                .join(", ");
            let album = t.album.name.clone();
            let art_url = t.album.images.first().map(|i| i.url.clone());
            Some(SpotifyItem {
                uri,
                title: t.name,
                artists,
                album,
                duration_ms: t.duration.num_milliseconds() as u32,
                art_url,
            })
        })
        .collect()
}

/// Descarga binaria simple (portada) con ureq 3.
fn fetch_bytes(url: &str) -> anyhow::Result<Vec<u8>> {
    let mut response = ureq::get(url).call()?;
    Ok(response.body_mut().read_to_vec()?)
}

/// `RNR_PRESET`: clave de un motor de Veeet para arrancar directo en él.
fn preset_from_env() -> Option<veeet::viz::VisualPreset> {
    use veeet::viz::VisualPreset;
    let raw = std::env::var("RNR_PRESET").ok()?;
    let key = raw.trim().to_ascii_lowercase();
    let preset = match key.as_str() {
        "wave" | "wavy" | "wavy_form3" => VisualPreset::WavyForm3,
        "ring" | "wave_ring" => VisualPreset::WaveRing,
        "alchemy" | "alquimia" => VisualPreset::Alchemy,
        "ambience" | "ambiente" => VisualPreset::Ambience,
        "scope" => VisualPreset::Scope,
        "niagara" => VisualPreset::Niagara,
        "windmill" | "molino" => VisualPreset::Windmill,
        "xmarks" => VisualPreset::XMarks,
        "particles" | "particulas" => VisualPreset::Particles,
        "corona" => VisualPreset::Corona,
        "spikes" | "espigas" => VisualPreset::Spikes,
        "sphere" | "esfera" => VisualPreset::Sphere,
        "gravity" | "gravedad" => VisualPreset::Gravity,
        "plenoptic" | "plenoptico" => VisualPreset::Plenoptic,
        "attractor" | "atractor" => VisualPreset::Attractor,
        _ => return None,
    };
    Some(preset)
}
