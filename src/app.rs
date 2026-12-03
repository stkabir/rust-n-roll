//! Estado de la app y reproducción. La interfaz vive en `ui`.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use veeet::viz::{AnalysisFrame, AnalysisSettings, Analyzer, VisualCfg, VisualPreset};

use crate::art::{self, ArtCache};
use crate::config::{Config, Theme};
use crate::engine::Engine;
use crate::eq::EQ_RANGE;
use crate::library::{self, ScanEvent};
use crate::playlist;
use crate::presets::{self, PresetEntry};
use crate::queue::{Queue, Snapshot};
use crate::smtc::{Smtc, SmtcCommand};
use crate::song::{self, fold, Album, Song};
use crate::spotify::{Spotify, Update};
use crate::ui::theme::{self, Palette};

const TICK: Duration = Duration::from_millis(16);
/// Espera tras la última tecla antes de buscar en el catálogo.
const SEARCH_DELAY: Duration = Duration::from_millis(350);
/// Lo que falta por sonar cuando Spotify avisa que terminó una canción.
const SPOTIFY_TAIL: Duration = Duration::from_millis(350);

/// Página del panel. El visor se ve siempre, al lado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Panel {
    Library,
    Queue,
    Equalizer,
    Scenes,
    Sources,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Songs,
    Albums,
    Playlists,
}

#[derive(Clone, Debug)]
pub(crate) enum PlaylistSource {
    Liked,
    Spotify(String),
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub(crate) struct Playlist {
    pub name: String,
    pub art: Option<String>,
    pub source: PlaylistSource,
}

/// Álbum o lista abierta en la biblioteca.
pub(crate) struct Opened {
    pub title: String,
    pub detail: String,
    /// URI de la playlist que se está cargando.
    pub uri: Option<String>,
    /// `None` mientras carga.
    pub songs: Option<Vec<Song>>,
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

pub struct RnrApp {
    pub(crate) engine: Option<Engine>,
    analyzer: Analyzer,
    analysis: AnalysisFrame,
    pub(crate) visual: VisualCfg,
    pub(crate) active_preset_id: Option<String>,
    pub(crate) presets: Vec<PresetEntry>,
    presets_root_cfg: Option<String>,
    scene_time: f32,
    /// Tamaño del área donde se pinta el visor.
    pub(crate) scene_size: egui::Vec2,

    // Reproducción.
    pub(crate) queue: Queue,
    pub(crate) spotify: Spotify,
    /// Duración leída del archivo que suena.
    file_duration: Option<Duration>,
    wants_play: bool,
    /// Arranque pendiente, mientras termina de sonar la canción anterior.
    play_at: Option<Instant>,
    pub(crate) started_at: Option<Instant>,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    /// Posición elegida mientras se arrastra la barra de progreso.
    pub(crate) seek_value: Option<f32>,
    smtc: Option<(Smtc, mpsc::Receiver<SmtcCommand>)>,
    smtc_time_at: Instant,
    /// Portada original de la canción actual, para SMTC.
    cover_tx: mpsc::Sender<(String, Vec<u8>)>,
    cover_rx: mpsc::Receiver<(String, Vec<u8>)>,

    // Biblioteca.
    pub(crate) music_folders: Vec<String>,
    library: Option<library::Library>,
    scan_rx: Option<mpsc::Receiver<ScanEvent>>,
    pub(crate) scan_progress: Option<(usize, usize)>,
    pub(crate) library_dirty: bool,
    pub(crate) songs: Vec<Song>,
    pub(crate) albums: Vec<Album>,
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) search: String,
    /// Resultados: primero la biblioteca; desde `found_split`, el catálogo.
    pub(crate) found: Vec<Song>,
    pub(crate) found_split: usize,
    search_at: Option<Instant>,

