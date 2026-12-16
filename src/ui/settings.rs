//! Ajustes: fuentes de música, reproducción, apariencia y créditos.

use eframe::egui::{self, vec2, Align, Layout, Ui};

use super::theme::{display, Palette};
use super::widgets::chip;
use crate::app::{Page, RnrApp};
use crate::scene_shuffle;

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
            self.draw_spotify(ui, p);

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

            section(ui, "Acerca de", p);
            self.draw_about(ui, p);
            ui.add_space(16.0);
        });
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
