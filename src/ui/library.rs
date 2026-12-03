//! Biblioteca local: álbumes con portada o lista de canciones.

use std::path::{Path, PathBuf};

use eframe::egui::{self, vec2, Align, Rect, Sense, Ui};

use super::theme::{body, Palette};
use super::widgets::{empty, fmt_time, icon_button, row, row_action, rows, text_in, Icon};
use crate::app::{texture, RnrApp};
use crate::library::Album;

impl RnrApp {
    fn refresh_library(&mut self) {
        let Some(lib) = &self.library else {
            return;
        };
        self.track_cache = match &self.album_filter {
            Some((album, artist)) => lib.album_tracks(album, artist),
            None => lib.tracks(&self.search, 5000),
        };
        self.album_cache = lib.albums(&self.search, 4000);
    }

    pub(super) fn draw_library(&mut self, ui: &mut Ui, p: &Palette) {
        if std::mem::take(&mut self.library_dirty) {
            self.refresh_library();
        }
        if let Some((album, artist)) = self.album_filter.clone() {
            self.draw_album_header(ui, &album, &artist, p);
        } else {
            self.draw_library_header(ui, p);
        }

        let show_albums = self.lib_mode_albums && self.album_filter.is_none();
        let count = if show_albums { self.album_cache.len() } else { self.track_cache.len() };
        if count == 0 {
            let text = if self.music_folders.is_empty() {
                "Agrega una carpeta para ver tu música aquí."
            } else if self.scan_progress.is_some() {
                "Buscando música en tus carpetas…"
            } else {
                "No hay resultados."
            };
            empty(ui, text, p);
        } else if show_albums {
            self.draw_albums(ui, p);
        } else {
            self.draw_tracks(ui, p);
        }
    }

    fn draw_library_header(&mut self, ui: &mut Ui, p: &Palette) {
        ui.heading("Biblioteca");
        ui.horizontal_wrapped(|ui| {
            let search = egui::TextEdit::singleline(&mut self.search)
                .hint_text("Buscar título, artista o álbum")
                .desired_width(240.0);
            if ui.add(search).changed() {
                self.library_dirty = true;
            }
            ui.selectable_value(&mut self.lib_mode_albums, true, "Álbumes");
            ui.selectable_value(&mut self.lib_mode_albums, false, "Canciones");
            if ui.button("Agregar carpeta…").clicked() {
                self.add_music_folder();
            }
            if !self.music_folders.is_empty() && ui.button("Actualizar").clicked() {
                self.start_scan();
            }
            if let Some((done, total)) = self.scan_progress {
                ui.colored_label(p.muted, format!("{done} de {total}"));
            }
        });
        ui.add_space(4.0);
    }

