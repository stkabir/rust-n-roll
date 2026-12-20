//! Lista de canciones compartida por la biblioteca, la búsqueda y la cola.

use eframe::egui::{
    self, pos2, vec2, Align, Popup, Rect, Response, Sense, Stroke, StrokeKind, Ui,
};

use super::theme::{body, Palette};
use super::widgets::{
    action_at, describe, fmt_time, menu, menu_item, menu_line, menu_note, paint_icon_scaled, paint_playing, row_action, scroll_rows, text_in, Icon, CAPTION,
};
use crate::app::{song_count, RnrApp};
use crate::art::ArtCache;
use crate::song::{Song, UNKNOWN};

pub const HEIGHT: f32 = 52.0;
/// Portada de las canciones favoritas: un corazón con los colores del tema.
pub const LIKED_ART: &str = "liked";

pub enum SongAction {
    Play(usize),
    PlayNext(usize),
    Add(usize),
    /// Elegir una lista para agregarla.
    AddToList(usize),
    OpenAlbum(usize),
    OpenArtist(usize),
    Remove(usize),
    Move(usize, usize),
}

/// Dónde se muestra una canción: cambia lo que se puede hacer con ella.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    Library,
    Queue,
    /// Lista guardada en este equipo.
    List,
}

pub struct SongList<'a> {
    pub id: &'a str,
    pub songs: &'a [Song],
    /// Canción que se marca como actual.
    pub current_id: Option<&'a str>,
    /// Encabezado que va antes de la canción con ese índice.
    pub split: Option<(usize, &'a str)>,
    /// Es lo que sigue en la cola: se puede ordenar arrastrando y quitar canciones.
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
        let current = list.current_id == Some(song.id.as_str());
        let end = if song.duration > 0.0 { fmt_time(song.duration) } else { String::new() };
        let sense = if list.queue { Sense::click_and_drag() } else { Sense::click() };
        let key = song.art.as_deref();
        let (title, artist) = (&song.title, song.artist_label());
        let response = media_row(ui, key, title, artist, &end, current, current, sense, art, p);

        let place = if list.queue { Place::Queue } else { Place::Library };
        if let Some(chosen) = song_actions(ui, &response, song, i, place, p) {
            action = Some(chosen);
        }
        if list.queue && let Some(moved) = drag_song(ui, &response, Place::Queue, i, p) {
            action = Some(moved);
        }
    });
    action
}

/// Permite ordenar arrastrando. Solo acepta canciones del mismo lugar.
pub fn drag_song(ui: &Ui, response: &Response, place: Place, i: usize, p: &Palette) -> Option<SongAction> {
    response.dnd_set_drag_payload((place, i));
    if let Some(from) = response.dnd_hover_payload::<(Place, usize)>()
        && from.0 == place
    {
        let rect = response.rect;
        let y = if from.1 < i { rect.bottom() } else { rect.top() };
        let line = [pos2(rect.left(), y), pos2(rect.right(), y)];
        ui.painter().line_segment(line, Stroke::new(2.0, p.accent));
    }
    response
        .dnd_release_payload::<(Place, usize)>()
        .filter(|from| from.0 == place && from.1 != i)
        .map(|from| SongAction::Move(from.1, i))
}

/// Clic, botón de la fila y menú contextual de una canción.
pub fn song_actions(
    ui: &Ui,
    response: &Response,
    song: &Song,
    i: usize,
    place: Place,
    p: &Palette,
) -> Option<SongAction> {
    let queue = place == Place::Queue;
    let (icon, label) =
        if queue { (Icon::Close, "Quitar de la cola") } else { (Icon::Plus, "Agregar a la cola") };
    let action = song_click(response, song, i, place, p);
    if row_action(ui, response, 82.0, icon, label, p) {
        return Some(if queue { SongAction::Remove(i) } else { SongAction::Add(i) });
    }
    action
}

/// Clic, botón y menú contextual de una canción en cuadrícula.
pub fn card_actions(
    ui: &Ui,
    response: &Response,
    song: &Song,
    i: usize,
    place: Place,
    p: &Palette,
) -> Option<SongAction> {
    let action = song_click(response, song, i, place, p);
    let corner = response.rect.right_top() + vec2(-21.0, 21.0);
    if action_at(ui, response, corner, Icon::Plus, "Agregar a la cola", p) {
        return Some(SongAction::Add(i));
    }
    action
}

