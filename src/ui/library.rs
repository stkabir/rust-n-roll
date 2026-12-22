//! Páginas del centro: inicio, búsqueda, canciones y la lista abierta.

use eframe::egui::{self, vec2, Key, Ui};

use super::songs::{song_list, SongList};
use super::theme::{body, display, Palette};
use super::widgets::{chip, empty, icon_button, Icon};
use crate::app::{Page, RnrApp};
use crate::spotify::LibraryStatus;
use crate::text;

impl RnrApp {
    pub(super) fn draw_page(&mut self, ui: &mut Ui, p: &Palette) {
        if !matches!(self.page, Page::Songs | Page::Opened) {
            // Lugar para el botón que esconde esta sección.
            ui.add_space(10.0);
        }
        match self.page {
            Page::Home => self.draw_home(ui, p),
            Page::Search => self.draw_search(ui, p),
            Page::Songs | Page::Opened => self.draw_tracks(ui, p),
            Page::Equalizer => self.draw_equalizer(ui, p),
            Page::Settings => self.draw_settings(ui, p),
            Page::Themes => self.draw_themes(ui, p),
        }
    }

    /// Encabezado con regreso al inicio.
    pub(super) fn page_title(&mut self, ui: &mut Ui, title: &str, p: &Palette) {
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Back, "Volver al inicio", false, p).clicked() {
                self.page = Page::Home;
            }
            ui.label(egui::RichText::new(title).heading().color(p.mark));
        });
    }

    fn draw_home(&mut self, ui: &mut Ui, p: &Palette) {
        self.draw_session_notice(ui, p);
        if self.songs.is_empty() && self.playlists.is_empty() && self.recents.is_empty() {
            self.draw_welcome(ui, p);
            return;
        }
        egui::ScrollArea::vertical().id_salt("home").auto_shrink(false).show(ui, |ui| {
            let title = |ui: &mut Ui, text: &str| {
                ui.label(egui::RichText::new(text).font(display(17.0)).color(p.mark));
            };
            // Las fijadas son las primeras de la lista.
            let pins = self.playlists.iter().take_while(|l| self.is_pinned(&l.source)).count();
            if pins > 0 {
                title(ui, "Fijadas");
                self.draw_playlist_cards(ui, 0, pins, p);
            }
            if !self.recents.is_empty() {
                title(ui, "Sonó hace poco");
                // Se sacan mientras se dibujan, para no copiarlas en cada cuadro.
                let songs = std::mem::take(&mut self.recents);
                let cards: Vec<_> = songs
                    .iter()
                    .take(12)
                    .map(|s| (s.art.as_deref(), s.title.as_str(), s.artist_label()))
                    .collect();
                let chosen = self.draw_cards(ui, 1, &cards, p);
                self.recents = songs;
                if let Some(i) = chosen {
                    self.play_list(self.recents.clone(), i);
                }
            }
            if self.playlists.len() > pins {
                title(ui, "Tus listas");
                self.draw_playlist_cards(ui, pins, 24, p);
            }
            if !self.albums.is_empty() {
                title(ui, "Tus álbumes");
                let albums = std::mem::take(&mut self.albums);
                let cards: Vec<_> = albums
                    .iter()
                    .take(36)
                    .map(|a| {
                        let art = a.songs.iter().find_map(|s| s.art.as_deref());
                        (art, a.title.as_str(), a.detail.as_str())
                    })
                    .collect();
                if let Some(i) = self.draw_cards(ui, 3, &cards, p) {
                    self.open_group("Álbum", &albums[i]);
                }
                self.albums = albums;
            }
        });
    }

    fn draw_playlist_cards(&mut self, ui: &mut Ui, skip: usize, count: usize, p: &Palette) {
        let playlists = std::mem::take(&mut self.playlists);
        let cards: Vec<_> = playlists
            .iter()
            .skip(skip)
            .take(count)
            .map(|l| (l.art.as_deref(), l.name.as_str(), ""))
            .collect();
        if let Some(i) = self.draw_cards(ui, 2, &cards, p) {
            self.open_playlist(&playlists[skip + i]);
        }
        self.playlists = playlists;
    }

    /// Spotify está configurado, pero su sesión venció.
    fn draw_session_notice(&mut self, ui: &mut Ui, p: &Palette) {
        let (text, action) = match self.spotify.library {
            LibraryStatus::LoggedOut | LibraryStatus::Failed(_) => {
                ("Spotify necesita que inicies sesión.", "Iniciar sesión")
            }
            LibraryStatus::LoginPending => ("Autoriza a Spotify en el navegador.", text::CANCEL),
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

    fn draw_search(&mut self, ui: &mut Ui, p: &Palette) {
        let field = egui::TextEdit::singleline(&mut self.search)
            .hint_text("Buscar en tu música y en Spotify")
            .font(body(14.0))
            .margin(egui::Margin::symmetric(12, 8))
            .desired_width(f32::INFINITY);
        let response = ui.add(field);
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
        if self.search.trim().is_empty() {
            empty(ui, "Escribe una canción, un artista o un álbum.", p);
            return;
        }
        let mut open = None;
        if !self.found_items.is_empty() {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (kind, item) in &self.found_items {
                    let label = match item.detail.as_str() {
                        "" => format!("{kind}: {}", item.name),
                        by => format!("{kind}: {} · {by}", item.name),
                    };
                    if chip(ui, &label, false, p) {
                        open = Some((*kind, item.clone()));
                    }
                }
            });
        }
        if let Some((kind, item)) = open {
            self.open_remote(kind, &item);
            return;
        }
        if self.found.is_empty() && self.found_items.is_empty() {
            empty(ui, "No hay canciones con ese nombre.", p);
            return;
        }
        let current = self.current_id();
        let list = SongList {
            id: "found",
            songs: &self.found,
            current_id: current.as_deref(),
            split: Some((self.found_split, "Fuera de tu biblioteca")),
            queue: false,
        };
        if let Some(action) = song_list(ui, list, &mut self.art, p) {
            self.on_song(action, self.found.clone());
        }
    }

    pub(super) fn current_id(&self) -> Option<String> {
        self.queue.current().map(|s| s.id.clone())
    }

    fn draw_welcome(&mut self, ui: &mut Ui, p: &Palette) {
        if self.scan_progress.is_some() {
            empty(ui, "Buscando música en tus carpetas…", p);
            return;
        }
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Trae tu música").heading().color(p.mark));
        ui.label("Agrega una carpeta, conecta Spotify o usa ambos. Todo se junta aquí.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Agregar carpeta…").clicked() {
                self.add_music_folder();
            }
            if self.spotify.library == LibraryStatus::NoClientId
                && ui.button("Conectar Spotify").clicked()
            {
                self.page = Page::Settings;
            }
        });
    }
}
