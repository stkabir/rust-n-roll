//! Páginas del panel: cola, ecualizador y escenas del visor.

use std::sync::atomic::Ordering;

use eframe::egui::{self, vec2, Align, Layout, Rect, Slider, Ui};

use super::songs::{song_list, SongAction, SongList};
use super::theme::{body, display, slider_colors, Palette};
use super::widgets::{empty, icon_button, row, scroll_rows, text_in, Icon, ROW_HEIGHT};
use crate::app::{song_count, Panel, RnrApp, Undo};
use crate::eq::{preset_gains, EQ_LABELS, EQ_RANGE};
use crate::presets;

impl RnrApp {
    /// Encabezado con regreso a la biblioteca.
    pub(super) fn panel_title(&mut self, ui: &mut Ui, title: &str, p: &Palette) {
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Back, "Volver a la biblioteca", false, p).clicked() {
                self.panel = Panel::Library;
            }
            ui.label(egui::RichText::new(title).font(display(20.0)));
        });
    }

    pub(super) fn draw_queue(&mut self, ui: &mut Ui, p: &Palette) {
        self.panel_title(ui, "Cola", p);
        if self.queue.items().is_empty() {
            empty(ui, "Agrega canciones desde la biblioteca.", p);
            return;
        }
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.list_name)
                .hint_text("Nombre de la lista")
                .desired_width(ui.available_width() - 190.0);
            let enter = ui.add(field).lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Guardar").clicked() || enter {
                self.save_queue();
            }
            if ui.button("Vaciar").clicked() {
                let removed = self.queue.items().len() - 1;
                let undo = Undo::Queue(self.queue.snapshot());
                self.queue.clear();
                self.notify_undo(format!("Se quitaron {}.", song_count(removed)), undo);
            }
        });
        let list = SongList {
            id: "queue",
            songs: self.queue.items(),
            current_index: self.queue.index(),
            current_id: None,
            split: None,
            queue: true,
        };
        match song_list(ui, list, &mut self.art, p) {
            // Ya está en la cola: solo cambiar de canción.
            Some(SongAction::Play(i)) => {
                self.queue.select(i);
                self.play_current(false);
            }
            Some(action) => self.on_song(action, self.queue.items().to_vec()),
            None => {}
        }
    }

    pub(super) fn draw_equalizer(&mut self, ui: &mut Ui, p: &Palette) {
        self.panel_title(ui, "Ecualizador", p);
        let Some(eq) = self.engine.as_ref().map(|e| e.eq()) else {
            empty(ui, "No hay dispositivo de audio.", p);
            return;
        };
        let mut enabled = eq.enabled.load(Ordering::Relaxed);
        if ui.checkbox(&mut enabled, "Activado").changed() {
            eq.set(enabled, eq.gains());
            self.save_config();
        }
        ui.horizontal_wrapped(|ui| {
            for preset in ["Plano", "Bajos", "Agudos", "Rock", "Vocal"] {
                if ui.button(preset).clicked() {
                    eq.set(true, preset_gains(preset));
                    self.save_config();
                }
            }
        });
        ui.add_space(8.0);
        let mut gains = eq.gains();
        let band = ui.available_width() / EQ_LABELS.len() as f32;
        ui.horizontal(|ui| {
            slider_colors(ui, p);
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.spacing_mut().slider_width = 180.0;
            ui.spacing_mut().interact_size.y = 20.0;
            for (gain, label) in gains.iter_mut().zip(EQ_LABELS) {
                let column = Layout::top_down(Align::Center);
                ui.allocate_ui_with_layout(vec2(band, 220.0), column, |ui| {
                    ui.set_width(band);
                    let slider = Slider::new(gain, -EQ_RANGE..=EQ_RANGE)
                        .vertical()
                        .show_value(false)
                        .trailing_fill(false);
                    let response = ui.add(slider);
                    if response.drag_stopped() {
                        self.save_config();
                    }
                    let center = response.rect.center_bottom() + vec2(0.0, 12.0);
                    let rect = Rect::from_center_size(center, vec2(band, 16.0));
                    text_in(ui, rect, label, body(11.0), p.muted, Align::Center);
                });
            }
        });
        if gains != eq.gains() {
            eq.bump(gains);
        }
    }

    pub(super) fn draw_scenes(&mut self, ui: &mut Ui, p: &Palette) {
        self.panel_title(ui, "Escenas", p);
        if ui.button("Buscar escenas nuevas").clicked() {
            self.rescan_presets();
        }
        let mut clicked = None;
        scroll_rows(ui, "scenes", ROW_HEIGHT, self.presets.len(), |ui, i| {
            let entry = &self.presets[i];
            // Sin elección guardada se usa la primera, la de fábrica.
            let current = self.active_preset_id.as_ref().map_or(i == 0, |id| *id == entry.id);
            // El motor solo aporta si el nombre no lo dice ya.
            let engine = presets::engine_label(&entry.cfg);
            let detail = if entry.name.contains(engine) { "" } else { engine };
            if row(ui, &entry.name, detail, "", current, p).clicked() {
                clicked = Some(entry.clone());
            }
        });
        if let Some(entry) = clicked {
            self.apply_preset(entry);
        }
    }
}