fn song_click(
    response: &Response,
    song: &Song,
    i: usize,
    place: Place,
    p: &Palette,
) -> Option<SongAction> {
    let mut action = response.clicked().then_some(SongAction::Play(i));
    menu(Popup::context_menu(response), 190.0, p, |ui| {
        if let Some(chosen) = song_menu(ui, song, i, place, p) {
            action = Some(chosen);
        }
    });
    action
}

fn song_menu(ui: &mut Ui, song: &Song, i: usize, place: Place, p: &Palette) -> Option<SongAction> {
    let mut action = None;
    if menu_item(ui, "Reproducir", false, p) {
        action = Some(SongAction::Play(i));
    }
    if place != Place::Queue {
        if menu_item(ui, "Reproducir después", false, p) {
            action = Some(SongAction::PlayNext(i));
        }
        if menu_item(ui, "Agregar a la cola", false, p) {
            action = Some(SongAction::Add(i));
        }
    }
    if menu_item(ui, "Agregar a una lista…", false, p) {
        action = Some(SongAction::AddToList(i));
    }
    if place == Place::List && menu_item(ui, "Quitar de la lista", false, p) {
        action = Some(SongAction::Remove(i));
    }
    if !song.album.is_empty() && song.album != UNKNOWN && menu_item(ui, "Ver álbum", false, p) {
        action = Some(SongAction::OpenAlbum(i));
    }
    if song.is_spotify() && menu_item(ui, "Ver artista", false, p) {
        action = Some(SongAction::OpenArtist(i));
    }
    if let Some(url) = song.web_url() {
        if menu_item(ui, "Abrir en Spotify", false, p) {
            let _ = webbrowser::open(&url);
        }
        if menu_item(ui, "Copiar enlace", false, p) {
            ui.ctx().copy_text(url);
        }
    }
    if menu_item(ui, "Copiar título y artista", false, p) {
        let text = match song.artist_label() {
            "" => song.title.clone(),
            artist => format!("{artist} - {}", song.title),
        };
        ui.ctx().copy_text(text);
    }
    if let Some(quality) = &song.quality {
        menu_line(ui, p);
        menu_note(ui, quality, p);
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
    playing: bool,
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
    let mut content = rect;
    if !end.is_empty() {
        let end_rect = rect.with_min_x(rect.right() - 56.0).with_max_x(rect.right() - 12.0);
        text_in(ui, end_rect, end, body(13.0), p.muted, Align::Max);
        content.max.x -= 56.0;
    }
    paint_media(ui, content, art_key, title, detail, current, playing, art, p);
    describe(&response, title);
    response
}

/// Tarjeta de la cuadrícula: portada cuadrada y dos líneas de texto.
pub fn media_card(
    ui: &mut Ui,
    width: f32,
    art_key: Option<&str>,
    title: &str,
    detail: &str,
    current: bool,
    playing: bool,
    art: &mut ArtCache,
    p: &Palette,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, width + CAPTION), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let cover = rect.with_max_y(rect.top() + width);
    paint_cover(ui, cover, art_key, art, p);
    if response.contains_pointer() || response.has_focus() || current {
        ui.painter().rect_stroke(cover, 6.0, Stroke::new(2.0, p.accent), StrokeKind::Inside);
    }
    if playing {
        let badge = Rect::from_center_size(cover.left_top() + vec2(24.0, 24.0), vec2(32.0, 32.0));
        ui.painter().rect_filled(badge, 6.0, p.accent.gamma_multiply(0.85));
        paint_playing(ui, badge.center(), p.on_accent);
    }
    let color = if current || playing { p.mark } else { p.ink };
    let above = Rect::from_min_size(cover.left_bottom() + vec2(0.0, 4.0), vec2(width, 20.0));
    text_in(ui, above, title, body(14.0), color, Align::Min);
    text_in(ui, above.translate(vec2(0.0, 18.0)), detail, body(12.5), p.muted, Align::Min);
    describe(&response, title);
    response
}