    fn draw_album_header(&mut self, ui: &mut Ui, album: &str, artist: &str, p: &Palette) {
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Back, "Volver a los álbumes", false, p).clicked() {
                self.album_filter = None;
                self.library_dirty = true;
            }
            ui.add(egui::Label::new(egui::RichText::new(album).heading()).truncate());
        });
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(p.muted, artist);
            if ui.button("Reproducir").clicked() {
                let ctx = ui.ctx().clone();
                self.play_list(&ctx, self.track_paths(), 0);
            }
            if ui.button("Agregar a la cola").clicked() {
                self.queue.add(self.track_paths());
            }
        });
        ui.add_space(4.0);
    }

    fn track_paths(&self) -> Vec<PathBuf> {
        self.track_cache.iter().map(|t| PathBuf::from(&t.path)).collect()
    }

    fn draw_tracks(&mut self, ui: &mut Ui, p: &Palette) {
        let mut play = None;
        let mut add = None;
        let in_album = self.album_filter.is_some();
        let current = self.track.as_ref().map(|t| t.path.as_path());
        rows(ui, "library-tracks", self.track_cache.len(), |ui, i| {
            let track = &self.track_cache[i];
            let path = Path::new(&track.path);
            let end = fmt_time(track.duration);
            // Dentro de un álbum importa el orden.
            let title = match track.track.filter(|_| in_album) {
                Some(number) => format!("{number}. {}", track.title),
                None => track.title.clone(),
            };
            let mut response = row(ui, &title, &track.artist, &end, current == Some(path), p);
            if let (Some(bitrate), Some(rate)) = (track.bitrate, track.sample_rate) {
                let quality = format!("{bitrate} kbps, {:.1} kHz", rate as f32 / 1000.0);
                response = response.on_hover_text_at_pointer(quality);
            }
            if row_action(ui, &response, Icon::Plus, "Agregar a la cola", p) {
                add = Some(path.to_path_buf());
            } else if response.clicked() {
                play = Some(i);
            }
        });
        if let Some(path) = add {
            self.queue.add(vec![path]);
        }
        if let Some(i) = play {
            let ctx = ui.ctx().clone();
            self.play_list(&ctx, self.track_paths(), i);
        }
    }

    fn draw_albums(&mut self, ui: &mut Ui, p: &Palette) {
        const GAP: f32 = 16.0;
        const CAPTION: f32 = 46.0;
        let width = ui.available_width() - 12.0;
        let columns = ((width + GAP) / (150.0 + GAP)).floor().max(1.0);
        let cell = (width - GAP * (columns - 1.0)) / columns;
        let albums = std::mem::take(&mut self.album_cache);
        let mut clicked = None;

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            let lines = albums.len().div_ceil(columns as usize);
            egui::ScrollArea::vertical()
                .id_salt("library-albums")
                .auto_shrink(false)
                .show_rows(ui, cell + CAPTION, lines, |ui, range| {
                    for line in albums.chunks(columns as usize).skip(range.start).take(range.len()) {
                        ui.horizontal(|ui| {
                            for album in line {
                                if self.draw_album(ui, album, cell, CAPTION, p) {
                                    clicked = Some((album.album.clone(), album.artist.clone()));
                                }
                            }
                        });
                    }
                });
        });
        self.album_cache = albums;
        if clicked.is_some() {
            self.album_filter = clicked;
            self.library_dirty = true;
        }
    }

    fn draw_album(&mut self, ui: &mut Ui, album: &Album, size: f32, caption: f32, p: &Palette) -> bool {
        let (rect, response) = ui.allocate_exact_size(vec2(size, size + caption), Sense::click());
        let cover = Rect::from_min_size(rect.min, vec2(size, size));
        ui.painter().rect_filled(cover, 4.0, p.raised);
        match self.album_cover(ui.ctx(), album) {
            Some(texture) => egui::Image::new(&texture).corner_radius(4).paint_at(ui, cover),
            None => text_in(ui, cover.shrink(8.0), "Sin portada", body(13.0), p.muted, Align::Center),
        }
        if response.hovered() || response.has_focus() {
            let stroke = egui::Stroke::new(2.0, p.accent);
            ui.painter().rect_stroke(cover, 4.0, stroke, egui::StrokeKind::Inside);
        }
        let title = Rect::from_min_size(cover.left_bottom() + vec2(0.0, 5.0), vec2(size, 20.0));
        text_in(ui, title, &album.album, body(14.0), p.ink, Align::Min);
        let artist = title.translate(vec2(0.0, 19.0));
        text_in(ui, artist, &album.artist, body(13.0), p.muted, Align::Min);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, &album.album)
        });
        let summary = format!("{} canciones, {}", album.tracks, fmt_time(album.duration));
        response.on_hover_text_at_pointer(summary).clicked()
    }

    /// Portada del álbum, cargada la primera vez que se ve.
    fn album_cover(&mut self, ctx: &egui::Context, album: &Album) -> Option<egui::TextureHandle> {
        let key = format!("{}|{}", album.album, album.artist);
        self.cover_cache
            .entry(key)
            .or_insert_with_key(|key| {
                let bytes = std::fs::read(album.cover.as_ref()?).ok()?;
                texture(ctx, key, &bytes)
            })
            .clone()
    }
}
