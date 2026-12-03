//! Listas M3U guardadas en la carpeta de la app.

use std::path::PathBuf;

use eframe::egui::Ui;

use super::theme::Palette;
use super::widgets::{empty, row, row_action, rows, Icon};
use crate::app::RnrApp;
use crate::config::Config;
use crate::playlist;

impl RnrApp {
    fn refresh_playlists(&mut self) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(Config::dir().join("playlists"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| has_m3u_ext(path))
            .collect();
        files.sort();
        self.playlist_list = files
            .into_iter()
            .map(|path| {
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                (name, path)
            })
            .collect();
    }

    pub(super) fn draw_playlists(&mut self, ui: &mut Ui, p: &Palette) {
        if std::mem::take(&mut self.playlists_dirty) {
            self.refresh_playlists();
        }
        ui.heading("Listas");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Guardar la cola…").clicked() {
                self.save_queue_as_playlist();
            }
            if ui.button("Importar…").clicked() {
                self.import_playlist();
            }
        });
        if let Some((name, path)) = self.confirm_delete.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("¿Borrar la lista \"{name}\"?"));
                if ui.button("Borrar").clicked() {
                    if let Err(err) = std::fs::remove_file(&path) {
                        self.notify(format!("No se pudo borrar \"{name}\": {err}"));
                    }
                    self.confirm_delete = None;
                    self.playlists_dirty = true;
                }
                if ui.button("Conservar").clicked() {
                    self.confirm_delete = None;
                }
            });
        }
        if self.playlist_list.is_empty() {
            empty(ui, "Guarda la cola actual o importa un archivo .m3u8.", p);
            return;
        }

        let mut play = None;
        rows(ui, "playlists", self.playlist_list.len(), |ui, i| {
            let entry = &self.playlist_list[i];
            let response = row(ui, &entry.0, "", "", false, p);
            if row_action(ui, &response, Icon::Close, "Borrar lista", p) {
                self.confirm_delete = Some(entry.clone());
            } else if response.clicked() {
                play = Some(entry.clone());
            }
        });
        if let Some((name, path)) = play {
            match playlist::load(&path) {
                Ok(paths) => {
                    let ctx = ui.ctx().clone();
                    self.play_list(&ctx, paths, 0);
                }
                Err(err) => self.notify(format!("No se pudo abrir \"{name}\": {err}")),
            }
        }
    }

    fn save_queue_as_playlist(&mut self) {
        if self.queue.items().is_empty() {
            self.notify("La cola está vacía: agrega canciones antes de guardarla.".into());
            return;
        }
        let dir = Config::dir().join("playlists");
        let _ = std::fs::create_dir_all(&dir);
        let Some(mut path) = rfd::FileDialog::new()
            .set_title("Guardar lista")
            .set_directory(&dir)
            .add_filter("Playlist M3U", &["m3u8", "m3u"])
            .set_file_name("mi-lista.m3u8")
            .save_file()
        else {
            return;
        };
        if !has_m3u_ext(&path) {
            path.as_mut_os_string().push(".m3u8");
        }
        if let Err(err) = playlist::save(&path, self.queue.items()) {
            self.notify(format!("No se pudo guardar la lista: {err}"));
        }
        self.playlists_dirty = true;
    }

    fn import_playlist(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Importar lista")
            .add_filter("Playlist M3U", &["m3u8", "m3u"])
            .pick_file()
        else {
            return;
        };
        let dir = Config::dir().join("playlists");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join(path.file_name().unwrap_or_default());
        if dest.exists() {
            self.notify("Ya tienes una lista con ese nombre.".into());
        } else if let Err(err) = std::fs::copy(&path, &dest) {
            self.notify(format!("No se pudo importar la lista: {err}"));
        }
        self.playlists_dirty = true;
    }
}

fn has_m3u_ext(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8"))
}
