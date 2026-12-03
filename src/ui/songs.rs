//! Lista de canciones compartida por la biblioteca, la búsqueda y la cola.

use eframe::egui::{
    self, pos2, vec2, Align, Color32, Popup, Rect, Response, Sense, Stroke, StrokeKind, Ui,
};

use super::theme::{body, Palette, PINK};
use super::widgets::{
    describe, fmt_time, paint_icon, row_action, scroll_rows, text_in, Icon,
};
use crate::app::{song_count, RnrApp};
use crate::art::ArtCache;
use crate::song::{Song, UNKNOWN};

pub const HEIGHT: f32 = 52.0;

pub enum SongAction {
    Play(usize),
    PlayNext(usize),
    Add(usize),
    OpenAlbum(usize),
    Remove(usize),
    Move(usize, usize),
}

pub struct SongList<'a> {
    pub id: &'a str,
    pub songs: &'a [Song],
    /// Canción que se marca como actual, por posición o por identidad.
    pub current_index: Option<usize>,
    pub current_id: Option<&'a str>,
    /// Encabezado que va antes de la canción con ese índice.
    pub split: Option<(usize, &'a str)>,
    /// Es la cola: se puede ordenar arrastrando y quitar canciones.
    pub queue: bool,
}

pub fn song_list(ui: &mut Ui, list: SongList, art: &mut ArtCache, p: &Palette) -> Option<SongAction> {
    let mut action = None;
    let split = list.split.filter(|(at, _)| *at < list.songs.len());
    let count = list.songs.len() + usize::from(split.is_some());
    scroll_rows(ui, list.id, HEIGHT, count, |ui, row| {
        let mut i = row;
        if let Some((at, title)) = split {
            if row == at {
                let size = vec2(ui.available_width(), HEIGHT);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let rect = rect.with_min_y(rect.top() + 20.0);
                text_in(ui, rect, title, body(13.0), p.muted, Align::Min);
                return;
            }
            i -= usize::from(row > at);
        }
        let song = &list.songs[i];
        let current = list.current_index == Some(i) || list.current_id == Some(song.id.as_str());
        let end = if song.duration > 0.0 { fmt_time(song.duration) } else { String::new() };
        let sense = if list.queue { Sense::click_and_drag() } else { Sense::click() };
        let key = song.art.as_deref();
        let response = media_row(ui, key, &song.title, song.artist_label(), &end, current, sense, art, p);

        let (icon, label) = if list.queue {
            (Icon::Close, "Quitar de la cola")
        } else {
            (Icon::Plus, "Agregar a la cola")
        };
        let clicked_action = !(list.queue && current) && row_action(ui, &response, icon, label, p);
        if clicked_action {
            action = Some(if list.queue { SongAction::Remove(i) } else { SongAction::Add(i) });
        } else if response.clicked() {
            action = Some(SongAction::Play(i));
        }
        if list.queue {
            response.dnd_set_drag_payload(i);
            if let Some(from) = response.dnd_hover_payload::<usize>() {
                let rect = response.rect;
                let y = if *from < i { rect.bottom() } else { rect.top() };
                let line = [pos2(rect.left(), y), pos2(rect.right(), y)];
                ui.painter().line_segment(line, Stroke::new(2.0, p.accent));
            }
            if let Some(from) = response.dnd_release_payload::<usize>() {
                action = Some(SongAction::Move(*from, i));
            }
        }
        Popup::context_menu(&response).show(|ui| {
            if let Some(chosen) = song_menu(ui, song, i, list.queue, p) {
                action = Some(chosen);
            }
        });
    });
    action
}

