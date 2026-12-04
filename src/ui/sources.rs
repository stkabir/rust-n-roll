//! Fuentes de música: carpetas y cuenta de Spotify, en un solo lugar.

use eframe::egui::{self, Ui};

use super::theme::{display, Palette};
use super::widgets::{row, row_action, Icon};
use crate::app::RnrApp;
use crate::spotify::{auth, LibraryStatus, PlaybackStatus};

impl RnrApp {
    pub(super) fn draw_sources(&mut self, ui: &mut Ui, p: &Palette) {
        egui::ScrollArea::vertical().id_salt("sources").auto_shrink(false).show(ui, |ui| {
            self.draw_folders(ui, p);
            ui.add_space(20.0);
            ui.label(egui::RichText::new("Spotify").font(display(17.0)).color(p.mark));
            self.draw_spotify(ui, p);
        });
    }

    fn draw_folders(&mut self, ui: &mut Ui, p: &Palette) {
        ui.label(egui::RichText::new("Carpetas").font(display(17.0)).color(p.mark));
        let mut remove = None;
        for (i, folder) in self.music_folders.iter().enumerate() {
            let response = row(ui, folder, "", "", false, p);
            if row_action(ui, &response, 22.0, Icon::Close, "Quitar carpeta", p) {
                remove = Some(i);
            }
        }
        if let Some(i) = remove {
            let folder = self.music_folders.remove(i);
            self.notify(format!("Se quitó {folder}. Tus archivos siguen ahí."));
            self.save_config();
            self.start_scan();
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Agregar carpeta…").clicked() {
                self.add_music_folder();
            }
            if !self.music_folders.is_empty() && ui.button("Buscar música nueva").clicked() {
                self.start_scan();
            }
            if let Some((done, total)) = self.scan_progress {
                ui.colored_label(p.muted, format!("{done} de {total}"));
            }
        });
    }

    fn draw_spotify(&mut self, ui: &mut Ui, p: &Palette) {
        match self.spotify.library.clone() {
            LibraryStatus::NoClientId => return self.draw_spotify_setup(ui, p),
            LibraryStatus::Ready => {}
            LibraryStatus::LoginPending => {
                ui.label("Autoriza el acceso a tu biblioteca en el navegador.");
                if ui.button("Cancelar").clicked() {
                    self.spotify.cancel_login(LibraryStatus::LoggedOut);
                }
                return;
            }
            status => {
                if let LibraryStatus::Failed(msg) = status {
                    ui.colored_label(p.danger, format!("No se pudo abrir tu biblioteca: {msg}"));
                }
                ui.label("Inicia sesión para sumar tus canciones y listas. Requiere Premium.");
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
            PlaybackStatus::Connecting => {
                ui.label("Conectando…");
                return;
            }
            PlaybackStatus::Off => {
                ui.label("Falta el permiso para reproducir.");
                "Conectar"
            }
            PlaybackStatus::WaitingLogin => {
                ui.label("Autoriza la reproducción en el navegador.");
                "Cancelar"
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