    // Interfaz.
    pub(crate) art: ArtCache,
    pub(crate) logo: egui::TextureHandle,
    hwnd: Option<isize>,
    pub(crate) panel: Panel,
    pub(crate) panel_open: bool,
    pub(crate) tab: Tab,
    pub(crate) opened: Option<Opened>,
    pub(crate) focus_search: bool,
    pub(crate) list_name: String,
    pub(crate) notice: Option<Notice>,
    pub(crate) theme: Theme,
    /// Tema con el que se aplicó el estilo vigente.
    styled: Option<Theme>,
    pub(crate) fullscreen: bool,
    pub(crate) last_input: Instant,
    last_dir: Option<String>,
    window_size: [f32; 2],
    window_pos: Option<[f32; 2]>,
}

impl RnrApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: Config) -> Self {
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
        }

        let presets = presets::scan(&config.presets_root());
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
        let (cover_tx, cover_rx) = mpsc::channel();

        let mut app = Self {
            analyzer: Analyzer::new(engine.as_ref().map_or(48_000, |e| e.output_rate())),
            engine,
            analysis: AnalysisFrame::default(),
            visual,
            active_preset_id,
            presets,
            presets_root_cfg: config.presets_root,
            scene_time: 0.0,
            scene_size: egui::Vec2::ZERO,
            queue: Queue::new(session, config.session_index),
            spotify: Spotify::new(config.spotify_client_id),
            file_duration: None,
            wants_play: false,
            play_at: None,
            started_at: None,
            volume: config.volume.clamp(0.0, 1.0),
            muted: false,
            seek_value: None,
            smtc,
            smtc_time_at: Instant::now(),
            cover_tx,
            cover_rx,
            music_folders: config.music_folders,
            library,
            scan_rx: None,
            scan_progress: None,
            library_dirty: true,
            songs: Vec::new(),
            albums: Vec::new(),
            playlists: Vec::new(),
            search: String::new(),
            found: Vec::new(),
            found_split: 0,
            search_at: None,
            art: ArtCache::new(),
            logo: load_logo(&cc.egui_ctx),
            hwnd,
            panel: Panel::Library,
            panel_open: true,
            tab: Tab::Songs,
            opened: None,
            focus_search: false,
            list_name: String::new(),
            notice: None,
            theme: config.theme,
            styled: None,
            fullscreen: false,
            last_input: Instant::now(),
            last_dir: config.last_dir,
            window_size: [
                config.window.width.unwrap_or(1024.0),
                config.window.height.unwrap_or(640.0),
            ],
            window_pos: config.window.x.zip(config.window.y).map(|(x, y)| [x, y]),
        };
        if !app.music_folders.is_empty() {
            app.start_scan();
        }
        app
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
            Undo::Queue(snapshot) => self.queue.restore(snapshot),
            Undo::Playlist(path, bytes) => {
                if let Err(err) = std::fs::write(path, bytes) {
                    self.notify(format!("No se pudo recuperar la lista: {err}"));
                }
                self.library_dirty = true;
            }
        }
    }

    fn tick(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
        let now = Instant::now();

        // Cualquier entrada de input retrasa el auto-ocultado de los controles.
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_input = now;
        }

        if self.styled != Some(self.theme) {
            self.styled = Some(self.theme);
            let palette = Palette::new(self.theme);
            theme::apply(ctx, self.theme, &palette);
            if let Some(hwnd) = self.hwnd {
                theme::paint_caption(hwnd, &palette);
            }
        }

        // Geometría de la ventana, para recordar posición y tamaño.
        if !self.fullscreen
            && let Some(window) = frame.winit_window()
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
            engine.set_volume(if self.muted { 0.0 } else { self.volume });
        }

        // El archivo terminó por sí solo (Spotify avisa con sus eventos).
        if !self.spotify.is_active()
            && self.is_playing()
            && self.engine.as_ref().is_some_and(|e| e.ended())
        {
            self.advance();
        }
        if self.play_at.is_some_and(|at| now >= at) {
            self.play_current(false);
        }

        self.poll_scan();
        self.poll_spotify();
        self.poll_smtc();
        self.art.poll(ctx);
        if self.library_dirty {
            self.rebuild_library();
        }
        if self.search_at.is_some_and(|at| now >= at) {
            self.search_at = None;
            self.spotify.search(self.search.trim().to_owned());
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
        let size_px = self.scene_size * ppp;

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
                size_px.x,
                size_px.y,
                self.scene_time,
                ppp,
                1.0,
            );
        }

        self.handle_keys(ctx);
        self.handle_drops(ctx);
        ctx.request_repaint_after(TICK);
    }

    // ——— Reproducción ————————————————————————————————————————————

    /// Reemplaza la cola y reproduce desde `start`.
    pub(crate) fn play_list(&mut self, songs: Vec<Song>, start: usize) {
        self.queue.play_from(songs, start);
        self.play_current(false);
    }

    /// Reproduce la canción actual de la cola, sea archivo o de Spotify.
    /// `gapless` deja terminar la anterior, si ambas son de Spotify.
    pub(crate) fn play_current(&mut self, gapless: bool) {
        self.play_at = None;
        let Some(song) = self.queue.current().cloned() else {
            return;
        };
        let Some(engine) = &self.engine else {
            self.notify("No hay dispositivo de audio.".into());
            return;
        };
        if song.is_spotify() {
            let flush = !(gapless && self.spotify.is_active());
            let Some(ring) = self.spotify.load(&song.id, flush) else {
                self.notify("No se pudo conectar con Spotify.".into());
                return;
            };
            if flush {
                engine.play_spotify(ring);
            }
            self.file_duration = None;
        } else {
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
                    return;
                }
            }
        }
        self.wants_play = true;
        self.seek_value = None;
        self.started_at = Some(Instant::now());
        self.publish_song(None);
        self.save_session();

        if let Some(key) = song.art {
            let tx = self.cover_tx.clone();
            std::thread::spawn(move || {
                if let Some(bytes) = art::load(&key) {
                    let _ = tx.send((song.id, bytes));
                }
            });
        }
    }

    /// La canción terminó: seguir con la que toque.
    fn advance(&mut self) {
        let was_spotify = self.spotify.is_active();
        match self.queue.next(true).map(Song::is_spotify) {
            // Los últimos milisegundos de Spotify siguen sonando.
            Some(false) if was_spotify => self.play_at = Some(Instant::now() + SPOTIFY_TAIL),
            Some(_) => self.play_current(true),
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

    pub(crate) fn is_playing(&self) -> bool {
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
        if self.spotify.is_active() {
            self.spotify.seek((secs * 1000.0) as u32);
        } else if let Some(engine) = &self.engine
            && let Err(err) = engine.seek(Duration::from_secs_f32(secs))
        {
            log::warn!("No se pudo adelantar: {err}");
        }
    }

    /// Pausar rodio también frena a Spotify: su anillo deja de vaciarse.
    pub(crate) fn toggle_play(&mut self) {
        if !self.wants_play {
            self.play_current(false);
        } else if let Some(engine) = &self.engine {
            if engine.is_paused() {
                engine.play();
            } else {
                engine.pause();
            }
        }
    }

    pub(crate) fn skip_next(&mut self) {
        if self.queue.next(false).is_some() {
            self.play_current(false);
        }
    }

    /// Vuelve al inicio de la canción; si va empezando, pasa a la anterior.
    pub(crate) fn skip_prev(&mut self) {
        if self.position_secs() > 3.0 {
            self.seek(0.0);
        } else {
            self.queue.prev();
            self.play_current(false);
        }
    }

    fn poll_spotify(&mut self) {
        for update in self.spotify.poll() {
            match update {
                Update::Library => self.library_dirty = true,
                Update::Playlist(uri, songs) => {
                    let Some(opened) = self.opened.as_mut().filter(|o| o.uri == Some(uri)) else {
                        continue;
                    };
                    match songs {
                        Ok(songs) => {
                            opened.detail = song_count(songs.len());
                            opened.songs = Some(songs);
                        }
                        Err(err) => {
                            let text = format!("No se pudo abrir \"{}\": {err}", opened.title);
                            self.opened = None;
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
                Update::Ended => self.advance(),
                Update::Unavailable(give_up) => {
                    let title = self.queue.current().map_or("", |s| &s.title).to_owned();
                    if give_up {
                        self.finish();
                        self.notify(
                            "Spotify no entregó las últimas canciones. Revisa tu conexión y que \
                             la cuenta sea Premium."
                                .into(),
                        );
                    } else {
                        self.notify(format!("\"{title}\" no está disponible en Spotify."));
                        self.advance();
                    }
                }
                Update::Disconnected(msg) => {
                    if let Some(engine) = &self.engine {
                        engine.stop();
                    }
                    self.finish();
                    self.notify(format!("Spotify se desconectó: {msg}"));
                }
                Update::Notice(text) => self.notify(text),
            }
        }
    }

    // ——— Controles del sistema y del teclado ——————————————————————

    fn poll_smtc(&mut self) {
        if let Ok((id, bytes)) = self.cover_rx.try_recv()
            && self.queue.current().is_some_and(|s| s.id == id)
        {
            self.publish_song(Some(&bytes));
        }
        let commands: Vec<SmtcCommand> = self
            .smtc
            .as_ref()
            .map(|(_, rx)| rx.try_iter().collect())
            .unwrap_or_default();
        for command in commands {
            match command {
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
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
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
            self.panel = Panel::Library;
            self.panel_open = true;
            self.focus_search = true;
        }
        if ctrl(Key::O) {
            self.open_file();
        }

        // Mientras se escribe, los atajos de letras se desactivan.
        if ctx.egui_wants_keyboard_input() {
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
                if let Some(entry) = presets::parse_file(&path, presets::Origin::Market) {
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
        } else {
            self.play_list(songs, 0);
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
        self.songs = song::merge(local.into_iter().chain(self.spotify.liked.iter().cloned()));
        self.albums = song::albums(&self.songs);

        let remote = self.spotify.playlists.iter().map(|p| Playlist {
            name: p.name.clone(),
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
                art: None,
                source: PlaylistSource::File(path),
            });
        self.playlists = remote.chain(files).collect();
        self.playlists.sort_by_cached_key(|p| fold(&p.name));
        if let Some(song) = self.spotify.liked.first() {
            let liked = Playlist {
                name: "Canciones que me gustan".into(),
                art: song.art.clone(),
                source: PlaylistSource::Liked,
            };
            self.playlists.insert(0, liked);
        }
        self.filter_library();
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

    /// Cambió el texto del buscador.
    pub(crate) fn search_changed(&mut self) {
        self.opened = None;
        self.found.clear();
        self.found_split = 0;
        self.filter_library();
        let long_enough = self.search.trim().chars().count() >= 2;
        self.search_at = long_enough.then(|| Instant::now() + SEARCH_DELAY);
    }

    pub(crate) fn open_album(&mut self, album: &Album) {
        self.tab = Tab::Albums;
        self.search.clear();
        self.opened = Some(Opened {
            title: album.title.clone(),
            detail: format!("{}, {}", album.artist, song_count(album.songs.len())),
            uri: None,
            songs: Some(album.songs.clone()),
        });
    }

    /// Abre el álbum de una canción, si está en la biblioteca.
    pub(crate) fn open_album_of(&mut self, song: &Song) {
        let has_song = |a: &&Album| a.songs.iter().any(|s| s.id == song.id);
        if let Some(album) = self.albums.iter().find(has_song).cloned() {
            self.panel = Panel::Library;
            self.open_album(&album);
        } else {
            self.notify(format!("\"{}\" no está en tus álbumes.", song.album));
        }
    }

    pub(crate) fn open_playlist(&mut self, playlist: &Playlist) {
        let (uri, songs) = match &playlist.source {
            PlaylistSource::Liked => (None, Some(self.spotify.liked.clone())),
            PlaylistSource::Spotify(uri) => {
                self.spotify.load_playlist(uri.clone());
                (Some(uri.clone()), None)
            }
            PlaylistSource::File(path) => match playlist::load(path) {
                Ok(songs) => (None, Some(songs)),
                Err(err) => {
                    self.notify(format!("No se pudo abrir \"{}\": {err}", playlist.name));
                    return;
                }
            },
        };
        self.opened = Some(Opened {
            title: playlist.name.clone(),
            detail: songs.as_ref().map(|s| song_count(s.len())).unwrap_or_default(),
            uri,
            songs,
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
        self.library_dirty = true;
    }

    /// Guarda la cola como lista con el nombre escrito en el panel.
    pub(crate) fn save_queue(&mut self) {
        let name: String = self
            .list_name
            .trim()
            .chars()
            .map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c })
            .collect();
        if name.is_empty() {
            return;
        }
        let path = playlists_dir().join(format!("{name}.m3u8"));
        if path.exists() {
            self.notify(format!("Ya tienes una lista llamada \"{name}\"."));
            return;
        }
        let _ = std::fs::create_dir_all(playlists_dir());
        match playlist::save(&path, self.queue.items()) {
            Ok(()) => {
                self.notify(format!("Se guardó la lista \"{name}\"."));
                self.list_name.clear();
                self.library_dirty = true;
            }
            Err(err) => self.notify(format!("No se pudo guardar la lista: {err}")),
        }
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
            Ok(()) => self.library_dirty = true,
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
        self.play_list(songs, 0);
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
        }
        self.start_scan();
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
        self.save_config();
    }

    /// Vuelve a leer la carpeta compartida con Veeet.
    pub(crate) fn rescan_presets(&mut self) {
        let root = crate::config::presets_root_opt(self.presets_root_cfg.as_ref());
        self.presets = presets::scan(&root);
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
            theme: self.theme,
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
        self.spotify.shutdown();
        self.save_session();
    }
}

fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let bytes = include_bytes!("../assets/logo/app-icon-64.png");
    let image = image::load_from_memory(bytes).expect("logo incluido en el binario").to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
}

fn session_path() -> PathBuf {
    Config::dir().join("session.m3u8")
}

fn playlists_dir() -> PathBuf {
    Config::dir().join("playlists")
}

fn is_playlist(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8"))
}

pub(crate) fn song_count(count: usize) -> String {
    match count {
        1 => "1 canción".into(),
        n => format!("{n} canciones"),
    }
}

/// `RNR_PRESET`: clave de un motor de Veeet para arrancar directo en él.
fn preset_from_env() -> Option<VisualPreset> {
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