fn song_menu(ui: &mut Ui, song: &Song, i: usize, queue: bool, p: &Palette) -> Option<SongAction> {
    let mut action = None;
    ui.set_min_width(190.0);
    if ui.button("Reproducir").clicked() {
        action = Some(SongAction::Play(i));
    }
    if !queue {
        if ui.button("Reproducir después").clicked() {
            action = Some(SongAction::PlayNext(i));
        }
        if ui.button("Agregar a la cola").clicked() {
            action = Some(SongAction::Add(i));
        }
    }
    if !song.album.is_empty() && song.album != UNKNOWN && ui.button("Ver álbum").clicked() {
        action = Some(SongAction::OpenAlbum(i));
    }
    if let Some(url) = song.web_url()
        && ui.button("Abrir en Spotify").clicked()
    {
        let _ = webbrowser::open(&url);
    }
    if let Some(quality) = &song.quality {
        ui.separator();
        ui.colored_label(p.muted, quality);
    }
    action
}

/// Fila con portada, dos líneas de texto y un dato corto a la derecha.
pub fn media_row(
    ui: &mut Ui,
    art_key: Option<&str>,
    title: &str,
    detail: &str,
    end: &str,
    current: bool,
    sense: Sense,
    art: &mut ArtCache,
    p: &Palette,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), sense);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    if response.contains_pointer() {
        ui.painter().rect_filled(rect, 8.0, p.raised);
    }
    if response.has_focus() {
        let stroke = Stroke::new(1.5, p.accent);
        ui.painter().rect_stroke(rect, 6.0, stroke, StrokeKind::Inside);
    }
    let cover = Rect::from_center_size(rect.left_center() + vec2(26.0, 0.0), vec2(40.0, 40.0));
    paint_cover(ui, cover, art_key, art, p);
    if current {
        ui.painter().rect_filled(cover, 6.0, Color32::from_black_alpha(150));
        paint_icon(ui.painter(), cover.center(), Icon::Wave, PINK);
    }

    let title_color = if current { p.live } else { p.ink };
    let mut text = rect.with_min_x(cover.right() + 12.0);
    text.max.x -= 12.0;
    if !end.is_empty() {
        let end_rect = text.with_min_x(text.right() - 44.0);
        text_in(ui, end_rect, end, body(13.0), p.muted, Align::Max);
        text.max.x -= 56.0;
    }
    if detail.is_empty() {
        text_in(ui, text, title, body(14.0), title_color, Align::Min);
    } else {
        let (above, below) = text.split_top_bottom_at_y(text.center().y);
        text_in(ui, above.with_min_y(above.bottom() - 20.0), title, body(14.0), title_color, Align::Min);
        text_in(ui, below.with_max_y(below.top() + 18.0), detail, body(12.5), p.muted, Align::Min);
    }
    describe(&response, title);
    response
}

pub fn paint_cover(ui: &Ui, rect: Rect, key: Option<&str>, art: &mut ArtCache, p: &Palette) {
    match key.and_then(|key| art.get(key)) {
        Some(texture) => egui::Image::new(&texture).corner_radius(6).paint_at(ui, rect),
        None => {
            ui.painter().rect_filled(rect, 6.0, p.raised);
            paint_icon(ui.painter(), rect.center(), Icon::Wave, p.muted);
        }
    }
}

impl RnrApp {
    /// Ejecuta lo que se eligió en una lista con estas canciones.
    pub(super) fn on_song(&mut self, action: SongAction, songs: Vec<Song>) {
        match action {
            SongAction::Play(i) => self.play_list(songs, i),
            SongAction::PlayNext(i) => {
                self.notify(format!("\"{}\" sigue en la cola.", songs[i].title));
                self.queue.add_next(songs[i].clone());
            }
            SongAction::Add(i) => {
                self.notify(format!("\"{}\" se agregó a la cola.", songs[i].title));
                self.queue.add(vec![songs[i].clone()]);
            }
            SongAction::OpenAlbum(i) => self.open_album_of(&songs[i]),
            SongAction::Remove(i) => self.queue.remove(i),
            SongAction::Move(from, to) => self.queue.move_to(from, to),
        }
    }

    pub(super) fn add_all(&mut self, songs: Vec<Song>) {
        self.notify(format!("{} en la cola.", song_count(songs.len())));
        self.queue.add(songs);
    }
}
