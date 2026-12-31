//! Ajustes: fuentes de música, reproducción, apariencia y créditos.

use eframe::egui::{self, vec2, Align, Color32, Layout, Rect, Sense, Ui, UiBuilder};

use super::theme::{body, display, Palette};
use super::{form, quick};
use super::widgets::{chip, describe, icon_button, paint_icon, text_in, Icon};
use crate::themes::Mode;
use super::transport::{BarTool, Strip};
use crate::app::{Page, RnrApp, Tab};
use crate::config::{BarStyle, CoverStyle};
use crate::scene_shuffle;
use crate::system;
use crate::update::{Status, RELEASES_URL, SELF_UPDATES};
use crate::text;
use veeet::viz::SceneGroup;

const AUTHOR: &str = "Stay True";
const URL: &str = "https://staytruemx.com";
const VEEET_URL: &str = "https://veeet.staytruemx.com";

impl RnrApp {
    pub(crate) fn open_settings(&mut self) {
        self.page = Page::Settings;
        self.show_page();
    }

    pub(super) fn draw_settings(&mut self, ui: &mut Ui, p: &Palette) {
        self.page_title(ui, text::SETTINGS, p);
        let wide = ui.available_width() >= 760.0;
        if wide {
            // Secciones a la izquierda y su contenido a la derecha.
            let full = ui.available_rect_before_wrap();
            let (nav, content) = full.split_left_right_at_x(full.left() + NAV_WIDTH);
            let mut nav_ui = ui.new_child(UiBuilder::new().max_rect(nav));
            // Con poca altura, la lista de secciones también se desplaza.
            egui::ScrollArea::vertical().id_salt("settings-nav").auto_shrink(false).show(&mut nav_ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for tab in SettingsTab::ALL {
                    if nav_item(ui, tab.label(), self.settings_tab == tab, p) {
                        self.settings_tab = tab;
                    }
                }
            });
            let mut content_ui =
                ui.new_child(UiBuilder::new().max_rect(content.with_min_x(content.left() + 16.0)));
            self.draw_settings_tab(&mut content_ui, p);
            // Ocupa el espacio sin tapar los desplazamientos de las dos partes.
            ui.advance_cursor_after_rect(full);
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for tab in SettingsTab::ALL {
                    if chip(ui, tab.label(), self.settings_tab == tab, p) {
                        self.settings_tab = tab;
                    }
                }
            });
            ui.add_space(8.0);
            self.draw_settings_tab(ui, p);
        }
    }

    /// Las tarjetas de la sección elegida; en dos columnas si hay espacio.
    fn draw_settings_tab(&mut self, ui: &mut Ui, p: &Palette) {
        let tab = self.settings_tab;
        egui::ScrollArea::vertical().id_salt(("settings", tab)).auto_shrink(false).show(ui, |ui| {
            let two = ui.available_width() >= 900.0;
            match tab {
                SettingsTab::Music => {
                    pair(ui, two, |ui, column| match column {
                        0 => card(ui, "Carpetas de música", p, |ui| self.draw_folders(ui, p)),
                        _ => card(ui, "Reproducción", p, |ui| self.draw_playback_settings(ui, p)),
                    });
                }
                SettingsTab::Spotify => {
                    let offline = self.spotify.is_offline();
                    pair(ui, two && !offline, |ui, column| match column {
                        0 => card(ui, "Cuenta", p, |ui| self.draw_spotify_account(ui, p)),
                        _ if !offline => card(ui, "Calidad y caché", p, |ui| self.draw_spotify_cache(ui, p)),
                        _ => {}
                    });
                }
                // Solo lo de las escenas; el título y la carátula van en Apariencia.
                SettingsTab::Scenes => {
                    pair(ui, two, |ui, column| match column {
                        0 => card(ui, "Carpeta de escenas", p, |ui| self.draw_scenes_settings(ui, p)),
                        _ => card(ui, "Escenas aleatorias", p, |ui| self.draw_shuffle_settings(ui, p)),
                    });
                }
                SettingsTab::Appearance => {
                    pair(ui, two, |ui, column| match column {
                        0 => card(ui, "Tema", p, |ui| self.draw_theme_settings(ui, p)),
                        _ => card(ui, "Barra y cola", p, |ui| self.draw_bar_settings(ui, p)),
                    });
                    card(ui, "Título y carátula", p, |ui| self.draw_title_settings(ui, p));
                    pair(ui, two, |ui, column| match column {
                        0 => card(ui, "Botones de la barra", p, |ui| self.draw_tool_settings(ui, Strip::Bar, p)),
                        _ => card(ui, "Botones del visor", p, |ui| self.draw_tool_settings(ui, Strip::Scene, p)),
                    });
                    card(ui, "Pestañas de la biblioteca", p, |ui| self.draw_tab_settings(ui, p));
                }
                SettingsTab::System => {
                    pair(ui, two, |ui, column| match column {
                        0 => card(ui, system::NAME, p, |ui| self.draw_system_settings(ui, p)),
                        _ => card(ui, "Actualizaciones", p, |ui| self.draw_updates(ui, p)),
                    });
                }
                SettingsTab::About => card(ui, text::APP_NAME, p, |ui| self.draw_about(ui, p)),
            }
            ui.add_space(16.0);
        });
    }

    fn draw_spotify_account(&mut self, ui: &mut Ui, p: &Palette) {
        let mut offline = self.spotify.is_offline();
        let hint = "Solo suena tu música de este equipo. Las canciones de Spotify, aun las de la \
                    caché, necesitan red para pedir su clave.";
        if form::switch_row(ui, "Modo sin conexión", hint, &mut offline, p) {
            self.set_offline_by_user(offline);
        }
        if !self.spotify.is_offline() {
            form::rule(ui, p);
            ui.add_space(10.0);
            self.draw_spotify(ui, p);
            ui.add_space(10.0);
        }
    }

    fn draw_playback_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let mut fade = self.prefs.crossfade;
        let hint = "Funde el final de un archivo con el inicio del siguiente.";
        if form::choice_row(ui, "Mezcla entre canciones", hint, &quick::CROSSFADES, &mut fade, p) {
            self.set_crossfade(fade);
        }
        form::rule(ui, p);
        let (eq, _) = self.eq_name();
        if form::button_row(ui, text::EQUALIZER, &eq, "Abrir", p) {
            self.page = Page::Equalizer;
        }
    }

    fn draw_title_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let prefs = &mut self.prefs;
        let hint = "Si no, se esconde junto con los controles.";
        let mut changed = form::switch_row(ui, "Título siempre visible", hint, &mut prefs.keep_title, p);
        form::rule(ui, p);
        changed |= form::choice_row(ui, "Carátula en el visor", "", &quick::COVERS, &mut prefs.scene_cover, p);
        if prefs.scene_cover != CoverStyle::None && prefs.bar_style == BarStyle::Glass {
            form::rule(ui, p);
            let hint = "Con la página a la vista, cabe en la barra.";
            changed |= form::choice_row(ui, "Tamaño con el visor ampliado", hint, &quick::SIZES, &mut prefs.glass_cover, p);
        }
        if prefs.scene_cover != CoverStyle::None {
            form::rule(ui, p);
            let hint = "Si no, aparece con los controles al pasar el mouse por abajo.";
            changed |= form::switch_row(ui, "Siempre visible al ampliar", hint, &mut prefs.cover_always, p);
        }
        form::rule(ui, p);
        changed |= form::choice_row(ui, "Carátula en la cola", "", &quick::COVERS, &mut prefs.queue_cover, p);
        form::rule(ui, p);
        changed |= form::switch_row(ui, "Carátula grande en la cola", "", &mut prefs.cover_queue, p);
        if changed {
            self.save_config();
        }
    }

    fn draw_tab_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let shown = Tab::ALL.iter().filter(|tab| !self.prefs.hidden_tabs.iter().any(|key| key == tab.key())).count();
        for (index, tab) in Tab::ALL.into_iter().enumerate() {
            if index > 0 {
                form::rule(ui, p);
            }
            let mut visible = !self.prefs.hidden_tabs.iter().any(|key| key == tab.key());
            // Siempre queda al menos una.
            let last = visible && shown == 1;
            let hint = match tab {
                Tab::Podcasts => "Con la biblioteca de Spotify cargada.",
                _ if last => "Queda al menos una.",
                _ => "",
            };
            let changed = form::row(ui, tab.label(), hint, form::SWITCH, p, |ui| {
                ui.add_enabled_ui(!last, |ui| form::switch(ui, &mut visible, tab.label(), p)).inner
            });
            if changed {
                self.prefs.hidden_tabs.retain(|key| key != tab.key());
                if !visible {
                    self.prefs.hidden_tabs.push(tab.key().to_owned());
                }
                self.save_config();
            }
        }
    }

    fn draw_theme_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let name = self.theme_name(ui.ctx());
        if form::button_row(ui, "Tema", &name, "Elegir…", p) {
            self.page = Page::Themes;
        }
        form::rule(ui, p);
        let mut look = self.prefs.appearance.clone();
        let hint = match look.mode {
            Mode::Schedule => {
                let clock = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
                format!("Claro desde las {} y oscuro desde las {}.", clock(look.light_at), clock(look.dark_at))
            }
            _ => String::new(),
        };
        if form::choice_row(ui, "Claro u oscuro", &hint, &quick::MODES, &mut look.mode, p) {
            self.prefs.appearance = look;
            self.save_config();
        }
        form::rule(ui, p);
        let hint = "El botón de reproducir late y la canción que suena muestra barras.";
        if form::switch_row(ui, "Mover al ritmo de la música", hint, &mut self.prefs.animate, p) {
            self.save_config();
        }
    }

    fn draw_bar_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let hint = match self.prefs.bar_style {
            BarStyle::Glass => "Flota sobre el visor, con la carátula en la esquina.",
            BarStyle::Clasic => "A todo lo ancho, con fondo propio.",
        };
        let mut changed = form::choice_row(ui, "Estilo", hint, &quick::BAR_STYLES, &mut self.prefs.bar_style, p);
        if self.prefs.bar_style == BarStyle::Glass {
            form::rule(ui, p);
            let opacity = &mut self.prefs.glass_opacity;
            changed |= form::row(ui, "Opacidad del fondo", "", form::SLIDER, p, |ui| {
                ui.spacing_mut().slider_width = form::SLIDER - 70.0;
                let response = ui.add(egui::Slider::new(opacity, 0..=100).suffix(" %"));
                // Se guarda al soltar, no en cada paso del arrastre.
                response.drag_stopped() || (response.changed() && !response.dragged())
            });
        }
        if changed {
            self.save_config();
        }
    }

    /// Qué botones lleva la barra o el visor, y en qué orden.
    fn draw_tool_settings(&mut self, ui: &mut Ui, strip: Strip, p: &Palette) {
        let note = match strip {
            Strip::Bar => "De izquierda a derecha. Los que no caben pasan al menú ⋯.",
            Strip::Scene => "De izquierda a derecha, en la esquina del visor.",
        };
        ui.add_space(2.0);
        ui.colored_label(p.muted, note);
        ui.add_space(4.0);
        let shown = self.tools_of(strip);
        let hidden = BarTool::ALL.into_iter().filter(|tool| !shown.contains(tool));
        let rows: Vec<(BarTool, bool)> =
            shown.iter().map(|&tool| (tool, true)).chain(hidden.map(|tool| (tool, false))).collect();
        let mut action = None;
        for (index, (tool, on)) in rows.into_iter().enumerate() {
            if index > 0 {
                form::rule(ui, p);
            }
            let color = if on { p.ink } else { p.muted };
            let width = form::SWITCH + 2.0 * 34.0 + 8.0;
            form::row_with(ui, Some((tool.icon(), color)), tool.label(), "", width, p, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let mut visible = on;
                if form::switch(ui, &mut visible, tool.label(), p) {
                    action = Some(BarEdit::Toggle(tool));
                }
                if on {
                    ui.add_space(8.0);
                    let last = index + 1 == shown.len();
                    let right = ui.add_enabled_ui(!last, |ui| icon_button(ui, Icon::Down, "Mover a la derecha", false, p));
                    if right.inner.clicked() {
                        action = Some(BarEdit::Move(index, index + 1));
                    }
                    let left = ui.add_enabled_ui(index > 0, |ui| icon_button(ui, Icon::Up, "Mover a la izquierda", false, p));
                    if left.inner.clicked() {
                        action = Some(BarEdit::Move(index, index - 1));
                    }
                }
            });
        }
        form::actions(ui, |ui| {
            if form::button(ui, "Restablecer", true, p).clicked() {
                action = Some(BarEdit::Reset);
            }
        });
        match action {
            Some(BarEdit::Toggle(tool)) => self.toggle_tool(strip, tool),
            Some(BarEdit::Move(from, to)) => {
                let keys = self.strip_keys_mut(strip);
                *keys = shown.iter().map(|tool| tool.key().to_owned()).collect();
                keys.swap(from, to);
                self.save_config();
            }
            Some(BarEdit::Reset) => {
                let defaults = crate::config::UiPrefs::default();
                *self.strip_keys_mut(strip) = match strip {
                    Strip::Bar => defaults.bar_tools,
                    Strip::Scene => defaults.scene_tools,
                };
                self.save_config();
            }
            None => {}
        }
    }

    /// Estado del actualizador y sus botones.
    fn draw_updates(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let version = concat!("Versión ", env!("CARGO_PKG_VERSION"));
        if !SELF_UPDATES {
            if form::button_row(ui, version, "Las versiones nuevas se publican en GitHub.", "Ver versiones", p) {
                let _ = webbrowser::open(RELEASES_URL);
            }
            return;
        }
        let busy = matches!(self.update_status, Status::Checking | Status::Downloading(_));
        let (hint, action) = match self.update_status.clone() {
            Status::Idle => ("Se buscan versiones nuevas al abrir la app.".to_owned(), "Buscar"),
            Status::Checking => ("Buscando actualizaciones…".to_owned(), "Buscar"),
            Status::UpToDate => ("Tienes la versión más reciente.".to_owned(), "Buscar"),
            Status::Downloading(tag) => (format!("Descargando la versión {tag}…"), "Buscar"),
            Status::Ready(tag) => (format!("La versión {tag} está lista."), "Reiniciar ahora"),
            Status::Failed(err) => (format!("No se pudo actualizar: {err}"), "Reintentar"),
        };
        let width = form::button_width(ui, action);
        let clicked = form::row(ui, version, &hint, width, p, |ui| form::button(ui, action, !busy, p).clicked());
        if clicked {
            match self.update_status {
                Status::Ready(_) => self.restart_for_update(&ctx),
                _ => self.check_updates(true),
            }
        }
        if matches!(self.update_status, Status::Failed(_)) {
            form::rule(ui, p);
            if form::button_row(ui, "Descargar a mano", "Abre la página de versiones.", "Abrir", p) {
                let _ = webbrowser::open(RELEASES_URL);
            }
        }
    }

    /// Bandeja, atajos globales e inicio de sesión.
    fn draw_system_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let mut tray = self.tray.is_some();
        let hint = if cfg!(target_os = "linux") {
            "Sigue sonando. Si no ves el icono, abre la app otra vez para volver a la ventana."
        } else {
            "Sigue sonando y aparece como dispositivo de Spotify."
        };
        if form::switch_row(ui, "Seguir en la bandeja al cerrar", hint, &mut tray, p) {
            self.set_tray(&ctx, tray);
        }
        form::rule(ui, p);
        let mut hotkeys = self.hotkeys.is_some();
        let hint = if cfg!(target_os = "macos") {
            "Ctrl+Opción+Espacio, → y ←, aun con otra ventana."
        } else if cfg!(target_os = "linux") {
            "Ctrl+Alt+Espacio, → y ←, aun con otra ventana. En Wayland no funcionan."
        } else {
            "Ctrl+Alt+Espacio, → y ←, aun con otra ventana."
        };
        if form::switch_row(ui, "Atajos globales", hint, &mut hotkeys, p) {
            self.set_hotkeys(&ctx, hotkeys);
        }
        form::rule(ui, p);
        let mut autostart = self.prefs.autostart;
        let hint = "Empieza en la bandeja; necesita la bandeja activa.";
        if form::switch_row(ui, &format!("Abrir al iniciar sesión en {}", system::NAME), hint, &mut autostart, p) {
            self.set_autostart(autostart);
        }
    }

    /// Calidad, normalización y caché de audio de Spotify.
    fn draw_spotify_cache(&mut self, ui: &mut Ui, p: &Palette) {
        let mut options = self.spotify.options;
        let qualities = [(96, "Ahorro · 96 kbps"), (160, "Normal · 160 kbps"), (320, "Alta · 320 kbps")];
        let hint = "Desde la próxima conexión.";
        form::choice_row(ui, "Calidad del audio", hint, &qualities, &mut options.kbps, p);
        form::rule(ui, p);
        form::switch_row(ui, "Igualar el volumen", "Entre canciones, desde la próxima conexión.", &mut options.normalize, p);
        form::rule(ui, p);
        let sizes = [(0, "Sin caché"), (1024, "1 GB"), (2048, "2 GB"), (5120, "5 GB"), (10240, "10 GB")];
        let hint = "Guarda cifradas las que escuchas para no volver a bajarlas. Al llegar al tope \
                    se borran las más viejas.";
        form::choice_row(ui, "Caché de canciones", hint, &sizes, &mut options.cache_mb, p);
        if options != self.spotify.options {
            self.spotify.options = options;
            self.save_config();
        }
        form::rule(ui, p);
        if form::button_row(ui, "Vaciar caché", "Borra las canciones guardadas.", "Vaciar", p) {
            let dir = crate::spotify::device::audio_cache_dir(&crate::config::Config::dir());
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => self.notify("Caché de Spotify vaciada.".into()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    self.notify("La caché ya estaba vacía.".into())
                }
                Err(err) => self.notify(format!("No se pudo vaciar la caché: {err}")),
            }
        }
    }

    /// Las escenas se crean y editan en Veeet; aquí solo se leen de su carpeta.
    fn draw_scenes_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let count = self.presets.len();
        let title = format!("{count} {}", if count == 1 { "escena" } else { "escenas" });
        let hint = "Se crean y editan en Veeet: lo que guardes ahí aparece aquí. También puedes \
                    arrastrar un archivo .veeet.toml a la ventana.";
        if form::button_row(ui, &title, hint, "Volver a leer", p) {
            self.rescan_presets();
            self.notify(format!("{} escenas encontradas.", self.presets.len()));
        }
        form::rule(ui, p);
        if form::button_row(ui, "¿No tienes Veeet?", "Descárgalo gratis.", "veeet.staytruemx.com", p) {
            let _ = webbrowser::open(VEEET_URL);
        }
        form::rule(ui, p);
        ui.add_space(10.0);
        let root = self.presets_root().display().to_string();
        let note = if self.presets_root_cfg.is_some() { "Elegida por ti" } else { "La de Veeet" };
        if folder_row(ui, &root, note, false, p) == FolderAction::Open {
            self.open_presets_root();
        }
        form::actions(ui, |ui| {
            if form::button(ui, "Elegir otra carpeta…", true, p).clicked()
                && let Some(folder) = rfd::FileDialog::new().set_title("Carpeta de escenas").pick_folder()
            {
                self.set_presets_root(Some(folder.to_string_lossy().into_owned()));
            }
            if self.presets_root_cfg.is_some() && form::button(ui, "Usar la de Veeet", true, p).clicked() {
                self.set_presets_root(None);
            }
        });
    }

    /// Qué escenas entran en el aleatorio y cuánto dura cada una.
    fn draw_shuffle_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let mut cfg = self.prefs.scene_shuffle.clone();
        form::switch_row(ui, "Cambiar de escena solo", "", &mut cfg.enabled, p);
        form::rule(ui, p);
        form::row(ui, "Tiempo en cada escena", "", form::SLIDER, p, |ui| {
            ui.spacing_mut().slider_width = form::SLIDER - 70.0;
            ui.add(egui::Slider::new(&mut cfg.interval_secs, scene_shuffle::INTERVAL).suffix(" s").integer());
        });
        form::rule(ui, p);
        form::row(ui, "Fundido", "", form::SLIDER, p, |ui| {
            ui.spacing_mut().slider_width = form::SLIDER - 70.0;
            ui.add(egui::Slider::new(&mut cfg.fade_secs, scene_shuffle::FADE).suffix(" s"));
        });
        form::rule(ui, p);
        let hint = "Espera un golpe fuerte de la música para cambiar.";
        form::switch_row(ui, "Con el golpe de la música", hint, &mut cfg.wait_for_beat, p);
        form::rule(ui, p);
        let hint = "Marca «tiempo propio» para que una escena dure distinto.";
        form::choice_row(ui, "Escenas", hint, &[(true, "Todas"), (false, "Elegir")], &mut cfg.all, p);
        for group in SceneGroup::all() {
            ui.add_space(6.0);
            ui.colored_label(p.mark, group.name());
            for entry in self.presets.iter().filter(|e| e.cfg.preset.group() == group) {
                let name = super::short_name(&entry.name);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let mut included = cfg.includes(&entry.id);
                    ui.add_enabled_ui(!cfg.all, |ui| {
                        if ui.checkbox(&mut included, &name).changed() {
                            if included {
                                cfg.scenes.push(entry.id.clone());
                            } else {
                                cfg.scenes.retain(|id| *id != entry.id);
                            }
                        }
                    });
                    let mut own = cfg.durations.contains_key(&entry.id);
                    if ui.checkbox(&mut own, "tiempo propio").changed() {
                        if own {
                            cfg.durations.insert(entry.id.clone(), cfg.interval_secs);
                        } else {
                            cfg.durations.remove(&entry.id);
                        }
                    }
                    if let Some(secs) = cfg.durations.get_mut(&entry.id) {
                        ui.add(
                            egui::DragValue::new(secs)
                                .range(scene_shuffle::INTERVAL)
                                .speed(1.0)
                                .suffix(" s"),
                        );
                    }
                });
            }
        }
        if cfg != self.prefs.scene_shuffle {
            if cfg.enabled != self.prefs.scene_shuffle.enabled {
                self.set_scene_shuffle(cfg.enabled);
            }
            self.prefs.scene_shuffle = cfg;
            self.save_config();
        }
    }

    fn draw_about(&self, ui: &mut Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(vec2(72.0, 72.0)));
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new(text::APP_NAME).font(display(20.0)).color(p.mark));
                ui.colored_label(p.muted, concat!("Versión ", env!("CARGO_PKG_VERSION")));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label("Creado por ");
                    let link = egui::RichText::new(AUTHOR).color(p.mark).underline();
                    if ui.link(link).clicked() {
                        let _ = webbrowser::open(URL);
                    }
                });
            });
        });
    }
}