/// Portada y dos líneas de texto. `current` resalta el título; `playing`
/// además pone las barras sobre la portada.
pub fn paint_media(
    ui: &Ui,
    rect: Rect,
    art_key: Option<&str>,
    title: &str,
    detail: &str,
    current: bool,
    playing: bool,
    art: &mut ArtCache,
    p: &Palette,
) {
    let cover = Rect::from_center_size(rect.left_center() + vec2(26.0, 0.0), vec2(40.0, 40.0));
    paint_cover(ui, cover, art_key, art, p);
    let current = current || playing;
    if playing {
        ui.painter().rect_filled(cover, 6.0, p.accent.gamma_multiply(0.85));
        paint_playing(ui, cover.center(), p.on_accent);
    }
    let color = if current { p.mark } else { p.ink };
    let text = rect.with_min_x(cover.right() + 12.0).with_max_x(rect.right() - 12.0);
    if detail.is_empty() {
        text_in(ui, text, title, body(14.0), color, Align::Min);
    } else {
        let (above, below) = text.split_top_bottom_at_y(text.center().y);
        text_in(ui, above.with_min_y(above.bottom() - 20.0), title, body(14.0), color, Align::Min);
        text_in(ui, below.with_max_y(below.top() + 18.0), detail, body(12.5), p.muted, Align::Min);
    }
}

pub fn paint_cover(ui: &Ui, rect: Rect, key: Option<&str>, art: &mut ArtCache, p: &Palette) {
    let texture = key.filter(|key| *key != LIKED_ART).and_then(|key| art.get(key));
    paint_texture(ui, rect, key, texture, 6, p);
}

/// Portada grande, recortada si `rect` no es cuadrado.
pub fn paint_art(
    ui: &Ui,
    rect: Rect,
    key: Option<&str>,
    radius: u8,
    art: &mut ArtCache,
    p: &Palette,
) {
    let texture = key.filter(|key| *key != LIKED_ART).and_then(|key| art.get_large(key));
    paint_texture(ui, rect, key, texture, radius, p);
}

fn paint_texture(
    ui: &Ui,
    rect: Rect,
    key: Option<&str>,
    texture: Option<egui::TextureHandle>,
    radius: u8,
    p: &Palette,
) {
    if let Some(texture) = texture {
        let cut = (1.0 - rect.height() / rect.width()).max(0.0) / 2.0;
        let uv = Rect::from_min_max(pos2(0.0, cut), pos2(1.0, 1.0 - cut));
        egui::Image::new(&texture).uv(uv).corner_radius(radius).paint_at(ui, rect);
        return;
    }
    let liked = key == Some(LIKED_ART);
    let (fill, icon, color) =
        if liked { (p.accent, Icon::HeartFull, p.on_accent) } else { (p.raised, Icon::Wave, p.muted) };
    ui.painter().rect_filled(rect, radius, fill);
    // Los iconos miden unos 18 px; aquí crecen con la portada.
    paint_icon_scaled(ui.painter(), rect.center(), icon, color, (rect.width().min(rect.height()) / 46.0).max(1.0));
}

impl RnrApp {
    /// Ejecuta lo que se eligió en una lista con estas canciones.
    pub(super) fn on_song(&mut self, action: SongAction, songs: Vec<Song>) {
        match action {
            SongAction::Play(i) => self.play_list(songs, i),
            SongAction::PlayNext(i) => {
                self.notify(format!("\"{}\" sigue en la cola.", songs[i].title));
                self.queue.add_next(songs[i].clone());
                self.queue_changed();
            }
            SongAction::Add(i) => {
                self.notify(format!("\"{}\" se agregó a la cola.", songs[i].title));
                self.queue.add(vec![songs[i].clone()]);
                self.queue_changed();
            }
            SongAction::AddToList(i) => self.pick_playlist(vec![songs[i].clone()]),
            SongAction::OpenAlbum(i) => self.open_album_of(&songs[i]),
            SongAction::OpenArtist(i) => self.open_artist_of(&songs[i]),
            SongAction::Remove(i) => {
                self.queue.remove(i);
                self.queue_changed();
            }
            SongAction::Move(from, to) => {
                self.queue.move_to(from, to);
                self.queue_changed();
            }
        }
    }

    pub(super) fn add_all(&mut self, songs: Vec<Song>) {
        self.notify(format!("{} en la cola.", song_count(songs.len())));
        self.queue.add(songs);
        self.queue_changed();
    }
}
