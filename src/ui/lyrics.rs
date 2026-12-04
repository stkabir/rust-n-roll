//! Letra de la canción que suena, sobre su portada desenfocada.

use eframe::egui::{
    self, emath::GuiRounding, pos2, vec2, Align, Color32, CursorIcon, Id, Rect, Role, Sense, Ui, UiBuilder, WidgetInfo,
};

use super::side::SIDE_MARGIN;
use super::songs::paint_cover;
use super::theme::{body, display, visuals, Palette};
use super::widgets::{describe, empty, text_in};
use crate::app::RnrApp;
use crate::lyrics::{self, Line, State};
use crate::song::Song;

/// Lo que sobresale el fondo de la columna, para que el texto quede alineado.
const BLEED: f32 = SIDE_MARGIN - 6.0;
const COVER: f32 = 44.0;

impl RnrApp {
    pub(super) fn draw_lyrics(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(song) = self.queue.current().cloned() else {
            empty(ui, "Pon una canción para ver su letra.", p);
            return;
        };
        let space = ui.available_rect_before_wrap();
        let panel = space.expand2(vec2(BLEED, 0.0)).round_to_pixels(ui.pixels_per_point());
        self.paint_backdrop(ui, panel, &song, p);

        // El fondo siempre es oscuro, sea cual sea el tema.
        let light = Palette::on_scene(self.shown);
        let inner = panel.shrink2(vec2(16.0, 14.0));
        let cover = Rect::from_min_size(inner.min, vec2(COVER, COVER));
        paint_cover(ui, cover, song.art.as_deref(), &mut self.art, &light);
        let text = cover.with_max_x(inner.right()).with_min_x(cover.right() + 12.0);
        let (above, below) = text.split_top_bottom_at_y(text.center().y);
        text_in(ui, above, &song.title, display(16.0), Color32::WHITE, Align::Min);
        text_in(ui, below, song.artist_label(), body(13.0), Color32::from_white_alpha(190), Align::Min);

        let secs = self.position_secs();
        let mut seek = None;
        let words = inner.with_min_y(cover.bottom() + 12.0);
        ui.scope_builder(UiBuilder::new().max_rect(words), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(words));
            *ui.visuals_mut() = visuals(&light);
            let message = match self.lyrics.get(&song) {
                State::Ready(lines) => {
                    seek = draw_lines(ui, &song.id, lines, secs);
                    return;
                }
                State::Loading => "Buscando la letra…",
                State::Instrumental => "Esta canción es instrumental.",
                State::Missing => "No hay letra para esta canción.",
                State::Failed => {
                    empty(ui, "No se pudo buscar la letra.", &light);
                    if ui.vertical_centered(|ui| ui.button("Reintentar").clicked()).inner {
                        self.lyrics.retry();
                    }
                    return;
                }
            };
            empty(ui, message, &light);
        });
        if let Some(secs) = seek {
            self.seek(secs);
        }
    }

    /// Portada desenfocada; sin ella, un degradado con el color del tema.
    fn paint_backdrop(&mut self, ui: &Ui, rect: Rect, song: &Song, p: &Palette) {
        const RADIUS: u8 = 12;
        if let Some(texture) = song.art.as_deref().and_then(|key| self.art.get_blurred(key)) {
            // Se recorta lo que sobra, para no estirarla.
            let (w, h) = (rect.width(), rect.height());
            let part = vec2((w / h).min(1.0), (h / w).min(1.0));
            let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
            egui::Image::new(&texture)
                .uv(uv)
                .tint(Color32::from_gray(105))
                .corner_radius(RADIUS)
                .paint_at(ui, rect);
            return;
        }
        let top = p.accent.lerp_to_gamma(Color32::BLACK, 0.6);
        let bottom = p.accent.lerp_to_gamma(Color32::BLACK, 0.88);
        // El degradado no puede tener esquinas redondas: van en las orillas lisas.
        ui.painter().rect_filled(rect, RADIUS, bottom);
        let radius = egui::CornerRadius { nw: RADIUS, ne: RADIUS, sw: 0, se: 0 };
        // Con menos alto, egui reduciría el redondeo.
        let edge = rect.top() + 2.0 * RADIUS as f32;
        ui.painter().rect_filled(rect.with_max_y(edge), radius, top);
        let mut mesh = egui::Mesh::default();
        let middle = rect.with_min_y(edge).with_max_y(rect.bottom() - RADIUS as f32);
        mesh.colored_vertex(middle.left_top(), top);
        mesh.colored_vertex(middle.right_top(), top);
        mesh.colored_vertex(middle.right_bottom(), bottom);
        mesh.colored_vertex(middle.left_bottom(), bottom);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(mesh);
    }
}

/// Renglones de la letra. Devuelve el segundo del que se eligió.
fn draw_lines(ui: &mut Ui, song: &str, lines: &[Line], secs: f32) -> Option<f32> {
    let synced = lines.iter().any(|line| line.at.is_some());
    let current = lyrics::current(lines, secs);
    // Antes de la primera línea, esa es la que sigue.
    let focus = current.unwrap_or(0);
    let mut seek = None;
    // Espacio para que la primera y la última también queden al centro.
    let margin = if synced { ui.available_height() / 2.0 - 20.0 } else { 0.0 };
    egui::ScrollArea::vertical().id_salt(("lyrics", song)).auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(margin);
        for (i, line) in lines.iter().enumerate() {
            let text = if line.text.is_empty() && synced { "♪" } else { &line.text };
            let (size, gap) = if synced { (22.0, 14.0) } else { (17.0, 6.0) };
            let width = ui.available_width() - 10.0;
            let galley = ui.painter().layout(text.to_owned(), display(size), Color32::WHITE, width);
            let sense = if line.at.is_some() { Sense::click() } else { Sense::hover() };
            let area = vec2(ui.available_width(), galley.size().y + gap);
            let (rect, response) = ui.allocate_exact_size(area, sense);

            let strength = match i.abs_diff(focus) {
                _ if !synced => 0.92,
                0 if current.is_some() => 1.0,
                _ if line.at.is_some() && response.hovered() => 0.9,
                0 | 1 => 0.6,
                2 => 0.5,
                _ => 0.4,
            };
            let id = Id::unique(("lyrics-line", song, i));
            let strength = ui.ctx().animate_value_with_time(id, strength, 0.3);
            if ui.is_rect_visible(rect) {
                let at = rect.min + vec2(0.0, gap / 2.0);
                let color = Color32::WHITE.gamma_multiply(strength);
                ui.painter().galley_with_override_text_color(at, galley, color);
            }
            if let Some(at) = line.at {
                describe(&response, text);
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    seek = Some(at);
                }
            } else {
                response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
            }
            // Seguir la letra solo al cambiar de línea, para poder leer adelante.
            let key = Id::unique("lyrics-focus");
            let here = (song.to_owned(), i);
            if synced && i == focus && ui.data(|d| d.get_temp(key)).as_ref() != Some(&here) {
                ui.data_mut(|d| d.insert_temp(key, here));
                ui.scroll_to_rect(rect, Some(Align::Center));
            }
        }
        ui.add_space(margin);
    });
    seek
}
