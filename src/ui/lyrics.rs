//! Letra de la canción que suena, en un cuadro sobre su portada desenfocada.

use eframe::egui::{
    self, emath::GuiRounding, pos2, text::LayoutJob, vec2, Align, Color32, CursorIcon, Id, Rect, Role, Sense, Ui, UiBuilder, WidgetInfo,
};

use super::side::SIDE_MARGIN;
use super::songs::paint_art;
use super::theme::{body, display, visuals, Palette};
use super::widgets::{describe, empty, icon_button, text_in, Icon};
use crate::app::RnrApp;
use crate::lyrics::{self, Line, State};
use crate::song::Song;

/// Lo que sobresale el fondo de la columna, para que el texto quede alineado.
const BLEED: f32 = SIDE_MARGIN - 6.0;
/// Alto de la canción y el artista, debajo de la letra.
const CAPTION: f32 = 52.0;
const GAP: f32 = 12.0;

impl RnrApp {
    pub(super) fn draw_lyrics(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(song) = self.queue.current().cloned() else {
            empty(ui, "Pon una canción para ver su letra.", p);
            return;
        };
        let space = ui.available_rect_before_wrap().expand2(vec2(BLEED, 0.0));
        // Portada, cuadro con la letra y datos de la canción, centrados en la
        // altura. Si falta espacio, primero se reduce la portada.
        let (width, free) = (space.width(), space.height() - CAPTION - GAP);
        let side = if free < 240.0 { 0.0 } else { (free - width).clamp(72.0, width) };
        let height = width.min(free - side).max(40.0);
        let top = space.top() + (free - side - height).max(0.0) / 2.0;
        if side > 0.0 {
            let center = pos2(space.center().x, top + side / 2.0);
            let cover = Rect::from_center_size(center, vec2(side, side));
            paint_art(ui, cover, song.art.as_deref(), 10, &mut self.art, p);
        }
        let panel = Rect::from_min_size(pos2(space.left(), top + side + GAP), vec2(width, height))
            .round_to_pixels(ui.pixels_per_point());
        self.paint_backdrop(ui, panel, &song, 12, p);
        // El fondo siempre es oscuro, sea cual sea el tema.
        let light = Palette::on_scene(self.shown);
        self.draw_words(ui, panel.shrink2(vec2(16.0, 12.0)), &song, 16.0, &light);

        let caption = Rect::from_min_size(panel.left_bottom(), vec2(width, CAPTION));
        let text = caption.shrink2(vec2(40.0, 4.0));
        let (above, below) = text.split_top_bottom_at_y(text.center().y);
        text_in(ui, above, &song.title, display(16.0), p.mark, Align::Center);
        text_in(ui, below, song.artist_label(), body(13.0), p.muted, Align::Center);
        let place = Rect::from_center_size(caption.right_center() - vec2(20.0, 0.0), vec2(32.0, 32.0));
        let mut corner = ui.new_child(UiBuilder::new().max_rect(place));
        if icon_button(&mut corner, Icon::Fullscreen, "Karaoke (K)", false, p).clicked() {
            self.set_karaoke(ui.ctx(), true);
        }
    }

