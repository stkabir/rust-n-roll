//! Página de una lista, un álbum o toda la biblioteca: encabezado con portada,
//! orden, filtro y canciones en columnas.

use eframe::egui::{
    self, pos2, vec2, Align, Layout, Popup, PopupCloseBehavior, Rect, Sense, Shape, Stroke, Ui, UiBuilder,
};

use super::songs::{
    card_actions, drag_song, media_card, paint_art, paint_media, song_actions, Place, SongAction, HEIGHT,
};
use super::theme::{body, display, Palette};
use super::widgets::{
    describe, empty, fmt_time, grid_cells, grid_toggle, icon_button, menu, menu_item, menu_line, play_button,
    text_in, Icon, CAPTION, CARD_GAP,
};
use crate::app::{song_count, Page, PlaylistSource, RnrApp};
use crate::song::{Group, Song, SortKey, UNKNOWN};
use crate::text;

const COVER: f32 = 104.0;
const CONTROLS: f32 = 44.0;
const HEADINGS: f32 = 34.0;
/// Encabezado, que se desplaza junto con las canciones. En filas lleva además
/// los nombres de las columnas.
const HEADER: f32 = COVER + 18.0;
/// Ancho mínimo de las tarjetas.
const CARD: f32 = 124.0;
/// Por debajo de este ancho no se muestra el álbum.
const WITH_ALBUM: f32 = 560.0;

/// Canciones tal como se ven: ordenadas y filtradas.
#[derive(Default)]
pub(crate) struct Tracks {
    pub songs: Vec<Song>,
    /// Página para la que se calcularon; `None` si hay que volver a hacerlo.
    page: Option<Page>,
    pub filter: String,
    /// Cuántas hay y cuánto duran, sin el filtro.
    detail: String,
}

impl Tracks {
    /// Cambiaron las canciones o su orden.
    pub fn refresh(&mut self) {
        self.page = None;
    }
}

struct Header {
    kind: &'static str,
    title: String,
    detail: String,
    art: Option<String>,
    /// Página a la que se regresa.
    from: Page,
    /// Lista guardada en este equipo, que se puede borrar.
    file: Option<std::path::PathBuf>,
    /// Lista de Spotify que puedes cambiar.
    remote: Option<String>,
}

/// Posición de cada columna dentro de una fila.
struct Columns {
    number: Rect,
    title: Rect,
    album: Option<Rect>,
    time: Rect,
}

impl Columns {
    fn new(row: Rect) -> Self {
        let number = row.with_max_x(row.left() + 40.0);
        let time = row.with_min_x(row.right() - 68.0).with_max_x(row.right() - 12.0);
        let rest = row.with_min_x(number.right()).with_max_x(time.left() - 46.0);
        let (title, album) = if row.width() >= WITH_ALBUM {
            let split = rest.left() + rest.width() * 0.6;
            (rest.with_max_x(split - 8.0), Some(rest.with_min_x(split + 8.0)))
        } else {
            (rest, None)
        };
        Self { number, title, album, time }
    }
}

impl RnrApp {
    fn update_tracks(&mut self) {
        if self.tracks.page == Some(self.page) {
            return;
        }
        let songs = match self.page {
            Page::Opened => self.opened.as_ref().and_then(|o| o.songs.as_deref()).unwrap_or(&[]),
            _ => &self.songs,
        };
        let seconds = songs.iter().fold(0.0, |total, s| total + s.duration);
        let minutes = (seconds / 60.0).round() as u32;
        let length = match (minutes / 60, minutes % 60) {
            (0, 0) => format!("{seconds:.0} s"),
            (0, minutes) => format!("{minutes} min"),
            (hours, minutes) => format!("{hours} h {minutes} min"),
        };
        self.tracks.detail = format!("{}, {length}", song_count(songs.len()));
        self.tracks.songs = self.prefs.sort.arrange(songs, &self.tracks.filter);
        self.tracks.page = Some(self.page);
    }

