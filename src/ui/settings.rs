//! Ajustes: fuentes de música, reproducción, apariencia y créditos.

use eframe::egui::{self, vec2, Align, Layout, Ui};

use super::theme::{display, Palette};
use super::widgets::chip;
use crate::app::{Page, RnrApp};
use crate::scene_shuffle;
use crate::update::{Status, RELEASES_URL};

const AUTHOR: &str = "Stay True";
const URL: &str = "https://staytruemx.com";
const VEEET_URL: &str = "https://veeet.staytruemx.com";

impl RnrApp {
    pub(crate) fn open_settings(&mut self) {
        self.page = Page::Settings;
        self.show_content();
    }

    pub(super) fn draw_settings(&mut self, ui: &mut Ui, p: &Palette) {
        self.page_title(ui, "Ajustes", p);
        egui::ScrollArea::vertical().id_salt("settings").auto_shrink(false).show(ui, |ui| {
            section(ui, "Carpetas", p);
            self.draw_folders(ui, p);
            section(ui, "Spotify", p);
            let mut offline = self.spotify.is_offline();
            if ui.checkbox(&mut offline, "Modo sin conexión").changed() {
                self.set_offline_by_user(offline);
            }
            ui.colored_label(
                p.muted,
                "No se conecta a Spotify y solo suena tu música de este equipo. Las canciones                  de Spotify no suenan sin red, ni las de la caché: necesitan pedir su clave.",
            );
            if !self.spotify.is_offline() {
                self.draw_spotify(ui, p);
            }
            if !self.spotify.is_offline() {
                self.draw_spotify_cache(ui, p);
            }

            section(ui, "Reproducción", p);
            ui.label("Mezclar el final de un archivo con el inicio del siguiente");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (secs, label) in
                    [(0.0, "Sin mezcla"), (3.0, "3 s"), (6.0, "6 s"), (12.0, "12 s")]
                {
                    if chip(ui, label, self.crossfade == secs, p) {
                        self.set_crossfade(secs);
                    }
                }
            });
            if ui.button("Abrir ecualizador").clicked() {
                self.page = Page::Equalizer;
            }

            section(ui, "Sistema", p);
            self.draw_system_settings(ui, p);

            section(ui, "Escenas", p);
            self.draw_scenes_settings(ui, p);

            section(ui, "Escenas aleatorias", p);
            self.draw_shuffle_settings(ui, p);

            section(ui, "Apariencia", p);
            let mut changed = false;
            changed |= ui
                .checkbox(&mut self.keep_title, "Mostrar siempre el título en el visor")
                .changed();
            changed |= ui
                .checkbox(&mut self.animate, "Mover los controles al ritmo de la música")
                .changed();
            ui.colored_label(
                p.muted,
                "El botón de reproducir late y la canción que suena muestra barras en movimiento.",
            );
            if changed {
                self.save_config();
            }
            if ui.button("Elegir tema").clicked() {
                self.page = Page::Themes;
            }

            section(ui, "Actualizaciones", p);
            self.draw_updates(ui, p);

            section(ui, "Acerca de", p);
            self.draw_about(ui, p);
            ui.add_space(16.0);
        });
    }

    /// Estado del actualizador y sus botones.
    fn draw_updates(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        match self.update_status.clone() {
            Status::Idle => {
                ui.colored_label(p.muted, "Se buscan versiones nuevas al abrir la app.");
            }
            Status::Checking => {
                ui.label("Buscando actualizaciones…");
            }
            Status::UpToDate => {
                ui.label("Tienes la versión más reciente.");
            }
            Status::Downloading(tag) => {
                ui.label(format!("Descargando la versión {tag}…"));
            }
            Status::Ready(tag) => {
                ui.label(format!("La versión {tag} está lista."));
                if ui.button("Reiniciar ahora").clicked() {
                    self.restart_for_update(&ctx);
                }
                return;
            }
            Status::Failed(err) => {
                ui.colored_label(p.danger, format!("No se pudo actualizar: {err}"));
                if ui.link("Descargar a mano").clicked() {
                    let _ = webbrowser::open(RELEASES_URL);
                }
            }
        }
        let busy = matches!(self.update_status, Status::Checking | Status::Downloading(_));
        if ui.add_enabled(!busy, egui::Button::new("Buscar actualizaciones")).clicked() {
            self.check_updates(true);
        }
    }

    /// Bandeja, atajos globales e inicio con Windows.
    fn draw_system_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let mut tray = self.tray.is_some();
        if ui.checkbox(&mut tray, "Seguir en la bandeja al cerrar la ventana").changed() {
            self.set_tray(&ctx, tray);
        }
        let mut hotkeys = self.hotkeys.is_some();
        if ui.checkbox(&mut hotkeys, "Atajos globales: Ctrl+Alt+Espacio, → y ←").changed() {
            self.set_hotkeys(&ctx, hotkeys);
        }
        let mut autostart = self.autostart;
        if ui.checkbox(&mut autostart, "Abrir al iniciar sesión en Windows").changed() {
            self.set_autostart(autostart);
        }
        ui.colored_label(
            p.muted,
            "Al abrir con Windows, la app empieza en la bandeja (requiere la bandeja activa).              Así Rust'n'Roll ya está disponible como dispositivo de Spotify.",
        );
    }

    /// Calidad, normalización y caché de audio de Spotify.
    fn draw_spotify_cache(&mut self, ui: &mut Ui, p: &Palette) {
        ui.add_space(6.0);
        ui.label("Calidad del audio de Spotify");
        let mut options = self.spotify.options;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (kbps, label) in [(96, "Ahorro (96 kbps)"), (160, "Normal (160 kbps)"), (320, "Alta (320 kbps)")] {
                if chip(ui, label, options.kbps == kbps, p) {
                    options.kbps = kbps;
                }
            }
        });
        ui.checkbox(&mut options.normalize, "Igualar el volumen entre canciones");
        ui.colored_label(p.muted, "Calidad y volumen se aplican la próxima vez que se conecte Spotify.");
        if options != self.spotify.options {
            self.spotify.options = options;
            self.save_config();
        }
        ui.add_space(6.0);
        ui.label("Guardar las canciones escuchadas para no volver a descargarlas");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (mb, label) in
                [(0, "Sin caché"), (1024, "1 GB"), (2048, "2 GB"), (5120, "5 GB"), (10240, "10 GB")]
            {
                if chip(ui, label, self.spotify.options.cache_mb == mb, p) && self.spotify.options.cache_mb != mb {
                    self.spotify.options.cache_mb = mb;
                    self.save_config();
                }
            }
        });
        ui.colored_label(
            p.muted,
            "Se guardan cifradas y solo suenan aquí, con tu sesión. Si llega al tope, se borran              las más viejas. El cambio cuenta desde la próxima conexión.",
        );
        if ui.button("Vaciar caché").clicked() {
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
        ui.label(format!(
            "{} {} en el visor. Para crear escenas nuevas o editar las que hay, usa Veeet: lo que guardes ahí aparece aquí.",
            count,
            if count == 1 { "escena" } else { "escenas" },
        ));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label("¿No tienes Veeet? ");
            let link = egui::RichText::new("Descárgalo en veeet.staytruemx.com")
                .color(p.mark)
                .underline();
            if ui.link(link).on_hover_text(VEEET_URL).clicked() {
                let _ = webbrowser::open(VEEET_URL);
            }
        });
        ui.colored_label(p.muted, self.presets_root().display().to_string());
        ui.horizontal_wrapped(|ui| {
            if ui.button("Abrir carpeta").clicked() {
                self.open_presets_root();
            }
            if ui.button("Volver a leer").clicked() {
                self.rescan_presets();
                self.notify(format!(
                    "{} escenas encontradas.",
                    self.presets.len()
                ));
            }
            if ui.button("Elegir otra carpeta…").clicked()
                && let Some(folder) =
                    rfd::FileDialog::new().set_title("Carpeta de escenas").pick_folder()
            {
                self.set_presets_root(Some(folder.to_string_lossy().into_owned()));
            }
            if self.presets_root_cfg.is_some() && ui.button("Usar la de Veeet").clicked() {
                self.set_presets_root(None);
            }
        });
        ui.colored_label(p.muted, "También puedes arrastrar un archivo .veeet.toml a la ventana.");
    }

    /// Qué escenas entran en el aleatorio y cuánto dura cada una.
    fn draw_shuffle_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let mut cfg = self.shuffle_cfg.clone();
        ui.checkbox(&mut cfg.enabled, "Cambiar de escena solo");
        ui.add(
            egui::Slider::new(&mut cfg.interval_secs, scene_shuffle::INTERVAL)
                .text("segundos en cada escena")
                .integer(),
        );
        ui.add(egui::Slider::new(&mut cfg.fade_secs, scene_shuffle::FADE).text("segundos de fundido"));
        ui.checkbox(&mut cfg.wait_for_beat, "Cambiar con el golpe de la música");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            if chip(ui, "Todas las escenas", cfg.all, p) {
                cfg.all = true;
            }
            if chip(ui, "Elegir", !cfg.all, p) {
                cfg.all = false;
            }
        });
        ui.colored_label(
            p.muted,
            "Marca «tiempo propio» para que una escena dure distinto a las demás.",
        );
        let mut group = None;
        for entry in &self.presets {
            let this_group = super::scene_group(entry.cfg.preset);
            if this_group != group {
                group = this_group;
                if let Some(label) = group {
                    ui.add_space(4.0);
                    ui.colored_label(p.mark, label);
                }
            }
            let name = if group.is_some() { super::short_name(&entry.name) } else { entry.name.clone() };
            ui.horizontal(|ui| {
                if group.is_some() {
                    ui.add_space(14.0);
                }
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
        if cfg != self.shuffle_cfg {
            if cfg.enabled != self.shuffle_cfg.enabled {
                self.set_scene_shuffle(cfg.enabled);
            }
            self.shuffle_cfg = cfg;
            self.save_config();
        }
    }

    fn draw_about(&self, ui: &mut Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(vec2(72.0, 72.0)));
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new("Rust'n'Roll").font(display(20.0)).color(p.mark));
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

fn section(ui: &mut Ui, title: &str, p: &Palette) {
    ui.add_space(16.0);
    ui.label(egui::RichText::new(title).font(display(17.0)).color(p.mark));
}
