//! Karaoke: la letra en grande, con la portada y el visor, en pantalla completa.

use std::time::Duration;

use eframe::egui::{
    self, emath::GuiRounding, vec2, Align, Color32, CursorIcon, Id, Layout, Rect, Sense, Ui, UiBuilder, Vec2,
};

use super::region;
use super::songs::paint_art;
use super::theme::{body, display, Palette};
use super::widgets::{empty, icon_button, text_in, Icon};
use crate::app::RnrApp;

/// Alto de los controles, que aparecen abajo al mover el mouse.
const CONTROLS: f32 = 88.0;
/// Alto de la canción y el artista, debajo de la portada.
const CAPTION: f32 = 84.0;

impl RnrApp {
    pub(super) fn draw_karaoke(&mut self, ui: &mut Ui, full: Rect) {
        let light = Palette::on_scene(self.shown);
        let background = ui.interact(full, Id::unique("karaoke"), Sense::click());
        let song = self.queue.current().cloned();

        // El visor siempre es opaco: aparte, va en una franja sobre negro.
        let stage = if self.prefs.karaoke_scene {
            self.paint_scene(ui, full);
            ui.painter().rect_filled(full, 0.0, Color32::from_black_alpha(120));
            full.with_max_y(full.bottom() - CONTROLS)
        } else {
            let edge = full.bottom() - full.height() * 0.26;
            let (stage, strip) = full.split_top_bottom_at_y(edge.round_to_pixels(ui.pixels_per_point()));
            ui.painter().rect_filled(full, 0.0, Color32::BLACK);
            if let Some(song) = &song {
                self.paint_backdrop(ui, stage, song, 0, &light);
                fade_to_black(ui, stage.with_min_y(stage.center().y));
            }
            self.paint_scene(ui, strip);
            stage
        };

        let inner = stage.shrink2(stage.size() * vec2(0.06, 0.07));
        if let Some(song) = song {
            let side = (inner.width() * 0.32).min(inner.height() - CAPTION).max(80.0);
            let column = Rect::from_center_size(
                inner.left_center() + vec2(side / 2.0, 0.0),
                vec2(side, side + CAPTION),
            );
            let cover = column.with_max_y(column.top() + side);
            paint_art(ui, cover, song.art.as_deref(), 14, &mut self.art, &light);
            let title = Rect::from_min_size(cover.left_bottom() + vec2(0.0, 14.0), vec2(side, 38.0));
            text_in(ui, title, &song.title, display(28.0), Color32::WHITE, Align::Center);
            let artist = Rect::from_min_size(title.left_bottom(), vec2(side, 26.0));
            text_in(ui, artist, song.artist_label(), body(18.0), light.ink, Align::Center);

            let words = inner.with_min_x(cover.right() + inner.width() * 0.06);
            let size = (inner.height() / 15.0).clamp(26.0, 54.0);
            self.draw_words(ui, words, &song, size, &light);
        } else {
            ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                empty(ui, "Pon una canción para ver su letra.", &light);
            });
        }

        if self.last_input.elapsed() > Duration::from_millis(2500) {
            ui.ctx().set_cursor_icon(CursorIcon::None);
        } else {
            self.draw_karaoke_controls(ui, full, &light);
        }
        if background.double_clicked() {
            self.set_karaoke(ui.ctx(), false);
        }
    }

    fn draw_karaoke_controls(&mut self, ui: &mut Ui, full: Rect, p: &Palette) {
        let shade = Color32::from_black_alpha(170);
        let corner = Rect::from_min_size(full.right_top() + vec2(-96.0, 16.0), vec2(80.0, 36.0));
        ui.painter().rect_filled(corner, 18.0, shade);
        region(ui, "karaoke-corner", corner, corner, p, vec2(6.0, 2.0), |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let label =
                    if self.prefs.karaoke_scene { "Visualizador aparte" } else { "Visualizador de fondo" };
                if icon_button(ui, Icon::Scenes, label, self.prefs.karaoke_scene, p).clicked() {
                    self.prefs.karaoke_scene = !self.prefs.karaoke_scene;
                    self.save_config();
                }
                if icon_button(ui, Icon::Close, "Salir del karaoke (K)", false, p).clicked() {
                    self.set_karaoke(ui.ctx(), false);
                }
            });
        });

        let size = vec2((full.width() - 32.0).min(560.0), CONTROLS - 12.0);
        let bar = Rect::from_center_size(full.center_bottom() - vec2(0.0, CONTROLS / 2.0 + 4.0), size);
        ui.painter().rect_filled(bar, 18.0, shade);
        // Que los clics en la barra no lleguen al fondo.
        ui.interact(bar, Id::unique("karaoke-bar"), Sense::click());
        region(ui, "karaoke-controls", bar, bar, p, Vec2::splat(6.0), |ui| {
            let area = ui.max_rect();
            let (above, below) = area.split_top_bottom_at_y(area.bottom() - 20.0);
            let row = Rect::from_center_size(above.center(), vec2(212.0, above.height()));
            let row = UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center));
            ui.scope_builder(row, |ui| self.draw_controls(ui, p));
            self.draw_progress(ui, below, p);
        });
    }
}

fn fade_to_black(ui: &Ui, rect: Rect) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.right_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.right_bottom(), Color32::BLACK);
    mesh.colored_vertex(rect.left_bottom(), Color32::BLACK);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
}