    pub(super) fn draw_tracks(&mut self, ui: &mut Ui, p: &Palette) {
        self.update_tracks();
        let detail = |author: &str, songs: &str| match author {
            "" => songs.to_owned(),
            author => format!("{author} • {songs}"),
        };
        let header = match (self.page, &self.opened) {
            (Page::Opened, Some(opened)) => Header {
                kind: opened.kind,
                title: opened.title.clone(),
                detail: match &opened.songs {
                    Some(_) => detail(&opened.author, &self.tracks.detail),
                    None => opened.author.clone(),
                },
                art: opened.art.clone().or_else(|| {
                    opened.songs.iter().flatten().find_map(|s| s.art.clone())
                }),
                from: opened.from,
                file: match &opened.source {
                    Some(PlaylistSource::File(path)) => Some(path.clone()),
                    _ => None,
                },
                remote: match &opened.source {
                    Some(PlaylistSource::Spotify(uri))
                        if opened.kind == "Lista" && self.spotify.can_edit(uri) =>
                    {
                        Some(uri.clone())
                    }
                    _ => None,
                },
            },
            (Page::Opened, None) => {
                self.page = Page::Home;
                return;
            }
            _ => Header {
                kind: text::LIBRARY,
                title: text::ALL_SONGS.into(),
                detail: detail(&self.spotify.profile.name, &self.tracks.detail),
                art: None,
                from: Page::Home,
                file: None,
                remote: None,
            },
        };
        let loading = self.page == Page::Opened
            && self.opened.as_ref().is_some_and(|opened| opened.songs.is_none());

        let place = if header.file.is_some() || header.remote.is_some() {
            Place::List
        } else {
            Place::Library
        };
        // Arrastrar solo tiene sentido en el orden guardado y con todo a la vista.
        let whole = match (&header.remote, &self.opened) {
            (Some(uri), Some(opened)) => {
                self.spotify.is_complete(uri, opened.songs.as_ref().map_or(0, Vec::len))
            }
            _ => true,
        };
        let movable = place == Place::List
            && whole
            && self.prefs.sort.key == SortKey::Original
            && !self.prefs.sort.reversed
            && self.tracks.filter.trim().is_empty();

        let mut action = None;
        let mut back = false;
        let count = self.tracks.songs.len();
        let current = self.current_id();
        ui.spacing_mut().item_spacing.y = 2.0;
        let grid = self.prefs.grid_songs;
        let (columns, cell) =
            if grid { grid_cells(ui.available_width() - 12.0, CARD) } else { (1, 0.0) };
        let step = if grid { cell + CAPTION + CARD_GAP } else { HEIGHT + 2.0 };
        let top_height = if grid { HEADER } else { HEADER + HEADINGS };
        egui::ScrollArea::vertical()
            .id_salt(("tracks", header.kind, &header.title, grid))
            .auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                ui.set_height(top_height + (count.div_ceil(columns) as f32 * step).max(80.0));
                let full = ui.max_rect();
                let top = full.with_max_y(full.top() + top_height);
                ui.scope_builder(UiBuilder::new().id_salt("header").max_rect(top), |ui| {
                    if let Some(chosen) = self.draw_header(ui, top, &header, &mut back, p) {
                        action = Some(chosen);
                    }
                });
                let below = full.with_min_y(top.bottom());
                if count == 0 {
                    ui.scope_builder(UiBuilder::new().max_rect(below), |ui| {
                        let text = match (loading, self.tracks.filter.trim()) {
                            (true, _) => "Cargando canciones…",
                            (false, "") => "Aquí no hay canciones todavía.",
                            _ => "Ninguna canción coincide con el filtro.",
                        };
                        empty(ui, text, p);
                    });
                    return;
                }
                let first = ((view.top() - top_height) / step).floor().max(0.0) as usize;
                let last = ((view.bottom() - top_height) / step).ceil().max(0.0) as usize;
                let rows = below.with_min_y(below.top() + first as f32 * step);
                if grid {
                    let range = first * columns..(last * columns).min(count);
                    if let Some(chosen) = self.draw_track_cards(ui, rows, range, columns, cell, place, p) {
                        action = Some(chosen);
                    }
                    return;
                }
                ui.scope_builder(UiBuilder::new().id_salt("rows").max_rect(rows), |ui| {
                    ui.skip_ahead_auto_ids(first);
                    for i in first..last.min(count) {
                        let playing = current.as_ref() == Some(&self.tracks.songs[i].id);
                        if let Some(chosen) = self.draw_track_row(ui, i, playing, place, movable, p) {
                            action = Some(chosen);
                        }
                    }
                });
            });
        match (action, &header.file) {
            (Some(SongAction::Remove(i)), None) if header.remote.is_some() => {
                let song = self.tracks.songs[i].clone();
                if let Some(uri) = &header.remote {
                    self.spotify.remove_from_playlist(uri.clone(), song.id);
                    self.notify(format!("Se quitó \"{}\".", song.title));
                }
            }
            (Some(SongAction::Move(from, to)), None) if header.remote.is_some() => {
                if let Some(uri) = &header.remote {
                    self.spotify.move_in_playlist(uri.clone(), from, to);
                }
            }
            (Some(SongAction::Remove(i)), Some(path)) => {
                let song = self.tracks.songs[i].clone();
                self.remove_from_playlist(path, &song, i);
            }
            (Some(SongAction::Move(from, to)), Some(path)) => {
                let song = self.tracks.songs[from].clone();
                self.move_in_playlist(path, &song, from, to);
            }
            (Some(action), _) => {
                let play = matches!(action, SongAction::Play(_));
                self.on_song(action, self.tracks.songs.clone());
                if play {
                    self.playing_from = self.shown_list();
                }
            }
            (None, _) => {}
        }
        // Al final: cambiar de página vacía la lista que se estaba dibujando.
        if back {
            self.show_tracks(header.from);
        }
    }

    /// Tarjetas de esas canciones, desde la esquina de `area`.
    fn draw_track_cards(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        range: std::ops::Range<usize>,
        columns: usize,
        cell: f32,
        place: Place,
        p: &Palette,
    ) -> Option<SongAction> {
        let current = self.current_id();
        let mut action = None;
        let first = range.start;
        for i in range {
            let (column, line) = ((i - first) % columns, (i - first) / columns);
            let step = vec2(cell + CARD_GAP, cell + CAPTION + CARD_GAP);
            let corner = area.min + vec2(column as f32, line as f32) * step;
            let card = Rect::from_min_size(corner, vec2(cell, cell + CAPTION));
            let song = &self.tracks.songs[i];
            let playing = current.as_ref() == Some(&song.id);
            let chosen = ui.scope_builder(UiBuilder::new().id_salt(("card", i)).max_rect(card), |ui| {
                let (key, artist) = (song.art.as_deref(), song.artist_label());
                let response = media_card(ui, cell, key, &song.title, artist, playing, playing, &mut self.art, p);
                card_actions(ui, &response, song, i, place, p)
            });
            action = chosen.inner.or(action);
        }
        action
    }

    fn draw_track_row(
        &mut self,
        ui: &mut Ui,
        i: usize,
        playing: bool,
        place: Place,
        movable: bool,
        p: &Palette,
    ) -> Option<SongAction> {
        let song = &self.tracks.songs[i];
        let size = vec2(ui.available_width(), HEIGHT);
        let sense = if movable { Sense::click_and_drag() } else { Sense::click() };
        let (rect, response) = ui.allocate_exact_size(size, sense);
        if response.contains_pointer() {
            ui.painter().rect_filled(rect, 8.0, p.raised);
        }
        if response.has_focus() {
            let stroke = Stroke::new(1.5, p.accent);
            ui.painter().rect_stroke(rect, 8.0, stroke, egui::StrokeKind::Inside);
        }
        let columns = Columns::new(rect);
        let color = if playing { p.mark } else { p.muted };
        text_in(ui, columns.number, &(i + 1).to_string(), body(13.0), color, Align::Center);
        let key = song.art.as_deref();
        let (title, artist) = (&song.title, song.artist_label());
        paint_media(ui, columns.title, key, title, artist, playing, playing, &mut self.art, p);
        if let Some(album) = columns.album.filter(|_| song.album != UNKNOWN) {
            text_in(ui, album, &song.album, body(13.0), p.muted, Align::Min);
        }
        if song.duration > 0.0 {
            let time = fmt_time(song.duration);
            text_in(ui, columns.time, &time, body(13.0), p.muted, Align::Max);
        }
        describe(&response, &song.title);
        let action = song_actions(ui, &response, song, i, place, p);
        let moved = if movable { drag_song(ui, &response, place, i, p) } else { None };
        moved.or(action)
    }

    fn draw_header(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        header: &Header,
        back: &mut bool,
        p: &Palette,
    ) -> Option<SongAction> {
        // El degradado llega a los bordes de la página.
        let area = rect.expand2(vec2(14.0, 4.0)).with_max_y(rect.top() + COVER + 18.0);
        let mut mesh = egui::Mesh::default();
        for (corner, color) in [
            (area.left_top(), p.line),
            (area.right_top(), p.line),
            (area.right_bottom(), p.base),
            (area.left_bottom(), p.base),
        ] {
            mesh.colored_vertex(corner, color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        let clip = ui.clip_rect().expand2(vec2(14.0, 4.0));
        // `ui.painter()` no deja salir de la lista.
        ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(clip).add(mesh);

        let cover = Rect::from_min_size(rect.min + vec2(2.0, 8.0), vec2(COVER, COVER));
        paint_art(ui, cover, header.art.as_deref(), 8, &mut self.art, p);

        // Título, datos y controles a la derecha de la portada.
        let side = Rect::from_min_max(
            pos2(cover.right() + 16.0, cover.top()),
            pos2(rect.right() - 8.0, cover.bottom()),
        );
        let text = side.with_max_x(side.right() - 36.0);
        let title = text.with_max_y(text.top() + 36.0);
        // El título más grande que quepa completo.
        let size = [32.0, 28.0, 24.0]
            .into_iter()
            .find(|size| {
                let font = display(*size);
                let galley = ui.painter().layout_no_wrap(header.title.clone(), font, p.mark);
                galley.size().x <= text.width()
            })
            .unwrap_or(20.0);
        text_in(ui, title, &header.title, display(size), p.mark, Align::Min);
        let detail = Rect::from_min_size(title.left_bottom(), vec2(text.width(), 20.0));
        let words = format!("{} • {}", header.kind, header.detail);
        text_in(ui, detail, &words, body(13.5), p.muted, Align::Min);

        let corner = Rect::from_min_size(side.right_top() + vec2(-32.0, 0.0), vec2(32.0, 32.0));
        let mut child = ui.new_child(UiBuilder::new().id_salt("back").max_rect(corner));
        *back = icon_button(&mut child, Icon::Back, "Volver", false, p).clicked();

        let controls = side.with_min_y(side.bottom() - CONTROLS);
        let mut action = None;
        let row = UiBuilder::new()
            .id_salt("controls")
            .max_rect(controls)
            .layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(row, |ui| action = self.draw_list_controls(ui, header, p));
        if !self.prefs.grid_songs {
            self.draw_headings(ui, rect.with_min_y(rect.bottom() - HEADINGS), p);
        }
        action
    }

    fn draw_list_controls(&mut self, ui: &mut Ui, header: &Header, p: &Palette) -> Option<SongAction> {
        let mut action = None;
        let count = self.tracks.songs.len();
        ui.spacing_mut().item_spacing.x = 8.0;
        if play_button(ui, false, false, "Reproducir esta lista", p).clicked() && count > 0 {
            action = Some(SongAction::Play(self.random_start(count)));
        }
        let shuffle = self.queue.shuffle();
        if icon_button(ui, Icon::Shuffle, "Reproducir en aleatorio", shuffle, p).clicked() && count > 0 {
            self.queue.set_shuffle(true);
            action = Some(SongAction::Play(self.queue.random(count)));
        }
        let more = icon_button(ui, Icon::More, "Más opciones", false, p);
        // Escribir el nombre no debe cerrarlo.
        let popup = Popup::menu(&more).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        menu(popup, 230.0, p, |ui| {
            if let Some(path) = &header.file {
                self.draw_rename(ui, &header.title, path, p);
            }
            if count > 0 && menu_item(ui, "Agregar a la cola", false, p) {
                self.add_all(self.tracks.songs.clone());
                ui.close();
            }
            if count > 0 && menu_item(ui, "Agregar a una lista…", false, p) {
                self.pick_playlist(self.tracks.songs.clone());
                ui.close();
            }
            let local = self
                .opened
                .as_ref()
                .filter(|o| self.page == Page::Opened && matches!(o.kind, "Álbum" | "Carpeta"))
                .and_then(|o| o.songs.as_ref())
                .is_some_and(|songs| songs.iter().any(|s| !s.is_spotify()));
            if local && menu_item(ui, "Editar información…", false, p) {
                let songs = self.opened.as_ref().and_then(|o| o.songs.clone()).unwrap_or_default();
                self.edit_tags(songs);
                ui.close();
            }
            let album = self.opened.as_ref().filter(|o| local && o.kind == "Álbum");
            if let Some(opened) = album
                && self.cover_progress().is_none()
                && menu_item(ui, "Buscar portada", false, p)
            {
                let group = Group {
                    title: opened.title.clone(),
                    detail: opened.author.clone(),
                    songs: opened.songs.clone().unwrap_or_default(),
                };
                self.find_missing_covers(vec![group]);
                ui.close();
            }
            if let Some(source) = self.opened.as_ref().and_then(|o| o.source.clone())
                && self.page == Page::Opened
            {
                let label = if self.is_pinned(&source) { text::UNPIN } else { text::PIN };
                if menu_item(ui, label, false, p) {
                    self.toggle_pin(&source);
                    ui.close();
                }
            }
            if let Some(path) = &header.file
                && menu_item(ui, "Borrar lista", false, p)
            {
                self.delete_playlist(&header.title, path);
                self.page = Page::Home;
                ui.close();
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let width = (ui.available_width() - 150.0).clamp(60.0, 190.0);
            let field = egui::TextEdit::singleline(&mut self.tracks.filter)
                .hint_text("Filtrar")
                .margin(egui::Margin::symmetric(12, 6))
                .desired_width(width - 24.0);
            if ui.add(field).changed() {
                self.tracks.refresh();
            }
            let sort = ui.button("Ordenar");
            menu(Popup::menu(&sort).gap(4.0), 180.0, p, |ui| self.draw_sort_menu(ui, p));
            if grid_toggle(ui, &mut self.prefs.grid_songs, p) {
                self.save_config();
            }
        });
        action
    }

    fn draw_sort_menu(&mut self, ui: &mut Ui, p: &Palette) {
        for (key, label) in [
            (SortKey::Original, "Orden original"),
            (SortKey::Title, "Título"),
            (SortKey::Artist, "Artista"),
            (SortKey::Album, "Álbum"),
            (SortKey::Duration, "Duración"),
        ] {
            if menu_item(ui, label, self.prefs.sort.key == key, p) {
                self.prefs.sort.key = key;
                self.sort_changed();
            }
        }
        menu_line(ui, p);
        if menu_item(ui, "Invertir orden", self.prefs.sort.reversed, p) {
            self.prefs.sort.reversed = !self.prefs.sort.reversed;
            self.sort_changed();
        }
    }

    fn sort_changed(&mut self) {
        self.tracks.refresh();
        self.save_config();
    }

    /// Nombres de las columnas; un clic ordena y otro invierte.
    fn draw_headings(&mut self, ui: &mut Ui, rect: Rect, p: &Palette) {
        let columns = Columns::new(rect.with_max_x(rect.right()));
        let mut headings = vec![
            (columns.number, SortKey::Original, "#", Align::Center),
            (columns.title.with_min_x(columns.title.left() + 6.0), SortKey::Title, "Título", Align::Min),
            (columns.time.with_min_x(columns.time.left() - 20.0), SortKey::Duration, "Duración", Align::Max),
        ];
        if let Some(album) = columns.album {
            headings.push((album, SortKey::Album, "Álbum", Align::Min));
        }
        for (rect, key, label, align) in headings {
            let response = ui.interact(rect, ui.scope_id().with(label), Sense::click());
            let active = self.prefs.sort.key == key;
            let color = match (active, response.hovered() || response.has_focus()) {
                (true, _) => p.mark,
                (false, true) => p.ink,
                (false, false) => p.muted,
            };
            text_in(ui, rect, label, body(12.5), color, align);
            if active {
                let width = ui.painter().layout_no_wrap(label.into(), body(12.5), color).size().x;
                let x = match align {
                    Align::Min => rect.left() + width + 10.0,
                    Align::Center => rect.center().x + width / 2.0 + 8.0,
                    Align::Max => rect.right() - width - 10.0,
                };
                let tip = if self.prefs.sort.reversed { 3.0 } else { -3.0 };
                let c = pos2(x, rect.center().y);
                let points = vec![c + vec2(-4.0, -tip), c + vec2(4.0, -tip), c + vec2(0.0, tip)];
                ui.painter().add(Shape::convex_polygon(points, color, Stroke::NONE));
            }
            describe(&response, &format!("Ordenar por {label}"));
            if response.clicked() {
                self.prefs.sort.reversed = active && !self.prefs.sort.reversed;
                self.prefs.sort.key = key;
                self.sort_changed();
            }
        }
        ui.painter().hline(rect.x_range(), rect.bottom() - 2.0, Stroke::new(1.0, p.line));
    }
}