/// Ancho de la lista de secciones.
const NAV_WIDTH: f32 = 180.0;

/// Secciones de los ajustes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    #[default]
    Music,
    Spotify,
    Scenes,
    Appearance,
    System,
    About,
}

impl SettingsTab {
    const ALL: [Self; 6] =
        [Self::Music, Self::Spotify, Self::Scenes, Self::Appearance, Self::System, Self::About];

    fn label(self) -> &'static str {
        match self {
            Self::Music => "Música",
            Self::Spotify => "Spotify",
            Self::Scenes => "Visor",
            Self::Appearance => "Apariencia",
            Self::System => "Sistema",
            Self::About => "Acerca de",
        }
    }
}

/// Entrada de la lista de secciones. Devuelve si se eligió.
fn nav_item(ui: &mut Ui, label: &str, active: bool, p: &Palette) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let fill = if active { p.raised } else if response.hovered() { p.raised.gamma_multiply(0.6) } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(rect, 8.0, fill);
    if active {
        let mark = Rect::from_min_size(rect.left_top() + vec2(0.0, 9.0), vec2(3.0, 18.0));
        ui.painter().rect_filled(mark, 2.0, p.accent);
    }
    let color = if active { p.mark } else { p.ink };
    text_in(ui, rect.shrink2(vec2(14.0, 0.0)), label, body(14.0), color, Align::Min);
    describe(&response, label);
    response.clicked()
}

