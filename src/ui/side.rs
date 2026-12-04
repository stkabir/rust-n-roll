//! Columna derecha: cola, recientes y letra.

use eframe::egui::{
    self, vec2, Align, Layout, Popup, PopupCloseBehavior, Rect, Sense, Ui,
};

use super::songs::{paint_art, song_list, SongAction, SongList};
use super::lists::name_field;
use super::theme::{body, display, Palette};
use super::widgets::{chip, empty, icon_button, menu, menu_item, menu_line, menu_note, text_in, Icon};
use crate::app::{song_count, RnrApp, Side, Undo};
use crate::lyrics;

/// Margen a los lados de la columna derecha.
pub const SIDE_MARGIN: f32 = 14.0;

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
        // Sobresale de la lista, con un margen chico. Si hay poca altura, se recorta.
        const INSET: f32 = 8.0;
        let space = ui.available_rect_before_wrap();
        let width = space.width() + 2.0 * (SIDE_MARGIN - INSET);
        let share = if space.height() < 420.0 { 0.3 } else { 0.52 };
        let height = width.min(space.height() * share).round();
        let corner = space.min - vec2(SIDE_MARGIN - INSET, 0.0);
        let cover = Rect::from_min_size(corner, vec2(width, height));
        paint_art(ui, cover, song.art.as_deref(), 10, &mut self.art, p);
        let text = space.with_min_y(cover.bottom() + 10.0);
        let line = text.with_max_y(text.top() + 24.0);
        text_in(ui, line, &song.title, display(18.0), p.mark, Align::Min);
        let line = line.translate(vec2(0.0, 23.0)).with_max_y(line.bottom() + 20.0);
        text_in(ui, line, song.artist_label(), body(13.5), p.muted, Align::Min);
        ui.add_space(height + 60.0);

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
            Some(SongAction::Remove(i)) => self.queue.remove(first + i),
            Some(SongAction::Move(from, to)) => self.queue.move_to(first + from, first + to),
            Some(action) => self.on_song(action, self.queue.upcoming().to_vec()),
            None => {}
        }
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

    fn draw_lyrics(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(song) = self.queue.current().cloned() else {
            empty(ui, "Pon una canción para ver su letra.", p);
            return;
        };
        let lines = match self.lyrics.get(&song) {
            lyrics::State::Ready(lines) => lines.clone(),
            lyrics::State::Loading => return empty(ui, "Buscando la letra…", p),
            lyrics::State::Instrumental => return empty(ui, "Esta canción es instrumental.", p),
            lyrics::State::Missing => return empty(ui, "No hay letra para esta canción.", p),
            lyrics::State::Failed => {
                empty(ui, "No se pudo buscar la letra.", p);
                if ui.vertical_centered(|ui| ui.button("Reintentar").clicked()).inner {
                    self.lyrics.retry();
                }
                return;
            }
        };
        let current = lyrics::current(&lines, self.position_secs());
        let mut seek = None;
        egui::ScrollArea::vertical().id_salt(("lyrics", &song.id)).auto_shrink(false).show(ui, |ui| {
            for (i, line) in lines.iter().enumerate() {
                let color = if Some(i) == current { p.mark } else { p.muted };
                let text = if line.text.is_empty() { "♪" } else { &line.text };
                let text = egui::RichText::new(text).font(display(17.0)).color(color);
                let sense = if line.at.is_some() { Sense::click() } else { Sense::hover() };
                let response = ui.add(egui::Label::new(text).wrap().selectable(false).sense(sense));
                if response.clicked() {
                    seek = line.at;
                }
                // Seguir la letra solo al cambiar de línea, para poder leer adelante.
                let key = egui::Id::unique("lyrics-line");
                if Some(i) == current
                    && ui.data(|d| d.get_temp::<usize>(key)) != Some(i)
                {
                    ui.data_mut(|d| d.insert_temp(key, i));
                    response.scroll_to_me(Some(Align::Center));
                }
            }
        });
        if let Some(secs) = seek {
            self.seek(secs);
        }
    }
}
