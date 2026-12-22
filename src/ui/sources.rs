//! Fuentes de música de los ajustes: carpetas y cuenta de Spotify.

use eframe::egui::{self, Ui};

use super::form;
use super::theme::Palette;
use super::settings::{folder_row, FolderAction};
use crate::app::RnrApp;
use crate::spotify::{auth, LibraryStatus, PlaybackStatus};
use crate::text;

impl RnrApp {
    pub(super) fn draw_folders(&mut self, ui: &mut Ui, p: &Palette) {
        let mut remove = None;
        let mut open = None;
        if self.prefs.music_folders.is_empty() {
            ui.colored_label(p.muted, "Agrega las carpetas donde guardas tu música.");
        }
        for (i, folder) in self.prefs.music_folders.iter().enumerate() {
            match folder_row(ui, folder, "", true, p) {
                FolderAction::Remove => remove = Some(i),
                FolderAction::Open => open = Some(folder.clone()),
                FolderAction::None => {}
            }
            ui.add_space(4.0);
        }
        if let Some(folder) = open
            && let Err(err) = std::process::Command::new("explorer").arg(&folder).spawn()
        {
            self.notify(format!("No se pudo abrir {folder}: {err}"));
        }
        if let Some(i) = remove {
            let folder = self.prefs.music_folders.remove(i);
            self.notify(format!("Se quitó {folder}. Tus archivos siguen ahí."));
            self.save_config();
            self.restart_watch();
            self.start_scan();
        }
        form::actions(ui, |ui| {
            if form::button(ui, "Agregar carpeta…", true, p).clicked() {
                self.add_music_folder();
            }
            if !self.prefs.music_folders.is_empty() && form::button(ui, "Buscar música nueva", true, p).clicked() {
                self.rescan_library();
            }
            if !self.albums.is_empty() {
                let running = self.cover_progress();
                let button = form::button(ui, "Buscar portadas faltantes", running.is_none(), p);
                if button.on_hover_text("Las busca en iTunes y las guarda en 1000×1000").clicked() {
                    self.find_missing_covers(self.albums.clone());
                }
            }
        });
        if let Some((done, total)) = self.scan_progress {
            let width = form::button_width(ui, text::CANCEL);
            let hint = format!("{done} de {total} archivos");
            if form::row(ui, "Buscando música…", &hint, width, p, |ui| form::button(ui, text::CANCEL, true, p).clicked()) {
                self.cancel_scan();
            }
        }
        if let Some((done, total)) = self.cover_progress() {
            let width = form::button_width(ui, text::CANCEL);
            let hint = format!("{done} de {total} álbumes");
            if form::row(ui, "Buscando portadas…", &hint, width, p, |ui| form::button(ui, text::CANCEL, true, p).clicked()) {
                self.cancel_covers();
            }
        }
    }

    pub(super) fn draw_spotify(&mut self, ui: &mut Ui, p: &Palette) {
        match self.spotify.library.clone() {
            LibraryStatus::NoClientId => return self.draw_spotify_setup(ui, p),
            LibraryStatus::Ready => {}
            LibraryStatus::LoginPending => {
                ui.label("Autoriza el acceso a tu biblioteca en el navegador.");
                if ui.button(text::CANCEL).clicked() {
                    self.spotify.cancel_login(LibraryStatus::LoggedOut);
                }
                return;
            }
            status => {
                if let LibraryStatus::Failed(msg) = status {
                    ui.colored_label(p.danger, format!("No se pudo abrir tu biblioteca: {msg}"));
                }
                if self.spotify.needs_permissions {
                    ui.colored_label(
                        p.danger,
                        "Spotify necesita permisos nuevos (álbumes, artistas, podcasts y otros                          dispositivos). Inicia sesión otra vez para dárselos.",
                    );
                } else {
                    ui.label("Inicia sesión para sumar tus canciones y listas. Requiere Premium.");
                }
                if ui.button("Iniciar sesión").clicked() {
                    self.spotify.login();
                }
                return;
            }
        }
        let action = match &self.spotify.playback {
            PlaybackStatus::Ready => {
                ui.label("Conectado.");
                return;
            }
            PlaybackStatus::Connecting | PlaybackStatus::Reconnecting => {
                ui.label("Conectando…");
                return;
            }
            PlaybackStatus::Off => {
                ui.label("Falta el permiso para reproducir.");
                "Conectar"
            }
            PlaybackStatus::WaitingLogin => {
                ui.label("Autoriza la reproducción en el navegador.");
                text::CANCEL
            }
            PlaybackStatus::Failed(msg) => {
                ui.colored_label(p.danger, format!("Reproducción desconectada: {msg}"));
                "Reconectar"
            }
        };
        if ui.button(action).clicked() {
            if self.spotify.playback == PlaybackStatus::WaitingLogin {
                auth::cancel_login(auth::PLAYBACK_PORT);
            } else {
                self.spotify.connect(true);
            }
        }
    }

    /// Registro de la app de Spotify del usuario, una sola vez.
    fn draw_spotify_setup(&mut self, ui: &mut Ui, p: &Palette) {
        ui.label("Se configura una sola vez y toma unos 2 minutos. Requiere Premium.");
        ui.add_space(4.0);
        ui.label("1. Abre el panel de desarrolladores y pulsa Create app.");
        if ui.button("Abrir panel de Spotify").clicked() {
            let _ = webbrowser::open("https://developer.spotify.com/dashboard");
        }
        ui.label("2. Pega esta dirección en Redirect URI, marca Web API y guarda.");
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(p.muted, auth::REDIRECT_URI);
            if ui.button("Copiar").clicked() {
                ui.ctx().copy_text(auth::REDIRECT_URI.to_owned());
            }
        });
        ui.label("3. Pega aquí el Client ID de tu app.");
        let input = ui.add(
            egui::TextEdit::singleline(&mut self.spotify.client_input)
                .hint_text("Client ID")
                .desired_width(f32::INFINITY),
        );
        let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let save = ui.button("Guardar e iniciar sesión").clicked() || enter;
        let id = self.spotify.client_input.trim().to_owned();
        if save && !id.is_empty() {
            self.spotify.set_client_id(id);
            self.spotify.login();
            self.save_config();
        }
    }
}
