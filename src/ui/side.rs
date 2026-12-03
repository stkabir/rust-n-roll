//! Panel lateral: cola, ecualizador o escenas del visor.

use std::sync::atomic::Ordering;

use eframe::egui::{self, vec2, Align, Layout, Rect, Slider, Ui};

use super::theme::{body, display, slider_colors, Palette};
use super::widgets::{empty, fmt_time, icon_button, row, rows, text_in, Icon};
use crate::app::{RnrApp, SidePanel};
use crate::eq::{preset_gains, EQ_LABELS, EQ_RANGE};
use crate::presets;

impl RnrApp {
    pub(super) fn draw_side(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(panel) = self.side else {
            return;
        };
        let title = match panel {
            SidePanel::Queue => "Cola",
            SidePanel::Equalizer => "Ecualizador",
            SidePanel::Scenes => "Escenas",
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(title).font(display(18.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::Close, "Cerrar", false, p).clicked() {
                    self.side = None;
                }
            });
        });
        match panel {
            SidePanel::Queue => self.draw_queue(ui, p),
            SidePanel::Equalizer => self.draw_equalizer(ui, p),
            SidePanel::Scenes => self.draw_scenes(ui, p),
        }
    }

    fn draw_queue(&mut self, ui: &mut Ui, p: &Palette) {
        let mut clicked = None;
        if self.spotify.playing {
            let spotify = &self.spotify;
            rows(ui, "queue", spotify.queue.len(), |ui, i| {
                let item = &spotify.queue[i];
                let end = fmt_time(item.duration_ms as f32 / 1000.0);
                if row(ui, &item.title, "", &end, i == spotify.index, p).clicked() {
                    clicked = Some(i);
                }
            });
            if let Some(i) = clicked {
                self.play_spotify(i, true);
            }
            return;
        }
        if self.queue.len() == 0 {
            empty(ui, "La cola está vacía.", p);
            return;
        }
        if ui.button("Vaciar cola").clicked() {
            self.queue.clear();
            return;
        }
        let queue = &self.queue;
        rows(ui, "queue", queue.len(), |ui, i| {
            let name = queue.items()[i].file_stem().unwrap_or_default().to_string_lossy();
            if row(ui, &name, "", "", queue.current_index() == Some(i), p).clicked() {
                clicked = Some(i);
            }
        });
        if let Some(i) = clicked {
            let ctx = ui.ctx().clone();
            self.play_list(&ctx, self.queue.items().to_vec(), i);
        }
    }

    fn draw_equalizer(&mut self, ui: &mut Ui, p: &Palette) {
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

    fn draw_scenes(&mut self, ui: &mut Ui, p: &Palette) {
        if ui.button("Buscar escenas nuevas").clicked() {
            self.rescan_presets();
        }
        let mut clicked = None;
        rows(ui, "scenes", self.presets.len(), |ui, i| {
            let entry = &self.presets[i];
            let current = self.active_preset_id.as_ref() == Some(&entry.id);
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
