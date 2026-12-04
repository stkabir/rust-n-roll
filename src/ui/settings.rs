//! Ajustes: fuentes de música, reproducción, apariencia y créditos.

use eframe::egui::{self, vec2, Align, Layout, Ui};

use super::theme::{display, Palette};
use super::widgets::chip;
use crate::app::{Page, RnrApp};

const AUTHOR: &str = "Stay True";
const URL: &str = "https://staytruemx.com";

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
