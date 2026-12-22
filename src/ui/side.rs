//! Columna derecha: cola, recientes y letra.

use eframe::egui::{
    self, vec2, Align, Layout, Popup, PopupCloseBehavior, Rect, Sense, Ui,
};

use super::songs::{cover_height, paint_art, paint_scene_cover, song_list, SongAction, SongList};
use super::lists::name_field;
use super::theme::{body, display, Palette};
use super::widgets::{
    chip, empty, fmt_time, icon_button, menu, menu_item, menu_line, menu_note, paint_icon, paint_playing, text_in, Icon,
};
use crate::app::{song_count, RnrApp, Side, Undo};
use crate::config::CoverStyle;
use crate::song::Song;

/// Margen a los lados de la columna derecha.
pub const SIDE_MARGIN: f32 = 8.0;

impl RnrApp {
    pub(super) fn draw_side(&mut self, ui: &mut Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (side, label) in
                [(Side::Queue, "Cola"), (Side::Recents, "Recientes"), (Side::Lyrics, "Letra")]
            {
                if chip(ui, label, self.side == side, p) {
                    self.side = side;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::Close, "Cerrar", false, p).clicked() {
                    self.side_open = false;
                }
            });
        });
        ui.add_space(6.0);
        match self.side {
            Side::Queue => self.draw_queue(ui, p),
            Side::Recents => self.draw_recents(ui, p),
            Side::Lyrics => self.draw_lyrics(ui, p),
        }
    }

    fn draw_queue(&mut self, ui: &mut Ui, p: &Palette) {
        let title = |text: &str| egui::RichText::new(text).font(display(15.0)).color(p.mark);
        let Some(song) = self.queue.current().cloned() else {
            empty(ui, "Agrega canciones desde la biblioteca.", p);
            return;
        };
        if self.prefs.cover_queue {
            // Sobresale de la lista, con un margen chico. Si hay poca altura, se recorta.
            const INSET: f32 = 8.0;
            let space = ui.available_rect_before_wrap();
            let width = space.width() + 2.0 * (SIDE_MARGIN - INSET);
            let share = if space.height() < 420.0 { 0.3 } else { 0.52 };
            let height = width.min(space.height() * share).round();
            let corner = space.min - vec2(SIDE_MARGIN - INSET, 0.0);
            let cover = Rect::from_min_size(corner, vec2(width, height));
            // El CD, el vinilo y el casete no llenan el espacio: el texto va justo debajo.
            let cover = self.paint_queue_cover(ui, cover, &song, true, p);
            let text = space.with_min_y(cover.bottom() + 6.0);
            let line = text.with_max_y(text.top() + 24.0);
            text_in(ui, line, &song.title, display(18.0), p.mark, Align::Min);
            let line = line.translate(vec2(0.0, 23.0)).with_max_y(line.bottom() + 20.0);
            text_in(ui, line, song.artist_label(), body(13.5), p.muted, Align::Min);
            ui.add_space(cover.bottom() - space.top() + 46.0);
        } else {
            ui.label(title("Sonando"));
            self.draw_now_playing(ui, &song, p);
        }
        // El botón de opciones es más alto que el título: que no agrande el hueco.
        ui.add_space(-6.0);

        ui.horizontal(|ui| {
            ui.label(title("A continuación"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let more = icon_button(ui, Icon::More, "Opciones de la cola", false, p);
                let popup = Popup::menu(&more)
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside);
                menu(popup, 250.0, p, |ui| self.draw_queue_menu(ui, p));
            });
        });
        if self.queue.upcoming().is_empty() {
            empty(ui, "No hay más canciones en la cola.", p);
            return;
        }
        let list = SongList {
            id: "queue",
            songs: self.queue.upcoming(),
            current_id: None,
            split: None,
            queue: true,
        };
        // Las posiciones de la lista se cuentan desde la canción que sigue.
        let first = self.queue.index().map_or(0, |i| i + 1);
        match song_list(ui, list, &mut self.art, p) {
            // Ya está en la cola: solo cambiar de canción.
            Some(SongAction::Play(i)) => {
                self.queue.select(first + i);
                self.play_current();
            }
            Some(SongAction::Remove(i)) => {
                self.queue.remove(first + i);
                self.queue_changed();
            }
            Some(SongAction::Move(from, to)) => {
                self.queue.move_to(first + from, first + to);
                self.queue_changed();
            }
            Some(action) => self.on_song(action, self.queue.upcoming().to_vec()),
            None => {}
        }
    }

    /// La que suena, sin la carátula grande: la carátula con su forma, siempre del
    /// mismo tamaño, y las barras aparte para no taparla.
    fn draw_now_playing(&mut self, ui: &mut Ui, song: &Song, p: &Palette) {
        const COVER: f32 = 56.0;
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), COVER), Sense::hover());
        let mut text = row;
        if self.prefs.queue_cover != CoverStyle::None {
            let cover = Rect::from_min_size(row.left_center() - vec2(0.0, COVER / 2.0), vec2(COVER, COVER));
            self.paint_queue_cover(ui, cover, song, false, p);
            text.min.x = cover.right() + 12.0;
        }
        // Las barras y la duración, a la derecha.
        let meter = egui::pos2(row.right() - 18.0, row.center().y);
        if self.is_playing() {
            paint_playing(ui, meter, p.accent);
        } else {
            paint_icon(ui.painter(), meter, Icon::Wave, p.muted);
        }
        text.max.x = row.right() - 40.0;
        if song.duration > 0.0 {
            let time = text.with_min_x(text.max.x - 44.0);
            text_in(ui, time, &fmt_time(song.duration), body(12.5), p.muted, Align::Max);
            text.max.x -= 52.0;
        }
        let (above, below) = text.split_top_bottom_at_y(text.center().y);
        text_in(ui, above.with_min_y(above.bottom() - 22.0), &song.title, body(15.0), p.mark, Align::Min);
        text_in(ui, below.with_max_y(below.top() + 20.0), song.artist_label(), body(12.5), p.muted, Align::Min);
    }

    /// Carátula de la cola con la forma elegida en `rect`. `large` la deja llenar
    /// el espacio si es cuadrada; si no, va arriba y centrada. Devuelve lo que ocupa.
    fn paint_queue_cover(&mut self, ui: &Ui, rect: Rect, song: &Song, large: bool, p: &Palette) -> Rect {
        let style = self.prefs.queue_cover;
        let key = song.art.as_deref();
        if style == CoverStyle::Square || (large && style == CoverStyle::None) {
            let radius = if large { 10 } else { 6 };
            paint_art(ui, rect, key, radius, &mut self.art, p);
            return rect;
        }
        // El casete es más ancho que alto; las demás, cuadradas.
        let width = if style == CoverStyle::Cassette {
            rect.width().min(rect.height() / 0.64)
        } else {
            rect.width().min(rect.height())
        };
        let height = cover_height(style, width);
        let shape = if large {
            Rect::from_min_size(egui::pos2(rect.center().x - width / 2.0, rect.top()), vec2(width, height))
        } else {
            Rect::from_center_size(rect.center(), vec2(width, height))
        };
        // El casete se pinta abajo de un cuadrado de su ancho.
        let square = Rect::from_min_max(egui::pos2(shape.left(), shape.bottom() - width), shape.max);
        paint_scene_cover(ui, square, key, style, &song.album, self.disc_angle, 1.0, &mut self.art, p);
        shape
    }

    fn draw_queue_menu(&mut self, ui: &mut Ui, p: &Palette) {
        menu_note(ui, "Guardar la cola como lista", p);
        let save = name_field(ui, &mut self.list_name, "Guardar", false, p);
        if save && !self.list_name.trim().is_empty() {
            self.save_queue();
            ui.close();
        }
        let count = self.queue.upcoming().len();
        if count == 0 {
            return;
        }
        ui.add_space(4.0);
        menu_line(ui, p);
        if menu_item(ui, "Vaciar lo que sigue", false, p) {
            let undo = Undo::Queue(self.queue.snapshot());
            self.queue.set_upcoming(Vec::new());
            self.queue_changed();
            self.notify_undo(format!("Se quitaron {}.", song_count(count)), undo);
            ui.close();
        }
    }

    fn draw_recents(&mut self, ui: &mut Ui, p: &Palette) {
        if self.recents.is_empty() {
            empty(ui, "Lo que escuches aparece aquí.", p);
            return;
        }
        let current = self.current_id();
        let list = SongList {
            id: "recents",
            songs: &self.recents,
            current_id: current.as_deref(),
            split: None,
            queue: false,
        };
        if let Some(action) = song_list(ui, list, &mut self.art, p) {
            self.on_song(action, self.recents.clone());
        }
    }
}
