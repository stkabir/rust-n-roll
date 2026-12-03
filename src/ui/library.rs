//! Biblioteca: un buscador y tres pestañas para toda la música, venga de
//! archivos o de Spotify.

use eframe::egui::{self, vec2, Align, Key, Rect, Sense, Ui};

use super::songs::{media_row, paint_cover, song_list, SongAction, SongList, HEIGHT};
use super::theme::{body, Palette};
use super::widgets::{
    self,     describe, empty, icon_button, row_action, scroll_rows, text_in, Icon,
};
use crate::app::{Panel, PlaylistSource, RnrApp, Tab};
use crate::spotify::LibraryStatus;

impl RnrApp {
    pub(super) fn draw_library(&mut self, ui: &mut Ui, p: &Palette) {
        self.draw_search(ui);
        self.draw_session_notice(ui, p);
        if !self.search.trim().is_empty() {
            self.draw_found(ui, p);
            return;
        }
        if self.opened.is_some() {
            self.draw_opened(ui, p);
            return;
        }
        if self.songs.is_empty() && self.playlists.is_empty() {
            self.draw_welcome(ui, p);
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            for (tab, label) in [
                (Tab::Songs, "Canciones"),
                (Tab::Albums, "Álbumes"),
                (Tab::Playlists, "Listas"),
            ] {
                if widgets::tab(ui, label, self.tab == tab, p) {
                    self.tab = tab;
                }
            }
        });
        ui.add_space(2.0);
        match self.tab {
            Tab::Songs => self.draw_songs(ui, p),
            Tab::Albums => self.draw_albums(ui, p),
            Tab::Playlists => self.draw_playlists(ui, p),
        }
    }

    /// Spotify está configurado, pero su sesión venció.
    fn draw_session_notice(&mut self, ui: &mut Ui, p: &Palette) {
        let (text, action) = match self.spotify.library {
            LibraryStatus::LoggedOut | LibraryStatus::Failed(_) => {
                ("Spotify necesita que inicies sesión.", "Iniciar sesión")
            }
            LibraryStatus::LoginPending => ("Autoriza a Spotify en el navegador.", "Cancelar"),
            _ => return,
        };
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(p.muted, text);
            if ui.button(action).clicked() {
                if self.spotify.library == LibraryStatus::LoginPending {
                    self.spotify.cancel_login(LibraryStatus::LoggedOut);
                } else {
                    self.spotify.login();
                }
            }
        });
    }

    fn draw_search(&mut self, ui: &mut Ui) {
        let response = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.add(egui::Image::new(&self.logo).fit_to_exact_size(vec2(34.0, 34.0)));
                let field = egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Buscar en tu música")
                    .font(body(14.0))
                    .margin(egui::Margin::symmetric(12, 8))
                    .desired_width(f32::INFINITY);
                ui.add(field)
            })
            .inner;
        if std::mem::take(&mut self.focus_search) {
            response.request_focus();
        }
        if response.changed() {
            self.search_changed();
        }
        // Enter reproduce el primer resultado; Esc limpia la búsqueda.
        if response.lost_focus() {
            if ui.input(|i| i.key_pressed(Key::Enter)) && !self.found.is_empty() {
                self.play_list(self.found.clone(), 0);
            } else if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.search.clear();
                self.search_changed();
            }
        }
    }

    fn current_id(&self) -> Option<String> {
        self.queue.current().map(|s| s.id.clone())
    }

    fn draw_found(&mut self, ui: &mut Ui, p: &Palette) {
        if self.found.is_empty() {
            empty(ui, "No hay canciones con ese nombre.", p);
            return;
        }
        let current = self.current_id();
        let list = SongList {
            id: "found",
            songs: &self.found,
            current_index: None,
            current_id: current.as_deref(),
            split: Some((self.found_split, "Fuera de tu biblioteca")),
            queue: false,
        };
        if let Some(action) = song_list(ui, list, &mut self.art, p) {
            self.on_song(action, self.found.clone());
        }
    }

    fn draw_songs(&mut self, ui: &mut Ui, p: &Palette) {
        if self.songs.is_empty() {
            empty(ui, "Tus canciones guardadas aparecen aquí.", p);
            return;
        }
        let current = self.current_id();
        let list = SongList {
            id: "songs",
            songs: &self.songs,
            current_index: None,
            current_id: current.as_deref(),
            split: None,
            queue: false,
        };
        if let Some(action) = song_list(ui, list, &mut self.art, p) {
            self.on_song(action, self.songs.clone());
        }
    }

    fn draw_opened(&mut self, ui: &mut Ui, p: &Palette) {
        let current = self.current_id();
        let Some(opened) = &self.opened else {
            return;
        };
        let mut back = false;
        ui.horizontal(|ui| {
            back = icon_button(ui, Icon::Back, "Volver", false, p).clicked();
            ui.add(egui::Label::new(egui::RichText::new(&opened.title).heading()).truncate());
        });
        let songs = opened.songs.as_ref();
        let mut action = None;
        let mut add = false;
        match songs {
            None => empty(ui, "Cargando canciones…", p),
            Some(songs) if songs.is_empty() => empty(ui, "Esta lista no tiene canciones.", p),
            Some(songs) => {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Reproducir").clicked() {
                        action = Some(SongAction::Play(0));
                    }
                    add = ui.button("Agregar a la cola").clicked();
                    ui.colored_label(p.muted, &opened.detail);
                });
                let list = SongList {
                    id: "opened",
                    songs,
                    current_index: None,
                    current_id: current.as_deref(),
                    split: None,
                    queue: false,
                };
                action = song_list(ui, list, &mut self.art, p).or(action);
            }
        }
        let songs = if action.is_some() || add { songs.cloned() } else { None };
        if back {
            self.opened = None;
        }
        if let Some(songs) = songs {
            match action {
                Some(action) => self.on_song(action, songs),
                None => self.add_all(songs),
            }
        }
    }

    fn draw_playlists(&mut self, ui: &mut Ui, p: &Palette) {
        if ui.button("Importar lista…").clicked() {
            self.import_playlist();
        }
        let mut open = None;
        let mut delete = None;
        let (playlists, art) = (&self.playlists, &mut self.art);
        scroll_rows(ui, "playlists", HEIGHT, playlists.len(), |ui, i| {
            let playlist = &playlists[i];
            let key = playlist.art.as_deref();
            let response =
                media_row(ui, key, &playlist.name, "", "", false, Sense::click(), art, p);
            let path = match &playlist.source {
                PlaylistSource::File(path) => Some(path),
                _ => None,
            };
            if let Some(path) = path
                && row_action(ui, &response, Icon::Close, "Borrar lista", p)
            {
                delete = Some((playlist.name.clone(), path.clone()));
            } else if response.clicked() {
                open = Some(playlist.clone());
            }
        });
        if let Some((name, path)) = delete {
            self.delete_playlist(&name, &path);
        }
        if let Some(playlist) = open {
            self.open_playlist(&playlist);
        }
    }

    fn draw_albums(&mut self, ui: &mut Ui, p: &Palette) {
        const GAP: f32 = 14.0;
        const CAPTION: f32 = 44.0;
        if self.albums.is_empty() {
            empty(ui, "Los álbumes de tus canciones aparecen aquí.", p);
            return;
        }
        let width = ui.available_width() - 12.0;
        let columns = ((width + GAP) / (116.0 + GAP)).floor().max(2.0);
        let cell = (width - GAP * (columns - 1.0)) / columns;
        let columns = columns as usize;
        let mut clicked = None;
        let (albums, art) = (&self.albums, &mut self.art);

        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        egui::ScrollArea::vertical().id_salt("albums").auto_shrink(false).show_rows(
            ui,
            cell + CAPTION,
            albums.len().div_ceil(columns),
            |ui, lines| {
                for line in lines {
                    ui.horizontal(|ui| {
                        for album in albums.iter().skip(line * columns).take(columns) {
                            let size = vec2(cell, cell + CAPTION);
                            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                            let cover = Rect::from_min_size(rect.min, vec2(cell, cell));
                            let key = album.songs.iter().find_map(|s| s.art.as_deref());
                            paint_cover(ui, cover, key, art, p);
                            if response.hovered() || response.has_focus() {
                                let stroke = egui::Stroke::new(2.0, p.accent);
                                let inside = egui::StrokeKind::Inside;
                                ui.painter().rect_stroke(cover, 6.0, stroke, inside);
                            }
                            let title = cover.left_bottom() + vec2(0.0, 4.0);
                            let title = Rect::from_min_size(title, vec2(cell, 20.0));
                            text_in(ui, title, &album.title, body(14.0), p.ink, Align::Min);
                            let artist = title.translate(vec2(0.0, 18.0));
                            text_in(ui, artist, &album.artist, body(12.5), p.muted, Align::Min);
                            describe(&response, &album.title);
                            if response.clicked() {
                                clicked = Some(album.clone());
                            }
                        }
                    });
                }
            },
        );
        if let Some(album) = clicked {
            self.open_album(&album);
        }
    }

    fn draw_welcome(&mut self, ui: &mut Ui, p: &Palette) {
        ui.add_space(24.0);
        if self.scan_progress.is_some() {
            empty(ui, "Buscando música en tus carpetas…", p);
            return;
        }
        ui.heading("Trae tu música");
        ui.label("Agrega una carpeta, conecta Spotify o usa ambos. Todo se junta aquí.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Agregar carpeta…").clicked() {
                self.add_music_folder();
            }
            if ui.button("Conectar Spotify").clicked() {
                self.panel = Panel::Sources;
            }
        });
    }
}
