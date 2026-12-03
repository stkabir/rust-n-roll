//! Barra de reproducción: progreso arriba; canción, controles y volumen abajo.

use eframe::egui::{self, vec2, Align, Layout, Rect, Ui, UiBuilder};

use super::songs::paint_cover;
use super::theme::{body, display, Palette};
use super::widgets::{bar, fmt_time, icon_button, play_button, text_in, Icon};
use crate::app::{Panel, RnrApp};
use crate::config::Theme;
use crate::queue::Repeat;

impl RnrApp {
    pub(super) fn draw_transport(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        let full = ui.available_rect_before_wrap();
        let (top, bottom) = full.split_top_bottom_at_y(full.top() + 18.0);
        self.draw_progress(ui, top, p);

        let center_width = if compact { 124.0 } else { 204.0 };
        let center = Rect::from_center_size(bottom.center(), vec2(center_width, bottom.height()));
        let left = bottom.with_max_x(center.left() - 12.0);
        let right = bottom.with_min_x(center.right() + 12.0);

        self.draw_track(ui, left, p);
        let row = UiBuilder::new()
            .max_rect(center)
            .layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(row, |ui| self.draw_controls(ui, compact, p));
        let row = UiBuilder::new()
            .max_rect(right)
            .layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(row, |ui| self.draw_extras(ui, compact, p));
    }

    fn draw_progress(&mut self, ui: &Ui, rect: Rect, p: &Palette) {
        let duration = self.duration_secs();
        if duration <= 0.0 {
            return;
        }
        let mut value = self.seek_value.unwrap_or_else(|| self.position_secs()).min(duration);
        let line = rect.shrink2(vec2(46.0, 0.0));
        let response = bar(ui, line, "seek", &mut value, duration, "Posición", p);
        if response.clicked() || response.drag_stopped() {
            self.seek(value);
            self.seek_value = None;
        } else if response.dragged() {
            self.seek_value = Some(value);
        }
        let (start, end) = (rect.with_max_x(line.left()), rect.with_min_x(line.right()));
        text_in(ui, start, &fmt_time(value), body(12.0), p.muted, Align::Min);
        text_in(ui, end, &fmt_time(duration), body(12.0), p.muted, Align::Max);
    }

    fn draw_track(&mut self, ui: &Ui, mut rect: Rect, p: &Palette) {
        let Some(song) = self.queue.current() else {
            return;
        };
        if rect.width() > 150.0 {
            let cover =
                Rect::from_center_size(rect.left_center() + vec2(22.0, 0.0), vec2(44.0, 44.0));
            paint_cover(ui, cover, song.art.as_deref(), &mut self.art, p);
            rect.min.x += 56.0;
        }
        if song.artist_label().is_empty() {
            text_in(ui, rect, &song.title, display(14.5), p.ink, Align::Min);
            return;
        }
        let (above, below) = rect.split_top_bottom_at_y(rect.center().y);
        let above = above.with_min_y(above.bottom() - 22.0);
        let below = below.with_max_y(below.top() + 20.0);
        text_in(ui, above, &song.title, display(14.5), p.ink, Align::Min);
        text_in(ui, below, song.artist_label(), body(12.5), p.muted, Align::Min);
    }

    fn draw_controls(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        ui.spacing_mut().item_spacing.x = 8.0;
        if !compact && icon_button(ui, Icon::Shuffle, "Aleatorio", self.queue.shuffle, p).clicked() {
            self.queue.shuffle = !self.queue.shuffle;
        }
        if icon_button(ui, Icon::Previous, "Anterior (B)", false, p).clicked() {
            self.skip_prev();
        }
        if play_button(ui, self.is_playing(), self.spotify.loading, p).clicked() {
            self.toggle_play();
        }
        if icon_button(ui, Icon::Next, "Siguiente (N)", false, p).clicked() {
            self.skip_next();
        }
        let repeat = self.queue.repeat == Repeat::All;
        if !compact && icon_button(ui, Icon::Repeat, "Repetir la lista", repeat, p).clicked() {
            self.queue.repeat = if repeat { Repeat::Off } else { Repeat::All };
        }
    }

    fn draw_extras(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        ui.spacing_mut().item_spacing.x = 4.0;
        let more = icon_button(ui, Icon::More, "Más opciones", false, p);
        egui::Popup::menu(&more).show(|ui| self.draw_menu(ui, compact));

        let wide = ui.available_width() > 250.0;
        if !compact {
            if wide {
                let edge = ui.available_rect_before_wrap().right_center();
                let rect = Rect::from_center_size(edge - vec2(44.0, 0.0), vec2(72.0, 18.0));
                let volume = bar(ui, rect, "volume", &mut self.volume, 1.0, "Volumen", p);
                if volume.dragged() || volume.clicked() {
                    self.muted = false;
                }
                ui.add_space(84.0);
            }
            let (icon, label) = if self.muted {
                (Icon::Muted, "Activar sonido (M)")
            } else {
                (Icon::Volume, "Silenciar (M)")
            };
            if icon_button(ui, icon, label, false, p).clicked() {
                self.muted = !self.muted;
            }
        }
        let mut panels = vec![
            (Icon::List, "Cola", Panel::Queue),
            (Icon::Albums, "Biblioteca (Ctrl+F)", Panel::Library),
        ];
        if !compact {
            panels.insert(0, (Icon::Scenes, "Escenas del visor", Panel::Scenes));
        }
        for (icon, label, panel) in panels {
            let active = self.panel_open && self.panel == panel;
            if icon_button(ui, icon, label, active, p).clicked() {
                self.toggle_panel(panel);
            }
        }
    }

    fn draw_menu(&mut self, ui: &mut Ui, compact: bool) {
        ui.set_min_width(190.0);
        if ui.button("Abrir archivos… (Ctrl+O)").clicked() {
            self.open_file();
        }
        if ui.button("Fuentes de música").clicked() {
            self.toggle_panel(Panel::Sources);
        }
        ui.separator();
        if ui.button("Ecualizador").clicked() {
            self.toggle_panel(Panel::Equalizer);
        }
        if compact {
            if ui.button("Escenas del visor").clicked() {
                self.toggle_panel(Panel::Scenes);
            }
            let mute = if self.muted { "Activar sonido" } else { "Silenciar" };
            if ui.button(mute).clicked() {
                self.muted = !self.muted;
            }
        }
        ui.separator();
        let theme = match self.theme {
            Theme::Dark => "Tema claro",
            Theme::Light => "Tema oscuro",
        };
        if ui.button(theme).clicked() {
            self.theme = self.theme.toggle();
            self.save_config();
        }
        if ui.button("Pantalla completa (F11)").clicked() {
            self.set_fullscreen(ui.ctx(), !self.fullscreen);
        }
    }
}
