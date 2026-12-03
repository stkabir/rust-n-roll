//! Barra de reproducción: progreso arriba; canción, controles y volumen abajo.

use eframe::egui::{self, vec2, Align, Layout, Rect, Slider, Ui, UiBuilder};

use super::theme::{body, display, slider_colors, Palette};
use super::widgets::{fmt_time, icon_button, play_orb, text_in, Icon};
use crate::app::{RnrApp, SidePanel};
use crate::config::Theme;
use crate::queue::Repeat;

const TIME_WIDTH: f32 = 48.0;

impl RnrApp {
    pub(super) fn draw_transport(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        slider_colors(ui, p);
        let full = ui.available_rect_before_wrap();
        let (top, bottom) = full.split_top_bottom_at_y(full.top() + 24.0);
        self.draw_progress(ui, top, p);

        let center_width = if compact { 136.0 } else { 216.0 };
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

    fn draw_progress(&mut self, ui: &mut Ui, rect: Rect, p: &Palette) {
        let Some(duration) = self.duration_secs() else {
            return;
        };
        let mut value = self.seek_value.unwrap_or_else(|| self.position_secs()).min(duration);
        let start = rect.with_max_x(rect.left() + TIME_WIDTH);
        let end = rect.with_min_x(rect.right() - TIME_WIDTH);
        text_in(ui, start, &fmt_time(value), body(12.5), p.muted, Align::Min);
        text_in(ui, end, &fmt_time(duration), body(12.5), p.muted, Align::Max);

        let bar = Rect::from_x_y_ranges(start.right()..=end.left(), rect.y_range());
        let row = UiBuilder::new()
            .max_rect(bar)
            .layout(Layout::left_to_right(Align::Center));
        let response = ui
            .scope_builder(row, |ui| {
                ui.spacing_mut().slider_width = bar.width();
                ui.spacing_mut().interact_size.y = 18.0;
                ui.add(Slider::new(&mut value, 0.0..=duration).show_value(false))
            })
            .inner;
        if response.drag_stopped() || (response.changed() && !response.dragged()) {
            self.seek(value);
            self.seek_value = None;
        } else if response.dragged() {
            self.seek_value = Some(value);
        }
    }

    fn draw_track(&self, ui: &Ui, mut rect: Rect, p: &Palette) {
        let Some((title, artist, _)) = &self.now_meta else {
            return;
        };
        if let Some(cover) = &self.cover
            && rect.width() > 150.0
        {
            let cover_rect =
                Rect::from_center_size(rect.left_center() + vec2(28.0, 0.0), vec2(56.0, 56.0));
            egui::Image::new(cover).corner_radius(4).paint_at(ui, cover_rect);
            rect.min.x += 68.0;
        }
        let (above, below) = rect.split_top_bottom_at_y(rect.center().y);
        text_in(ui, above.with_min_y(above.bottom() - 22.0), title, display(16.0), p.ink, Align::Min);
        text_in(ui, below.with_max_y(below.top() + 20.0), artist, body(13.0), p.muted, Align::Min);
    }

    fn draw_controls(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        ui.spacing_mut().item_spacing.x = 6.0;
        let ctx = ui.ctx().clone();
        if !compact && icon_button(ui, Icon::Shuffle, "Aleatorio", self.queue.shuffle, p).clicked() {
            self.queue.shuffle = !self.queue.shuffle;
        }
        if icon_button(ui, Icon::Previous, "Anterior (B)", false, p).clicked() {
            self.skip_prev(&ctx);
        }
        if play_orb(ui, self.is_playing(), p).clicked() {
            self.toggle_play(&ctx);
        }
        if icon_button(ui, Icon::Next, "Siguiente (N)", false, p).clicked() {
            self.skip_next(&ctx);
        }
        let repeat = self.queue.repeat == Repeat::All;
        if !compact && icon_button(ui, Icon::Repeat, "Repetir la lista", repeat, p).clicked() {
            self.queue.repeat = if repeat { Repeat::Off } else { Repeat::All };
        }
    }

    fn draw_extras(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        let more = icon_button(ui, Icon::More, "Más opciones", self.side.is_some(), p);
        egui::Popup::menu(&more).show(|ui| self.draw_menu(ui));

        if !compact {
            ui.spacing_mut().slider_width = 96.0;
            ui.spacing_mut().interact_size.y = 18.0;
            let volume = Slider::new(&mut self.volume, 0.0..=1.0).show_value(false);
            if ui.add(volume).on_hover_text("Volumen").changed() {
                self.muted = false;
            }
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

    fn draw_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(190.0);
        if ui.button("Abrir archivos…").clicked() {
            let ctx = ui.ctx().clone();
            self.open_file(&ctx);
        }
        ui.separator();
        for (label, panel) in [
            ("Cola", SidePanel::Queue),
            ("Ecualizador", SidePanel::Equalizer),
            ("Escenas del visor", SidePanel::Scenes),
        ] {
            let open = self.side == Some(panel);
            if ui.selectable_label(open, label).clicked() {
                self.side = (!open).then_some(panel);
            }
        }
        ui.separator();
        let theme = match self.theme {
            Theme::Dark => "Cambiar a tema claro",
            Theme::Light => "Cambiar a tema oscuro",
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
