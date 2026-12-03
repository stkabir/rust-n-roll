//! Estado de la app y reproducción. La interfaz vive en `ui`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use lofty::file::TaggedFileExt;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use veeet::viz::{AnalysisFrame, AnalysisSettings, Analyzer, VisualCfg, VisualPreset};

use crate::config::{Config, Theme};
use crate::engine::{Engine, TrackInfo};
use crate::eq::EQ_RANGE;
use crate::library::{self, ScanEvent};
use crate::presets::{self, PresetEntry};
use crate::queue::Queue;
use crate::smtc::{Smtc, SmtcCommand};
use crate::spotify::{Spotify, Update};
use crate::ui::theme::{self, Palette};

const TICK: Duration = Duration::from_millis(16);

/// Vista activa de la barra de navegación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    NowPlaying,
    Library,
    Playlists,
    Spotify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidePanel {
    Queue,
    Equalizer,
    Scenes,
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
    pub(crate) track: Option<TrackInfo>,
    /// Pista actual, local o de Spotify: (título, artista, álbum).
    pub(crate) now_meta: Option<(String, String, String)>,
    pub(crate) cover: Option<egui::TextureHandle>,
    /// Portada cruda, para la miniatura de SMTC.
    cover_bytes: Option<Vec<u8>>,
    wants_play: bool,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    /// Posición elegida mientras se arrastra la barra de progreso.
    pub(crate) seek_value: Option<f32>,
    pub(crate) spotify: Spotify,
    smtc: Option<(Smtc, mpsc::Receiver<SmtcCommand>)>,
    smtc_time_at: Instant,

    // Interfaz.
    pub(crate) view: View,
    pub(crate) side: Option<SidePanel>,
    pub(crate) notice: Option<(String, Instant)>,
    pub(crate) theme: Theme,
    /// Tema y escena con los que se aplicó el estilo vigente.
    styled: Option<(Theme, VisualPreset)>,
    pub(crate) fullscreen: bool,
    pub(crate) last_input: Instant,
    last_dir: Option<String>,
    window_size: [f32; 2],
    window_pos: Option<[f32; 2]>,

    // Biblioteca y listas.
    pub(crate) music_folders: Vec<String>,
    pub(crate) library: Option<library::Library>,
    scan_rx: Option<mpsc::Receiver<ScanEvent>>,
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
    pub(crate) confirm_delete: Option<(String, PathBuf)>,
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
            queue: Queue::new(),
            track: None,
            now_meta: None,
            cover: None,
            cover_bytes: None,
            wants_play: false,
            volume: config.volume.clamp(0.0, 1.0),
            muted: false,
            seek_value: None,
            spotify: Spotify::new(config.spotify_client_id),
            smtc,
            smtc_time_at: Instant::now(),
            view: View::NowPlaying,
            side: None,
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
            music_folders: config.music_folders,
            library,
            scan_rx: None,
            scan_progress: None,
            library_dirty: true,
            track_cache: Vec::new(),
            album_cache: Vec::new(),
            search: String::new(),
            album_filter: None,
            lib_mode_albums: true,
            cover_cache: HashMap::new(),
            playlists_dirty: true,
            playlist_list: Vec::new(),
            confirm_delete: None,
        };
        if !app.music_folders.is_empty() {
            app.start_scan();
        }
        app
    }

    /// Muestra un aviso breve en la interfaz.
    pub(crate) fn notify(&mut self, text: String) {
        log::info!("{text}");
        self.notice = Some((text, Instant::now()));
    }

    fn tick(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
        let now = Instant::now();

        // Cualquier entrada de input retrasa el auto-ocultado del visor.
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_input = now;
        }

        if self.styled != Some((self.theme, self.visual.preset)) {
            self.styled = Some((self.theme, self.visual.preset));
            theme::apply(ctx, self.theme, &Palette::new(self.theme, self.visual.preset));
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

        // Auto-avance: la pista local terminó por sí sola (Spotify avisa con
        // sus propios eventos).
        if !self.spotify.playing
            && self.is_playing()
            && self.engine.as_ref().is_some_and(|e| e.ended())
        {
            match self.queue.next(true) {
                Some(path) => self.play_path(ctx, &path),
                None => self.finish(),
            }
        }

        self.poll_scan_events();
        self.poll_spotify(ctx);
        self.poll_smtc(ctx);

        // Estado y posición hacia SMTC, con un ritmo moderado.
        if let Some((smtc, _)) = &self.smtc
            && self.now_meta.is_some()
            && self.smtc_time_at.elapsed() >= Duration::from_millis(400)
        {
            self.smtc_time_at = now;
            smtc.update_status(
                self.is_playing(),
                Duration::from_secs_f32(self.duration_secs().unwrap_or(0.0)),
                Duration::from_secs_f32(self.position_secs()),
            );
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

    // ——— Spotify ——————————————————————————————————————————————

    fn poll_spotify(&mut self, ctx: &egui::Context) {
        for update in self.spotify.poll() {
            match update {
                Update::Advance => {
                    let len = self.spotify.queue.len();
                    match self.queue.next_index(Some(self.spotify.index), len, true) {
                        Some(i) => self.play_spotify(i, false),
                        None => {
                            self.spotify.playing = false;
                            self.finish();
                        }
                    }
                }
                Update::Cover(bytes) => {
                    self.cover = texture(ctx, "cover", &bytes);
                    self.cover_bytes = Some(bytes);
                    self.publish_track();
                }
                Update::Stopped => {
                    if let Some(engine) = &self.engine {
                        engine.stop();
                    }
                    self.finish();
                }
                Update::Notice(text) => self.notify(text),
            }
        }
    }

    /// Reproduce la canción `i` de la cola de Spotify. `flush` corta lo que
    /// suena; sin él, la anterior termina completa.
    pub(crate) fn play_spotify(&mut self, i: usize, flush: bool) {
        let Some(engine) = &self.engine else {
            self.notify("No hay dispositivo de audio.".into());
            return;
        };
        let Some(ring) = self.spotify.play(i, flush) else {
            return;
        };
        if flush {
            engine.play_spotify(ring);
        }
        self.track = None;
        self.cover = None;
        self.cover_bytes = None;
        self.now_meta = self
            .spotify
            .now()
            .map(|t| (t.title.clone(), t.artists.clone(), t.album.clone()));
        self.started();
    }

    // ——— Controles del sistema y del teclado ——————————————————————

    fn poll_smtc(&mut self, ctx: &egui::Context) {
        let commands: Vec<SmtcCommand> = self
            .smtc
            .as_ref()
            .map(|(_, rx)| rx.try_iter().collect())
            .unwrap_or_default();
        for command in commands {
            match command {
                SmtcCommand::Play if !self.is_playing() => self.toggle_play(ctx),
                SmtcCommand::Pause if self.is_playing() => self.toggle_play(ctx),
                SmtcCommand::Play | SmtcCommand::Pause => {}
                SmtcCommand::Next => self.skip_next(ctx),
                SmtcCommand::Previous => self.skip_prev(ctx),
            }
        }
    }

    /// Publica en SMTC la pista actual.
    fn publish_track(&self) {
        if let (Some((smtc, _)), Some((title, artist, album))) = (&self.smtc, &self.now_meta) {
            let duration = self.duration_secs().map(Duration::from_secs_f32);
            smtc.update_track(title, artist, album, self.cover_bytes.as_deref(), duration);
        }
    }

    pub(crate) fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        // F11 y Esc aplican siempre.
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            self.set_fullscreen(ctx, !self.fullscreen);
        }
        if self.fullscreen && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.set_fullscreen(ctx, false);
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
            self.toggle_play(ctx);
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
                    self.apply_preset(entry);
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
            self.play_list(ctx, self.queue.items().to_vec(), start);
        }
    }

    // ——— Reproducción ————————————————————————————————————————————

    /// Reemplaza la cola y reproduce desde `start`.
    pub(crate) fn play_list(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>, start: usize) {
        self.queue.play_from(paths, Some(start));
        if let Some(path) = self.queue.current().cloned() {
            self.play_path(ctx, &path);
        }
    }

    fn play_path(&mut self, ctx: &egui::Context, path: &Path) {
        let result = match &self.engine {
            Some(engine) => engine.play_file(path),
            None => Err(anyhow::anyhow!("no hay dispositivo de audio")),
        };
        match result {
            Ok(info) => {
                self.spotify.stop();
                self.track = Some(info);
                self.cover_bytes = embedded_cover(path);
                self.cover = self.cover_bytes.as_ref().and_then(|b| texture(ctx, "cover", b));
                self.now_meta = Some(self.lookup_meta(path));
                self.started();
            }
            Err(err) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.notify(format!("No se pudo reproducir {name}: {err:#}"));
                if self.engine.as_ref().is_none_or(|e| e.ended()) {
                    self.wants_play = false;
                }
            }
        }
    }

    /// Arrancó una pista nueva.
    fn started(&mut self) {
        self.wants_play = true;
        self.seek_value = None;
        self.publish_track();
    }

    /// Se terminó la música.
    fn finish(&mut self) {
        self.wants_play = false;
        self.track = None;
        self.now_meta = None;
        self.cover = None;
        self.cover_bytes = None;
        if let Some((smtc, _)) = &self.smtc {
            smtc.clear();
        }
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.wants_play && self.engine.as_ref().is_some_and(|e| !e.is_paused())
    }

    pub(crate) fn duration_secs(&self) -> Option<f32> {
        match self.spotify.now() {
            Some(item) => Some(item.duration_ms as f32 / 1000.0),
            None => self.track.as_ref()?.duration.map(|d| d.as_secs_f32()),
        }
    }

    pub(crate) fn position_secs(&self) -> f32 {
        if self.spotify.playing {
            return self.spotify.position_ms as f32 / 1000.0;
        }
        self.engine.as_ref().map_or(0.0, |e| e.position().as_secs_f32())
    }

    pub(crate) fn seek(&mut self, secs: f32) {
        if self.spotify.playing {
            self.spotify.seek((secs * 1000.0) as u32);
        } else if let Some(engine) = &self.engine
            && let Err(err) = engine.seek(Duration::from_secs_f32(secs))
        {
            log::warn!("No se pudo adelantar: {err}");
        }
    }

    /// Pausar rodio también frena a Spotify: su anillo deja de vaciarse.
    pub(crate) fn toggle_play(&mut self, ctx: &egui::Context) {
        if !self.wants_play {
            // Nada en curso: retomar la última cola.
            if let Some(path) = self.queue.current().cloned() {
                self.play_path(ctx, &path);
            } else {
                self.play_spotify(self.spotify.index, true);
            }
        } else if let Some(engine) = &self.engine {
            if engine.is_paused() {
                engine.play();
            } else {
                engine.pause();
            }
        }
    }

    pub(crate) fn skip_next(&mut self, ctx: &egui::Context) {
        if self.spotify.playing {
            let len = self.spotify.queue.len();
            if let Some(i) = self.queue.next_index(Some(self.spotify.index), len, false) {
                self.play_spotify(i, true);
            }
        } else if let Some(path) = self.queue.next(false) {
            self.play_path(ctx, &path);
        }
    }

    pub(crate) fn skip_prev(&mut self, ctx: &egui::Context) {
        if self.spotify.playing {
            self.play_spotify(self.spotify.index.saturating_sub(1), true);
        } else if let Some(path) = self.queue.prev() {
            self.play_path(ctx, &path);
        }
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
        self.play_list(ctx, paths, 0);
    }

    // ——— Biblioteca ———————————————————————————————————————————————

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

    pub(crate) fn add_music_folder(&mut self) {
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

    pub(crate) fn save_config(&self) {
        let config = Config {
            volume: self.volume,
            theme: self.theme,
            preset: self.active_preset_id.clone(),
            presets_root: self.presets_root_cfg.clone(),
            last_dir: self.last_dir.clone(),
            music_folders: self.music_folders.clone(),
            spotify_client_id: self.spotify.client_id.clone(),
            eq: self
                .engine
                .as_ref()
                .map(|engine| {
                    let eq = engine.eq();
                    crate::config::EqCfg {
                        enabled: eq.enabled.load(Ordering::Relaxed),
                        gains: eq.gains().to_vec(),
                    }
                })
                .unwrap_or_default(),
            window: crate::config::WindowCfg {
                width: Some(self.window_size[0]),
                height: Some(self.window_size[1]),
                x: self.window_pos.map(|p| p[0]),
                y: self.window_pos.map(|p| p[1]),
            },
        };
        config.save();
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
        self.save_config();
    }
}

/// Portada embebida en las etiquetas del archivo.
fn embedded_cover(path: &Path) -> Option<Vec<u8>> {
    let tagged = lofty::read_from_path(path).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    Some(tag.pictures().first()?.data().to_vec())
}

/// Textura de egui a partir de una imagen JPEG o PNG.
pub(crate) fn texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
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
