//! Lista de canciones compartida por la biblioteca, la búsqueda y la cola.

use eframe::egui::{
    self, pos2, vec2, Align, Color32, Popup, Rect, Response, Sense, Stroke, StrokeKind, Ui,
};

use super::theme::{body, hand, Palette};
use super::widgets::{
    action_at, describe, fmt_time, menu, menu_item, menu_line, menu_note, paint_icon_scaled, paint_playing, row_action, scroll_rows, text_in, Icon, CAPTION,
};
use crate::app::{song_count, RnrApp};
use crate::art::ArtCache;
use crate::config::CoverStyle;
use crate::song::{Song, UNKNOWN};
use crate::text;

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
    /// Cambiar las etiquetas del archivo.
    EditTags(usize),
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
        if queue { (Icon::Close, "Quitar de la cola") } else { (Icon::Plus, text::PLAY_NEXT) };
    let action = song_click(response, song, i, place, p);
    if row_action(ui, response, 82.0, icon, label, p) {
        return Some(if queue { SongAction::Remove(i) } else { SongAction::PlayNext(i) });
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
    if action_at(ui, response, corner, Icon::Plus, text::PLAY_NEXT, p) {
        return Some(SongAction::PlayNext(i));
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
        if menu_item(ui, text::PLAY_NEXT, false, p) {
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
    if !song.is_spotify() && menu_item(ui, "Editar información…", false, p) {
        action = Some(SongAction::EditTags(i));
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

/// Carátula sobre el visor con la forma elegida. `angle` gira el CD y el
/// vinilo; `alpha` la funde con el título.
#[allow(clippy::too_many_arguments)]
pub fn paint_scene_cover(
    ui: &Ui,
    rect: Rect,
    key: Option<&str>,
    style: CoverStyle,
    album: &str,
    angle: f32,
    alpha: f32,
    art: &mut ArtCache,
    p: &Palette,
) {
    let texture = key.filter(|key| *key != LIKED_ART).and_then(|key| art.get_large(key));
    let tint = Color32::WHITE.gamma_multiply(alpha);
    let painter = ui.painter();
    let (center, r) = (rect.center(), rect.width().min(rect.height()) / 2.0);
    match style {
        CoverStyle::None => {}
        CoverStyle::Square => match texture {
            Some(texture) => {
                egui::Image::new(&texture).corner_radius(8).tint(tint).paint_at(ui, rect);
            }
            None => {
                painter.rect_filled(rect, 8, p.raised.gamma_multiply(alpha));
                let scale = (rect.width() / 46.0).max(1.0);
                paint_icon_scaled(painter, center, Icon::Wave, p.muted.gamma_multiply(alpha), scale);
            }
        },
        CoverStyle::Cd => {
            let fade = |c: Color32| c.gamma_multiply(alpha);
            let line = |radius: f32, width: f32, color: Color32| {
                painter.circle_stroke(center, radius, Stroke::new(width.max(1.0), fade(color)));
            };
            paint_disc(painter, center, r, texture.as_ref(), angle, tint, fade(p.raised));
            // Guía externa: el canto plateado, fuera de la zona grabada.
            line(r * 0.975, r * 0.05, Color32::from_rgba_unmultiplied(205, 208, 214, 150));
            line(r * 0.95, 1.0, Color32::from_black_alpha(70));
            line(r - 0.5, 1.0, Color32::from_white_alpha(110));
            // Guía interna: el anillo de espejo donde empieza la grabación.
            line(r * 0.345, r * 0.09, Color32::from_rgba_unmultiplied(190, 194, 200, 200));
            line(r * 0.39, 1.0, Color32::from_black_alpha(80));
            line(r * 0.30, 1.0, Color32::from_white_alpha(140));
            // Centro de plástico transparente, el anillo de apilado y el agujero.
            painter.circle_filled(center, r * 0.30, fade(Color32::from_white_alpha(80)));
            line(r * 0.22, (r * 0.03).max(1.0), Color32::from_white_alpha(60));
            painter.circle_filled(center, r * 0.14, fade(Color32::from_black_alpha(230)));
            line(r * 0.14, 1.0, Color32::from_white_alpha(120));
            paint_sheen(painter, center, r * 0.68, r * 0.5, alpha);
        }
        CoverStyle::Vinyl => {
            let ring = |radius: f32, width: f32, gray: u8| {
                let stroke = Stroke::new(width.max(0.6), Color32::from_gray(gray).gamma_multiply(alpha));
                painter.circle_stroke(center, r * radius, stroke);
            };
            painter.circle_filled(center, r, Color32::from_gray(12).gamma_multiply(alpha));
            // Surcos finos, de grosor y tono variados, como la luz los toma.
            for i in 0..20 {
                let gray = [26, 34, 22, 40, 30][i % 5];
                let width = [0.7, 1.0, 0.6, 1.3, 0.8][(i * 3) % 5];
                ring(0.5 + 0.021 * i as f32, width, gray);
            }
            // Bandas anchas y más claras, donde el surco brilla más.
            for (radius, width) in [(0.58, 0.035), (0.7, 0.05), (0.84, 0.04)] {
                ring(radius, r * width, 30);
            }
            // Separaciones entre canciones: lisas y oscuras, con un filo que brilla.
            for radius in [0.63, 0.765, 0.885] {
                ring(radius, r * 0.018, 6);
                ring(radius + 0.012, 1.0, 72);
            }
            // Borde liso de entrada, con el labio levantado, y la zona lisa del final.
            ring(0.955, r * 0.04, 18);
            ring(0.985, 1.2, 80);
            ring(1.0 - 0.5 / r, 1.0, 44);
            ring(0.46, r * 0.06, 16);
            ring(0.495, 1.0, 58);
            paint_disc(painter, center, r * 0.42, texture.as_ref(), angle, tint, p.accent.gamma_multiply(alpha));
            painter.circle_filled(center, r * 0.045, Color32::from_gray(10).gamma_multiply(alpha));
            paint_sheen(painter, center, r * 0.74, r * 0.36, alpha);
        }
        CoverStyle::Cassette => {
            let height = cover_height(style, rect.width());
            let body = Rect::from_min_max(pos2(rect.left(), rect.bottom() - height), rect.right_bottom());
            paint_cassette(ui, body, texture.as_ref(), album, angle, alpha, p);
        }
        CoverStyle::CdCase => paint_cd_case(ui, rect, texture.as_ref(), alpha, p),
    }
}

/// Alto de la carátula para un ancho dado: el casete es más ancho que alto; las
/// demás, cuadradas.
pub fn cover_height(style: CoverStyle, width: f32) -> f32 {
    if style == CoverStyle::Cassette { (width * 0.64).round() } else { width }
}

/// La portada recortada para llenar `rect`, con `tint`. Sin textura, `fill`.
fn paint_label(ui: &Ui, rect: Rect, texture: Option<&egui::TextureHandle>, radius: f32, tint: Color32, fill: Color32) {
    let Some(texture) = texture else {
        ui.painter().rect_filled(rect, radius, fill);
        return;
    };
    let (w, h) = (rect.width(), rect.height());
    let uv = if w >= h {
        let cut = (1.0 - h / w) / 2.0;
        Rect::from_min_max(pos2(0.0, cut), pos2(1.0, 1.0 - cut))
    } else {
        let cut = (1.0 - w / h) / 2.0;
        Rect::from_min_max(pos2(cut, 0.0), pos2(1.0 - cut, 1.0))
    };
    egui::Image::new(texture).uv(uv).corner_radius(radius).tint(tint).paint_at(ui, rect);
}

/// Casete: la portada es la etiqueta, con una cinta escrita a mano con el
/// álbum, y los carretes giran con `angle`.
fn paint_cassette(
    ui: &Ui,
    body: Rect,
    texture: Option<&egui::TextureHandle>,
    album: &str,
    angle: f32,
    alpha: f32,
    p: &Palette,
) {
    let painter = ui.painter();
    let fade = |c: Color32| c.gamma_multiply(alpha);
    let (w, h) = (body.width(), body.height());
    let at = |x: f32, y: f32| body.min + vec2(w * x, h * y);
    painter.rect_filled(body, w * 0.03, fade(Color32::from_gray(30)));
    painter.rect_stroke(body, w * 0.03, Stroke::new(1.0, fade(Color32::from_black_alpha(160))), StrokeKind::Inside);
    // La etiqueta, con la portada: casi de orilla a orilla.
    let label = Rect::from_min_max(at(0.045, 0.06), at(0.955, 0.7));
    let tint = Color32::WHITE.gamma_multiply(alpha);
    paint_label(ui, label, texture, w * 0.015, tint, fade(p.raised));
    // Un pedazo de cinta de papel, un poco chueco, con el álbum a mano.
    let tape = Rect::from_min_max(at(0.1, 0.1), at(0.9, 0.27));
    let tilt = h * 0.012;
    let paper = vec![
        tape.left_top() + vec2(0.0, tilt),
        tape.right_top() - vec2(0.0, tilt),
        tape.right_bottom() - vec2(0.0, tilt),
        tape.left_bottom() + vec2(0.0, tilt),
    ];
    painter.add(egui::Shape::convex_polygon(paper, fade(Color32::from_rgb(244, 238, 222)), Stroke::NONE));
    let size = (tape.height() * 0.78).min(22.0);
    if size >= 6.0 && !album.is_empty() {
        let ink = fade(Color32::from_rgb(28, 40, 96));
        let mut galley = painter.layout_no_wrap(album.to_owned(), hand(size), ink);
        // Si no cabe, más chica.
        let room = tape.width() * 0.9;
        if galley.size().x > room {
            let smaller = (size * room / galley.size().x).max(6.0);
            galley = painter.layout_no_wrap(album.to_owned(), hand(smaller), ink);
        }
        let clip = painter.with_clip_rect(tape.intersect(painter.clip_rect()));
        let pos = tape.center() - galley.size() / 2.0;
        let text = egui::epaint::TextShape::new(pos, galley, ink).with_angle_and_anchor(-0.025, egui::Align2::LEFT_TOP);
        clip.add(text);
    }
    // La ventana con la cinta y los carretes.
    let window = Rect::from_center_size(at(0.5, 0.49), vec2(w * 0.56, h * 0.23));
    painter.rect_filled(window, window.height() / 2.0, fade(Color32::from_gray(38)));
    painter.rect_stroke(window, window.height() / 2.0, Stroke::new(1.0, fade(Color32::from_black_alpha(160))), StrokeKind::Inside);
    let middle = Rect::from_center_size(window.center(), vec2(w * 0.16, window.height() * 0.7));
    painter.rect_filled(middle, 1.0, fade(Color32::from_black_alpha(220)));
    painter.rect_filled(middle.shrink2(vec2(middle.width() * 0.2, 0.0)).with_max_x(middle.center().x), 0.0, fade(Color32::from_rgb(58, 40, 30)));
    let reel = h * 0.085;
    for dx in [-0.18, 0.18] {
        let c = pos2(window.center().x + w * dx, window.center().y);
        painter.circle_filled(c, reel, fade(Color32::from_gray(232)));
        painter.circle_stroke(c, reel, Stroke::new(1.0, fade(Color32::from_black_alpha(150))));
        painter.circle_filled(c, reel * 0.5, fade(Color32::from_gray(24)));
        // Dientes que giran.
        let tooth = Stroke::new((reel * 0.18).max(1.0), fade(Color32::from_gray(232)));
        for i in 0..6 {
            let t = angle * 2.0 + i as f32 * std::f32::consts::TAU / 6.0;
            let dir = vec2(t.cos(), t.sin());
            painter.line_segment([c + dir * reel * 0.3, c + dir * reel * 0.5], tooth);
        }
    }
    // La parte de abajo, por donde corre la cinta.
    let (top, bottom) = (body.bottom() - h * 0.22, body.bottom());
    let (half_top, half_bottom) = (w * 0.3, w * 0.35);
    let cx = body.center().x;
    let base = vec![
        pos2(cx - half_top, top),
        pos2(cx + half_top, top),
        pos2(cx + half_bottom, bottom),
        pos2(cx - half_bottom, bottom),
    ];
    let edge = Stroke::new(1.0, fade(Color32::from_black_alpha(150)));
    painter.add(egui::Shape::convex_polygon(base, fade(Color32::from_gray(40)), edge));
    for dx in [-0.2, -0.08, 0.08, 0.2] {
        let c = pos2(cx + w * dx, body.bottom() - h * 0.08);
        painter.circle_filled(c, (w * 0.017).max(1.0), fade(Color32::from_gray(10)));
    }
    // Tornillos: las cuatro esquinas y uno al centro, abajo.
    let screw = (w * 0.014).max(1.5);
    let inset = w * 0.024;
    let corners = [
        body.left_top() + vec2(inset, inset),
        body.right_top() + vec2(-inset, inset),
        body.left_bottom() + vec2(inset, -inset),
        body.right_bottom() + vec2(-inset, -inset),
    ];
    for c in corners.into_iter().chain([at(0.5, 0.86)]) {
        painter.circle_filled(c, screw, fade(Color32::from_gray(150)));
        painter.circle_stroke(c, screw, Stroke::new(1.0, fade(Color32::from_black_alpha(170))));
        if screw >= 2.5 {
            let slot = Stroke::new(1.0, fade(Color32::from_gray(60)));
            painter.line_segment([c + vec2(-screw * 0.6, 0.0), c + vec2(screw * 0.6, 0.0)], slot);
            painter.line_segment([c + vec2(0.0, -screw * 0.6), c + vec2(0.0, screw * 0.6)], slot);
        }
    }
}

/// Caja de CD: la portada bajo la tapa transparente, con la bisagra a la izquierda.
fn paint_cd_case(ui: &Ui, rect: Rect, texture: Option<&egui::TextureHandle>, alpha: f32, p: &Palette) {
    let painter = ui.painter();
    let fade = |c: Color32| c.gamma_multiply(alpha);
    let w = rect.width();
    painter.rect_filled(rect, w * 0.02, fade(Color32::from_gray(22)));
    let spine = rect.with_max_x(rect.left() + w * 0.085);
    let art = Rect::from_min_max(pos2(spine.right(), rect.top() + w * 0.025), rect.right_bottom() - vec2(w * 0.025, w * 0.025));
    let tint = Color32::WHITE.gamma_multiply(alpha);
    paint_label(ui, art, texture, 1.0, tint, fade(p.raised));
    // Bisagra: estrías verticales.
    let ridge = Stroke::new(1.0, fade(Color32::from_white_alpha(28)));
    for i in 1..4 {
        let x = spine.left() + spine.width() * i as f32 / 4.0;
        painter.vline(x, spine.y_range().shrink(w * 0.03), ridge);
    }
    painter.vline(spine.right(), rect.y_range(), Stroke::new(1.0, fade(Color32::from_white_alpha(60))));
    // Tapa de plástico: borde claro y un reflejo en diagonal.
    let shine = vec![
        rect.left_top() + vec2(w * 0.2, 0.0),
        rect.left_top() + vec2(w * 0.55, 0.0),
        rect.left_top() + vec2(w * 0.1, w * 0.45),
        rect.left_top() + vec2(0.0, w * 0.45),
        rect.left_top() + vec2(0.0, w * 0.32),
    ];
    painter.add(egui::Shape::convex_polygon(shine, fade(Color32::from_white_alpha(20)), Stroke::NONE));
    painter.rect_stroke(rect, w * 0.02, Stroke::new(1.0, fade(Color32::from_white_alpha(90))), StrokeKind::Inside);
    painter.rect_stroke(rect.shrink(w * 0.012), w * 0.015, Stroke::new(1.0, fade(Color32::from_white_alpha(25))), StrokeKind::Inside);
}

/// Círculo con la textura girada `angle`. Sin textura, un disco de `fill`.
fn paint_disc(
    painter: &egui::Painter,
    center: egui::Pos2,
    r: f32,
    texture: Option<&egui::TextureHandle>,
    angle: f32,
    tint: Color32,
    fill: Color32,
) {
    let Some(texture) = texture else {
        painter.circle_filled(center, r, fill);
        return;
    };
    const SEGMENTS: u32 = 64;
    let mut mesh = egui::Mesh::with_texture(texture.id());
    mesh.vertices.push(egui::epaint::Vertex { pos: center, uv: pos2(0.5, 0.5), color: tint });
    for i in 0..=SEGMENTS {
        let t = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        let pos = center + r * vec2(t.cos(), t.sin());
        let uv = pos2(0.5 + 0.5 * (t - angle).cos(), 0.5 + 0.5 * (t - angle).sin());
        mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: tint });
        if i > 0 {
            mesh.add_triangle(0, i, i + 1);
        }
    }
    painter.add(mesh);
}

/// Reflejo fijo de luz sobre un disco: dos arcos opuestos que no giran.
fn paint_sheen(painter: &egui::Painter, center: egui::Pos2, radius: f32, width: f32, alpha: f32) {
    let stroke = Stroke::new(width, Color32::from_white_alpha(14).gamma_multiply(alpha));
    for start in [-2.4_f32, 0.74] {
        let points = (0..=16)
            .map(|i| {
                let t = start + 0.8 * i as f32 / 16.0;
                center + radius * vec2(t.cos(), t.sin())
            })
            .collect();
        painter.add(egui::Shape::line(points, stroke));
    }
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
            SongAction::EditTags(i) => self.edit_tags(vec![songs[i].clone()]),
        }
    }

    pub(super) fn add_all(&mut self, songs: Vec<Song>) {
        self.notify(format!("{} en la cola.", song_count(songs.len())));
        self.queue.add(songs);
        self.queue_changed();
    }
}
