//! Listas guardadas en este equipo: elegir una para agregar canciones y cambiar
//! su nombre.

use std::path::Path;

use eframe::egui::{self, vec2, Id, Key, Ui};

use super::theme::{display, visuals, Palette};
use super::widgets::{menu_item, menu_line, menu_note};
use crate::app::{song_count, PlaylistSource, RnrApp};
use crate::song::Song;

impl RnrApp {
    /// Pregunta a qué lista agregar estas canciones.
    pub(super) fn pick_playlist(&mut self, songs: Vec<Song>) {
        self.list_name.clear();
        self.picking = Some(songs);
    }

    pub(super) fn draw_playlist_picker(&mut self, ui: &Ui, p: &Palette) {
        let Some(songs) = self.picking.take() else {
            return;
        };
        let frame = egui::Frame::new()
            .fill(p.menu)
            .stroke(egui::Stroke::new(1.0, p.line))
            .corner_radius(12)
            .inner_margin(12);
        let mut create = false;
        let mut chosen = None;
        let mut chosen_remote: Option<(String, String)> = None;
        let has_spotify = songs.iter().any(Song::is_spotify);
        let modal = egui::Modal::new(Id::unique("playlist-picker")).frame(frame).show(ui.ctx(), |ui| {
            ui.set_width(300.0);
            *ui.visuals_mut() = visuals(p);
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            ui.label(egui::RichText::new("Agregar a una lista").font(display(17.0)).color(p.mark));
            // Listo para escribir en cuanto se abre.
            let focus = ui.memory(|m| m.focused()).is_none();
            create = name_field(ui, &mut self.list_name, "Crear", focus, p);
            menu_line(ui, p);
            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                let mut any = false;
                for list in &self.playlists {
                    match &list.source {
                        PlaylistSource::File(path) => {
                            any = true;
                            if menu_item(ui, &list.name, false, p) {
                                chosen = Some((list.name.clone(), path.clone()));
                            }
                        }
                        // Solo canciones de Spotify caben en una lista de Spotify.
                        PlaylistSource::Spotify(uri) if has_spotify && self.spotify.can_edit(uri) => {
                            any = true;
                            if menu_item(ui, &format!("{} (Spotify)", list.name), false, p) {
                                chosen_remote = Some((list.name.clone(), uri.clone()));
                            }
                        }
                        _ => {}
                    }
                }
                if !any {
                    menu_note(ui, "Todavía no tienes listas en este equipo.", p);
                }
            });
        });
        if let Some((name, path)) = chosen {
            self.add_to_playlist(&name, &path, songs);
        } else if let Some((name, uri)) = chosen_remote {
            let ids: Vec<String> =
                songs.iter().filter(|s| s.id.starts_with("spotify:track:")).map(|s| s.id.clone()).collect();
            let skipped = songs.len() - ids.len();
            self.spotify.add_to_playlist(uri, ids.clone());
            let mut text = format!("{} en \"{name}\".", song_count(ids.len()));
            if skipped > 0 {
                text.push_str(&format!(" {skipped} no son de Spotify y no se agregaron."));
            }
            self.notify(text);
        } else if !(create && self.create_playlist(&songs)) && !modal.should_close() {
            self.picking = Some(songs);
        }
    }

    /// Campo para cambiar el nombre de la lista abierta.
    pub(super) fn draw_rename(&mut self, ui: &mut Ui, title: &str, path: &Path, p: &Palette) {
        // Lo escrito se guarda con el menú, y empieza con el nombre actual.
        let id = Id::unique(("rename", title));
        let mut name = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| title.to_owned());
        menu_note(ui, "Nombre de la lista", p);
        let save = name_field(ui, &mut name, "Cambiar", false, p);
        ui.data_mut(|d| d.insert_temp(id, name.clone()));
        menu_line(ui, p);
        if save && name.trim() != title {
            self.rename_playlist(path, &name);
            ui.data_mut(|d| d.remove::<String>(id));
            ui.close();
        }
    }
}

/// Campo de nombre con su botón. Devuelve si se aceptó.
pub fn name_field(ui: &mut Ui, name: &mut String, action: &str, focus: bool, p: &Palette) -> bool {
    ui.horizontal(|ui| {
        let field = egui::TextEdit::singleline(name)
            .hint_text("Nombre")
            .margin(egui::Margin::symmetric(10, 8))
            .desired_width(ui.available_width() - 78.0 - 6.0);
        let field = ui.add(field);
        if focus {
            field.request_focus();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let text = egui::RichText::new(action).color(p.on_accent);
        let size = vec2(78.0, field.rect.height());
        enter | ui.add(egui::Button::new(text).fill(p.accent).min_size(size)).clicked()
    })
    .inner
}