    /// Letra de la canción dentro de `rect`, o por qué no hay.
    pub(super) fn draw_words(&mut self, ui: &mut Ui, rect: Rect, song: &Song, size: f32, light: &Palette) {
        let secs = self.position_secs();
        let mut seek = None;
        // Para que los avisos queden al centro.
        let middle = (rect.height() / 2.0 - 48.0).max(0.0);
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            *ui.visuals_mut() = visuals(light);
            let message = match self.lyrics.get(song) {
                State::Ready(lines) => {
                    seek = draw_lines(ui, &song.id, lines, secs, size);
                    return;
                }
                State::Loading => "Buscando la letra…",
                State::Instrumental => "Esta canción es instrumental.",
                State::Missing => "No hay letra para esta canción.",
                State::Failed => {
                    ui.add_space(middle);
                    empty(ui, "No se pudo buscar la letra.", light);
                    if ui.vertical_centered(|ui| ui.button("Reintentar").clicked()).inner {
                        self.lyrics.retry();
                    }
                    return;
                }
            };
            ui.add_space(middle);
            empty(ui, message, light);
        });
        if let Some(secs) = seek {
            self.seek(secs);
        }
    }

    /// Portada desenfocada; sin ella, un degradado con el color del tema.
    pub(super) fn paint_backdrop(&mut self, ui: &Ui, rect: Rect, song: &Song, radius: u8, p: &Palette) {
        if let Some(texture) = song.art.as_deref().and_then(|key| self.art.get_blurred(key)) {
            // Se recorta lo que sobra, para no estirarla.
            let (w, h) = (rect.width(), rect.height());
            let part = vec2((w / h).min(1.0), (h / w).min(1.0));
            let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
            egui::Image::new(&texture)
                .uv(uv)
                .tint(Color32::from_gray(105))
                .corner_radius(radius)
                .paint_at(ui, rect);
            return;
        }
        let top = p.accent.lerp_to_gamma(Color32::BLACK, 0.6);
        let bottom = p.accent.lerp_to_gamma(Color32::BLACK, 0.88);
        // El degradado no puede tener esquinas redondas: van en las orillas lisas.
        ui.painter().rect_filled(rect, radius, bottom);
        let corners = egui::CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 };
        // Con menos alto, egui reduciría el redondeo.
        let edge = rect.top() + 2.0 * radius as f32;
        ui.painter().rect_filled(rect.with_max_y(edge), corners, top);
        let mut mesh = egui::Mesh::default();
        let middle = rect.with_min_y(edge).with_max_y(rect.bottom() - radius as f32);
        mesh.colored_vertex(middle.left_top(), top);
        mesh.colored_vertex(middle.right_top(), top);
        mesh.colored_vertex(middle.right_bottom(), bottom);
        mesh.colored_vertex(middle.left_bottom(), bottom);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(mesh);
    }
}

/// Renglones de la letra, centrados. El que se canta es más grande que `size`.
/// Devuelve el segundo del que se eligió.
fn draw_lines(ui: &mut Ui, song: &str, lines: &[Line], secs: f32, size: f32) -> Option<f32> {
    let synced = lines.iter().any(|line| line.at.is_some());
    let current = lyrics::current(lines, secs);
    // Antes de la primera línea, esa es la que sigue.
    let focus = current.unwrap_or(0);
    let mut seek = None;
    // Espacio para que la primera y la última también queden al centro.
    let margin = if synced { ui.available_height() / 2.0 - 20.0 } else { 0.0 };
    egui::ScrollArea::vertical().id_salt(("lyrics", song)).auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Lo que se ve de la lista: el centro es el frente de la rueda.
        let view = ui.clip_rect();
        ui.add_space(margin);
        for (i, line) in lines.iter().enumerate() {
            let text = if line.text.is_empty() && synced { "♪" } else { &line.text };
            let (scale, gap) = match synced {
                true if current == Some(i) => (1.3, 0.7),
                true => (1.0, 0.7),
                false => (0.85, 0.3),
            };
            let (font, gap) = (display(size * scale), size * gap);
            let width = ui.available_width() - 10.0;
            let mut job = LayoutJob::simple(text.to_owned(), font, Color32::WHITE, width);
            job.halign = Align::Center;
            let galley = ui.painter().layout_job(job);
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
                // Como un selector giratorio: lejos del centro, los renglones se
                // apagan, se achican y se juntan, como si se fueran hacia atrás.
                let half = (view.height() / 2.0).max(1.0);
                let d = ((rect.center().y - view.center().y) / half).clamp(-1.2, 1.2);
                let turn = d * 1.25;
                let depth = turn.cos().max(0.0);
                let y = view.center().y + half * turn.sin() / 1.25_f32.sin();
                let fade = 0.12 + 0.88 * depth.powf(1.6);
                // Tamaños redondeados, para no volver a medir el texto en cada cuadro.
                let shrink = ((0.72 + 0.28 * depth) * 20.0).round() / 20.0;
                let galley = if shrink < 1.0 {
                    let font = display(size * scale * shrink);
                    let mut job = LayoutJob::simple(text.to_owned(), font, Color32::WHITE, width);
                    job.halign = Align::Center;
                    ui.painter().layout_job(job)
                } else {
                    galley
                };
                let at = egui::pos2(rect.center().x, y - galley.size().y / 2.0);
                let color = Color32::WHITE.gamma_multiply(strength * fade);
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
            // El karaoke lleva su propia cuenta.
            let key = Id::unique(("lyrics-focus", size.to_bits()));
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
