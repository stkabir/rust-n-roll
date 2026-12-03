//! Vista de Spotify: playlists a un lado y canciones al otro.

use eframe::egui::{self, vec2, Align, Layout, Rect, Ui, UiBuilder};

use super::theme::Palette;
use super::widgets::{empty, fmt_time, icon_button, row, rows, Icon};
use crate::app::RnrApp;
use crate::spotify::{auth, LibraryStatus, PlaybackStatus, Playlist};

impl RnrApp {
    pub(super) fn draw_spotify(&mut self, ui: &mut Ui, p: &Palette) {
        match self.spotify.library.clone() {
            LibraryStatus::Ready => {
                self.draw_playback_status(ui, p);
                self.draw_spotify_lists(ui, p);
                return;
            }
            LibraryStatus::NoClientId => return self.draw_spotify_setup(ui, p),
            _ => {}
        }
        ui.heading("Spotify");
        match self.spotify.library.clone() {
            LibraryStatus::LoginPending => {
                ui.label("Autoriza el acceso a tu biblioteca en el navegador.");
                if ui.button("Cancelar").clicked() {
                    self.spotify.cancel_login(LibraryStatus::LoggedOut);
                }
            }
            status => {
                if let LibraryStatus::Failed(msg) = status {
                    ui.colored_label(p.danger, format!("No se pudo abrir tu biblioteca: {msg}"));
                }
                ui.label("Inicia sesión para ver tus playlists.");
                if ui.button("Iniciar sesión").clicked() {
                    self.spotify.login();
                }
            }
        }
    }

    /// Solo aparece cuando hay algo que hacer para poder escuchar.
    fn draw_playback_status(&mut self, ui: &mut Ui, p: &Palette) {
        let (text, action) = match &self.spotify.playback {
            PlaybackStatus::Ready | PlaybackStatus::Connecting => return,
            PlaybackStatus::Off => (
                "Conecta la reproducción para escuchar aquí. Requiere Premium.".to_owned(),
                "Conectar",
            ),
            PlaybackStatus::WaitingLogin => {
                ("Autoriza la reproducción en el navegador.".to_owned(), "Cancelar")
            }
            PlaybackStatus::Failed(msg) => {
                (format!("Reproducción desconectada: {msg}"), "Reconectar")
            }
        };
        egui::Frame::new()
            .fill(p.raised)
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(text);
                    if ui.button(action).clicked() {
                        if self.spotify.playback == PlaybackStatus::WaitingLogin {
                            auth::cancel_login(auth::PLAYBACK_PORT);
                        } else {
                            self.spotify.connect(true);
                        }
                    }
                });
            });
    }

    fn draw_spotify_lists(&mut self, ui: &mut Ui, p: &Palette) {
        let full = ui.available_rect_before_wrap();
        if full.width() < 560.0 {
            // Una columna a la vez.
            if self.spotify.open.is_some() {
                self.draw_spotify_tracks(ui, true, p);
            } else {
                self.draw_spotify_playlists(ui, p);
            }
            return;
        }
        let split = full.left() + (full.width() * 0.3).clamp(180.0, 260.0);
        let column = |rect: Rect| {
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min))
        };
        ui.scope_builder(column(full.with_max_x(split)), |ui| {
            self.draw_spotify_playlists(ui, p);
        });
        ui.scope_builder(column(full.with_min_x(split + 24.0)), |ui| {
            self.draw_spotify_tracks(ui, false, p);
        });
    }

    fn draw_spotify_playlists(&mut self, ui: &mut Ui, p: &Palette) {
        let liked = Playlist { uri: None, name: "Canciones que me gustan".into() };
        let mut clicked = None;
        let spotify = &self.spotify;
        rows(ui, "spotify-playlists", spotify.playlists.len() + 1, |ui, i| {
            let playlist = if i == 0 { &liked } else { &spotify.playlists[i - 1] };
            let open = spotify.open.as_ref().is_some_and(|o| o.playlist == *playlist);
            let response = ui
                .scope(|ui| {
                    // La lista abierta se marca con el fondo, no como "sonando".
                    if open {
                        let rect = Rect::from_min_size(
                            ui.cursor().min,
                            vec2(ui.available_width(), super::widgets::ROW_HEIGHT),
                        );
                        ui.painter().rect_filled(rect, 6.0, p.raised);
                    }
                    row(ui, &playlist.name, "", "", false, p)
                })
                .inner;
            if response.clicked() {
                clicked = Some(playlist.clone());
            }
        });
        if let Some(playlist) = clicked {
            self.spotify.open(playlist);
        }
    }

    fn draw_spotify_tracks(&mut self, ui: &mut Ui, back: bool, p: &Palette) {
        let Some(open) = &self.spotify.open else {
            empty(ui, "Elige una playlist para ver sus canciones.", p);
            return;
        };
        let mut close = false;
        let mut play = None;
        ui.horizontal(|ui| {
            if back {
                close = icon_button(ui, Icon::Back, "Volver a las playlists", false, p).clicked();
            }
            ui.add(egui::Label::new(egui::RichText::new(&open.playlist.name).heading()).truncate());
        });
        match &open.items {
            None => empty(ui, "Cargando canciones…", p),
            Some(items) if items.is_empty() => empty(ui, "Esta lista no tiene canciones.", p),
            Some(items) => {
                let now = self.spotify.now().map(|t| t.uri.as_str());
                rows(ui, "spotify-tracks", items.len(), |ui, i| {
                    let item = &items[i];
                    let end = fmt_time(item.duration_ms as f32 / 1000.0);
                    let current = now == Some(item.uri.as_str());
                    if row(ui, &item.title, &item.artists, &end, current, p).clicked() {
                        play = Some((items.clone(), i));
                    }
                });
            }
        }
        if close {
            self.spotify.open = None;
        }
        if let Some((items, i)) = play {
            self.spotify.queue = items;
            self.play_spotify(i, true);
        }
    }

    /// Registro de la app de Spotify del usuario, una sola vez.
    fn draw_spotify_setup(&mut self, ui: &mut Ui, p: &Palette) {
        ui.heading("Conecta tu biblioteca de Spotify");
        ui.label("Se hace una sola vez y toma unos 2 minutos.");
        ui.add_space(8.0);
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
        ui.horizontal_wrapped(|ui| {
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.spotify.client_input)
                    .hint_text("Client ID")
                    .desired_width(280.0),
            );
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let save = ui.button("Guardar e iniciar sesión").clicked() || enter;
            let id = self.spotify.client_input.trim().to_owned();
            if save && !id.is_empty() {
                self.spotify.set_client_id(id);
                self.spotify.login();
                self.save_config();
            }
        });
    }
}