/// Tarjeta con título y su contenido.
fn card(ui: &mut Ui, title: &str, p: &Palette, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(p.raised.gamma_multiply(0.55))
        .corner_radius(12.0)
        .inner_margin(egui::Margin { left: 18, right: 18, top: 14, bottom: 6 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(title).font(display(16.0)).color(p.mark));
            ui.add_space(2.0);
            add(ui);
        });
    ui.add_space(12.0);
}

/// Dos tarjetas lado a lado, o una debajo de otra.
fn pair(ui: &mut Ui, two: bool, mut add: impl FnMut(&mut Ui, usize)) {
    if two {
        ui.columns(2, |columns| {
            for (i, column) in columns.iter_mut().enumerate() {
                add(column, i);
            }
        });
    } else {
        add(ui, 0);
        add(ui, 1);
    }
}

#[derive(PartialEq, Eq)]
pub(super) enum FolderAction {
    None,
    Open,
    Remove,
}

/// Carpeta con su nombre arriba y la ruta debajo, y botones para abrirla y
/// quitarla.
pub(super) fn folder_row(ui: &mut Ui, path: &str, note: &str, removable: bool, p: &Palette) -> FolderAction {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    ui.painter().rect_filled(rect, 10.0, p.base.gamma_multiply(0.7));
    paint_icon(ui.painter(), rect.left_center() + vec2(22.0, 0.0), Icon::Library, p.mark);
    let folder = std::path::Path::new(path);
    let name = folder.file_name().map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    let parent = folder.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let detail = match (note.is_empty(), parent.is_empty()) {
        (true, _) => parent,
        (false, true) => note.to_owned(),
        (false, false) => format!("{note} · {parent}"),
    };
    let buttons = if removable { 76.0 } else { 40.0 };
    let text = rect.with_min_x(rect.left() + 44.0).with_max_x(rect.right() - buttons);
    let (above, below) = text.split_top_bottom_at_y(text.center().y);
    text_in(ui, above.with_min_y(above.bottom() - 20.0), &name, body(14.0), p.ink, Align::Min);
    text_in(ui, below.with_max_y(below.top() + 18.0), &detail, body(12.0), p.muted, Align::Min);
    let _ = response.on_hover_text(path);
    let mut action = FolderAction::None;
    let place = rect.with_min_x(rect.right() - buttons).shrink2(vec2(4.0, 10.0));
    let mut row = ui.new_child(UiBuilder::new().max_rect(place).layout(Layout::right_to_left(Align::Center)));
    row.spacing_mut().item_spacing.x = 2.0;
    if removable && icon_button(&mut row, Icon::Close, "Quitar carpeta", false, p).clicked() {
        action = FolderAction::Remove;
    }
    if icon_button(&mut row, Icon::Up, system::OPEN_FOLDER, false, p).clicked() {
        action = FolderAction::Open;
    }
    action
}

/// Cambio pedido en la lista de botones de la barra.
enum BarEdit {
    Toggle(BarTool),
    Move(usize, usize),
    Reset,
}
