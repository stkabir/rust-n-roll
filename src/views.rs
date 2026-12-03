//! Vistas de biblioteca y listas (F3). Los `impl` de `RnrApp` pueden
//! repartirse por archivos dentro del mismo crate.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::app::{RnrApp, SpotifyStatus, View};
use crate::playlist;

impl RnrApp {
    /// Barra de navegación izquierda estilo WMP.
    pub(crate) fn draw_nav(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("nav"))
            .anchor(egui::Align2::LEFT_TOP, [10.0, 10.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(150))
                    .corner_radius(10)
                    .inner_margin(8)
                    .show(ui, |ui| {
                        ui.set_min_width(92.0);
                        ui.vertical(|ui| {
                            for (label, view) in [
                                ("Ahora", View::NowPlaying),
                                ("Biblioteca", View::Library),
                                ("Listas", View::Playlists),
                                ("Spotify", View::Spotify),
                            ] {
                                let is_active = self.view == view;
                                if ui
                                    .selectable_label(
                                        is_active,
                                        egui::RichText::new(label).size(13.0),
                                    )
                                    .clicked()
                                {
                                    self.view = view;
                                    if view == View::Library {
                                        self.library_dirty = true;
                                    }
                                    if view == View::Playlists {
                                        self.playlists_dirty = true;
                                    }
                                }
                            }
                        });
                    });
            });
    }

    /// Refresca las cachés de la biblioteca (consulta SQL ligera).
    fn refresh_library(&mut self) {
        let Some(lib) = &self.library else {
            self.track_cache.clear();
            self.album_cache.clear();
            return;
        };
        if let Some((album, artist)) = &self.album_filter {
            self.track_cache = lib.album_tracks(album, artist);
        } else {
            self.track_cache = lib.tracks(&self.search, 5000);
        }
        self.album_cache = lib.albums(&self.search, 4000);
    }

    pub(crate) fn draw_library(&mut self, ctx: &egui::Context) {
        if self.library_dirty {
            self.refresh_library();
            self.library_dirty = false;
        }
        let full = ctx.content_rect();
        let queue_w = if self.queue_open { 330.0 } else { 30.0 };
        let width = (full.width() - 116.0 - queue_w).clamp(280.0, 580.0);

        egui::Area::new(egui::Id::unique("library-panel"))
            .anchor(egui::Align2::LEFT_TOP, [116.0, 78.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(215))
                    .corner_radius(12)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_width(width);

                        // Buscador y modo de vista.
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.search)
                                    .hint_text("Buscar título, artista o álbum…")
                                    .desired_width(width * 0.52),
                            )
                            .changed();
                            if ui
                                .selectable_label(self.lib_mode_albums, "Álbumes")
                                .clicked()
                            {
                                self.lib_mode_albums = true;
                            }
                            if ui
                                .selectable_label(!self.lib_mode_albums, "Pistas")
                                .clicked()
                            {
                                self.lib_mode_albums = false;
                            }
                            if self.album_filter.is_some()
                                && ui.small_button("Todo").clicked()
                            {
                                self.album_filter = None;
                                self.library_dirty = true;
                            }
                        });

                        // Carpetas y estado del escaneo.
                        ui.horizontal(|ui| {
                            if ui.button("Agregar carpeta…").clicked() {
                                self.add_music_folder(ctx);
                            }
                            if ui.button("Reescanear").clicked() {
                                self.start_scan();
                            }
                            let count = self
                                .library
                                .as_ref()
                                .map_or(0, |l| l.track_count());
                            let status = match self.scan_progress {
                                Some((a, b)) => format!("escaneando… {a}/{b}"),
                                None => format!("{count} pistas"),
                            };
                            ui.label(
                                egui::RichText::new(status)
                                    .family(egui::FontFamily::Name("mono".into()))
                                    .size(11.0)
                                    .color(egui::Color32::GRAY),
                            );
                        });

                        if let Some((album, artist)) = &self.album_filter {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Álbum: {album} — {artist}"
                                ))
                                .size(12.0)
                                .color(egui::Color32::WHITE),
                            );
                        }
                        ui.separator();

                        let height = (full.height() - 210.0).clamp(180.0, 620.0);
                        egui::ScrollArea::vertical()
                            .max_height(height)
                            .show(ui, |ui| {
                                if self.lib_mode_albums && self.album_filter.is_none() {
                                    self.draw_album_grid(ui, ctx, width);
                                } else {
                                    self.draw_track_list(ui, ctx);
                                }
                            });
                    });
            });
    }

    fn draw_album_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, panel_width: f32) {
        let albums = self.album_cache.clone();
        if albums.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(if self.music_folders.is_empty() {
                        "Agrega una carpeta de música para indexar tu colección."
                    } else if self.scan_progress.is_some() {
                        "Escaneando tu música…"
                    } else {
                        "Sin resultados."
                    })
                    .size(12.5)
                    .color(egui::Color32::GRAY),
                );
            });
            return;
        }
        let cols = ((panel_width / 165.0).floor() as usize).clamp(2, 5);
        egui::Grid::new("album-grid")
            .spacing([10.0, 14.0])
            .num_columns(cols)
            .show(ui, |ui| {
                for (i, album) in albums.iter().enumerate() {
                    let key = format!("{}|{}", album.album, album.artist);
                    let tex = self.album_cover_texture(ctx, &key, album.cover.as_ref());
                    ui.vertical(|ui| {
                        let cover_btn = if let Some(tex) = &tex {
                            ui.add_sized(
                                [148.0, 148.0],
                                egui::Button::image(
                                    egui::Image::new(tex)
                                        .fit_to_exact_size(egui::vec2(146.0, 146.0)),
                                )
                                .corner_radius(8),
                            )
                        } else {
                            ui.add_sized(
                                [148.0, 148.0],
                                egui::Button::new(
                                    egui::RichText::new("Sin portada")
                                        .size(11.0)
                                        .color(egui::Color32::GRAY),
                                )
                                .corner_radius(8),
                            )
                        };
                        if cover_btn.clicked() {
                            self.album_filter =
                                Some((album.album.clone(), album.artist.clone()));
                            self.library_dirty = true;
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&album.album)
                                    .size(12.0)
                                    .color(egui::Color32::WHITE),
                            )
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&album.artist)
                                    .size(11.0)
                                    .color(egui::Color32::GRAY),
                            )
                            .truncate(),
                        );
                        ui.horizontal(|ui| {
                            if ui.small_button("Play").clicked() {
                                self.play_album(ctx, &album.album, &album.artist);
                            }
                            if ui.small_button("+").clicked() {
                                let paths: Vec<PathBuf> = self
                                    .library
                                    .as_ref()
                                    .map(|l| {
                                        l.album_tracks(&album.album, &album.artist)
                                            .into_iter()
                                            .map(|t| PathBuf::from(t.path))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                self.queue.add(paths);
                            }
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · {}",
                                    album.tracks,
                                    Self::fmt_time(album.duration)
                                ))
                                .family(egui::FontFamily::Name("mono".into()))
                                .size(10.5)
                                .color(egui::Color32::GRAY),
                            );
                        });
                    });
                    if (i + 1) % cols == 0 {
                        ui.end_row();
                    }
                }
                ui.end_row();
            });
    }

    fn draw_track_list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let tracks = self.track_cache.clone();
        if tracks.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(if self.music_folders.is_empty() {
                        "Agrega una carpeta de música para indexar tu colección."
                    } else if self.scan_progress.is_some() {
                        "Escaneando tu música…"
                    } else {
                        "Sin resultados."
                    })
                    .size(12.5)
                    .color(egui::Color32::GRAY),
                );
            });
            return;
        }
        let in_album = self.album_filter.is_some();
        let current_path = self
            .track
            .as_ref()
            .map(|t| t.path.to_string_lossy().into_owned());
        for (i, tr) in tracks.iter().enumerate() {
            let is_current = current_path.as_deref() == Some(tr.path.as_str());
            ui.horizontal(|ui| {
                if ui.small_button("+").clicked() {
                    self.queue.add(vec![PathBuf::from(&tr.path)]);
                }
                let mut text = egui::RichText::new(&tr.title).size(12.5);
                if is_current {
                    text = text.color(egui::Color32::WHITE).strong();
                }
                if ui
                    .selectable_label(is_current, text)
                    .double_clicked()
                {
                    let paths: Vec<PathBuf> =
                        tracks.iter().map(|t| PathBuf::from(&t.path)).collect();
                    self.queue.play_from(paths, Some(i));
                    if let Some(path) = self.queue.current().cloned() {
                        if let Err(err) = self.play_path(ctx, &path) {
                            log::error!("No se pudo reproducir: {err:#}");
                        }
                    }
                }
                if in_album
                    && let Some(no) = tr.track
                {
                    ui.label(
                        egui::RichText::new(format!("{no:02}"))
                            .family(egui::FontFamily::Name("mono".into()))
                            .size(11.0)
                            .color(egui::Color32::GRAY),
                    );
                }
                ui.label(
                    egui::RichText::new(&tr.artist)
                        .size(11.0)
                        .color(egui::Color32::GRAY),
                );
                ui.label(
                    egui::RichText::new(&tr.album)
                        .size(11.0)
                        .weak(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut tech = Self::fmt_time(tr.duration);
                    if let Some(bitrate) = tr.bitrate {
                        tech = format!("{tech} · {bitrate} kbps");
                    }
                    if let Some(rate) = tr.sample_rate {
                        tech = format!("{tech} · {} kHz", rate / 1000);
                    }
                    ui.label(
                        egui::RichText::new(tech)
                            .family(egui::FontFamily::Name("mono".into()))
                            .size(11.0)
                            .color(egui::Color32::GRAY),
                    );
                });
            });
        }
    }

    fn play_album(&mut self, ctx: &egui::Context, album: &str, artist: &str) {
        let paths: Vec<PathBuf> = self
            .library
            .as_ref()
            .map(|l| {
                l.album_tracks(album, artist)
                    .into_iter()
                    .map(|t| PathBuf::from(t.path))
                    .collect()
            })
            .unwrap_or_default();
        if paths.is_empty() {
            return;
        }
        self.queue.play_from(paths, Some(0));
        if let Some(path) = self.queue.current().cloned() {
            if let Err(err) = self.play_path(ctx, &path) {
                log::error!("No se pudo reproducir el álbum: {err:#}");
            }
        }
    }

    /// Textura de portada por álbum, cargada bajo demanda y cacheada.
    fn album_cover_texture(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        cover: Option<&String>,
    ) -> Option<egui::TextureHandle> {
        if let Some(cached) = self.cover_cache.get(key) {
            return cached.clone();
        }
        let tex = cover.and_then(|rel| {
            let img = image::open(PathBuf::from(rel)).ok()?;
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels: Vec<egui::Color32> = rgba
                .as_raw()
                .chunks_exact(4)
                .map(|p| {
                    egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])
                })
                .collect();
            Some(ctx.load_texture(
                key.to_owned(),
                egui::ColorImage {
                    size,
                    source_size: egui::Vec2::new(size[0] as f32, size[1] as f32),
                    pixels,
                },
                egui::TextureOptions::LINEAR,
            ))
        });
        self.cover_cache.insert(key.to_string(), tex.clone());
        tex
    }

    // ——— Listas ————————————————————————————————————————————————

    /// Vista de Spotify: Client ID, login, playlists y cola.
    pub(crate) fn draw_spotify(&mut self, ctx: &egui::Context) {
        let full = ctx.content_rect();
        let width = (full.width() - 116.0).clamp(320.0, 460.0);

        egui::Area::new(egui::Id::unique("spotify-panel"))
            .anchor(egui::Align2::LEFT_TOP, [116.0, 78.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(215))
                    .corner_radius(12)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_width(width);

                        // ——— Reproducción (zeroconf) — disponible siempre.
                        match &self.spotify_status {
                            SpotifyStatus::Ready(user) => {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "▶ Reproducción: conectado ({user})"
                                    ))
                                    .size(12.5)
                                    .strong(),
                                );
                            }
                            SpotifyStatus::Pairing => {
                                ui.label(
                                    egui::RichText::new(
                                        "▶ Abre Spotify (celular o escritorio) y elige el \
                                         dispositivo \"Rust'n'Roll\" en el selector de \
                                         dispositivos. Ventana de 3 minutos.",
                                    )
                                    .size(12.0)
                                    .color(egui::Color32::from_rgb(255, 220, 120)),
                                );
                            }
                            SpotifyStatus::Connecting => {
                                ui.label(
                                    egui::RichText::new("▶ Conectando a Spotify…")
                                        .size(12.0)
                                        .color(egui::Color32::GRAY),
                                );
                            }
                            _ => {
                                if ui.button("▶ Emparejar con Spotify").clicked() {
                                    self.connect_spotify();
                                }
                            }
                        }
                        ui.separator();

                        // ——— Biblioteca (Web API / Client ID del usuario).
                        match &self.spotify_status {
                            SpotifyStatus::NoClientId => {
                                // Asistente de un botón: abre el Dashboard,
                                // da el redirect para copiar y conecta.
                                ui.label(
                                    egui::RichText::new(
                                        "Configura tu app de Spotify una sola vez (~2 minutos):",
                                    )
                                    .size(12.5)
                                    .strong(),
                                );
                                ui.add_space(4.0);
                                if ui.button("1 · Abrir el Developer Dashboard").clicked() {
                                    let _ = webbrowser::open(
                                        "https://developer.spotify.com/dashboard",
                                    );
                                }
                                ui.add_space(2.0);
                                ui.label(
                                    egui::RichText::new(
                                        "2 · Ahí: Create app → nombre p. ej. \"Rust'n'Roll\" \
                                         → en Redirect URI pega la de abajo → marca Web API → Save.",
                                    )
                                    .size(12.0)
                                    .color(egui::Color32::GRAY),
                                );
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button("Copiar redirect URI")
                                        .clicked()
                                    {
                                        ctx.copy_text(
                                            crate::spotify::auth::REDIRECT_URI.to_owned(),
                                        );
                                    }
                                    ui.label(
                                        egui::RichText::new(
                                            crate::spotify::auth::REDIRECT_URI,
                                        )
                                        .family(egui::FontFamily::Name("mono".into()))
                                        .size(11.0)
                                        .color(egui::Color32::GRAY),
                                    );
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(
                                        "3 · Pega el Client ID de tu app:",
                                    )
                                    .size(12.0),
                                );
                                ui.horizontal(|ui| {
                                    let id_edit = ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.spotify_client_input,
                                        )
                                        .hint_text("Client ID")
                                        .desired_width(width * 0.6),
                                    );
                                    let guardar = ui.button("Guardar y conectar");
                                    if (guardar.clicked()
                                        || id_edit.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                        && !self.spotify_client_input.trim().is_empty()
                                    {
                                        let id = self.spotify_client_input.trim().to_owned();
                                        self.spotify_client_id = Some(id.clone());
                                        self.spotify_client = Some(Arc::new(Mutex::new(
                                            crate::spotify::auth::build_client(
                                                &id,
                                                crate::config::Config::dir().join("token.json"),
                                            ),
                                        )));
                                        self.spotify_status = SpotifyStatus::Idle;
                                        self.save_config();
                                        // Conectar de una vez.
                                        self.spotify_login();
                                    }
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(
                                        "Requiere Spotify Premium en la cuenta (Spotify \
                                         no permite reproducción a clientes no oficiales \
                                         con cuentas Free).",
                                    )
                                    .size(11.0)
                                    .color(egui::Color32::GRAY),
                                );
                            }
                            SpotifyStatus::Idle | SpotifyStatus::LibraryReady => {
                                if matches!(self.spotify_status, SpotifyStatus::LibraryReady) {
                                    // Token vigente: biblioteca lista sin login.
                                } else {
                                    ui.label(
                                        egui::RichText::new(
                                            "Inicia sesión para ver tus playlists \
                                             y \"Me gusta\" aquí.",
                                        )
                                        .size(12.5),
                                    );
                                    if ui.button("Iniciar sesión con Spotify").clicked() {
                                        self.spotify_login();
                                    }
                                    ui.separator();
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Me gusta (100)").clicked() {
                                        self.spotify_load_list(None);
                                    }
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new("Playlists")
                                        .size(12.0)
                                        .color(egui::Color32::GRAY),
                                );
                                let height = (full.height() - 300.0).clamp(140.0, 420.0);
                                egui::ScrollArea::vertical()
                                    .max_height(height)
                                    .show(ui, |ui| {
                                        let items = self.playlists.clone();
                                        for (id, name) in items {
                                            if ui
                                                .selectable_label(false, egui::RichText::new(&name).size(12.5))
                                                .clicked()
                                            {
                                                self.spotify_load_list(Some(id));
                                            }
                                        }
                                        if !self.playlists_done && ui.button("Más…").clicked() {
                                            self.spotify_more_playlists();
                                        }
                                    });
                            }
                            SpotifyStatus::LoginPending => {
                                ui.label(
                                    egui::RichText::new(
                                        "Esperando el login en tu navegador…",
                                    )
                                    .size(12.5)
                                    .color(egui::Color32::GRAY),
                                );
                            }
                            SpotifyStatus::Connecting | SpotifyStatus::Pairing => {
                                // Estado de reproducción ya mostrado arriba.
                            }
                            SpotifyStatus::Ready(user) => {
                                ui.label(
                                    egui::RichText::new(format!("Conectado: {user}"))
                                        .size(12.5)
                                        .strong(),
                                );
                                ui.separator();
                                ui.horizontal(|ui| {
                                    if ui.button("Me gusta (100)").clicked() {
                                        self.spotify_load_list(None);
                                    }
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new("Playlists")
                                        .size(12.0)
                                        .color(egui::Color32::GRAY),
                                );
                                let height = (full.height() - 300.0).clamp(140.0, 420.0);
                                egui::ScrollArea::vertical()
                                    .max_height(height)
                                    .show(ui, |ui| {
                                        let items = self.playlists.clone();
                                        for (id, name) in items {
                                            if ui
                                                .selectable_label(false, egui::RichText::new(&name).size(12.5))
                                                .clicked()
                                            {
                                                self.spotify_load_list(Some(id));
                                            }
                                        }
                                        if !self.playlists_done && ui.button("Más…").clicked() {
                                            self.spotify_more_playlists();
                                        }
                                    });
                            }
                            SpotifyStatus::Failed(msg) => {
                                ui.label(
                                    egui::RichText::new(format!("Error: {msg}"))
                                        .size(12.0)
                                        .color(egui::Color32::from_rgb(255, 120, 120)),
                                );
                                if ui.button("Reintentar login").clicked() {
                                    self.spotify_login();
                                }
                            }
                        }

                        // Cola de Spotify activa, con las canciones visibles.
                        if !self.spotify_queue.is_empty() {
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!(
                                    "Cola Spotify ({} · {}) — ▶▶/◀◀ avanzan aquí",
                                    self.spotify_queue.len(),
                                    if self.spotify_paused { "pausada" } else { "sonando" }
                                ))
                                .size(11.5)
                                .color(egui::Color32::GRAY),
                            );
                            let height = (full.height() - 300.0).clamp(140.0, 420.0);
                            egui::ScrollArea::vertical()
                                .max_height(height)
                                .show(ui, |ui| {
                                    let items = self.spotify_queue.clone();
                                    let current = self.spotify_index;
                                    for (i, item) in items.iter().enumerate() {
                                        let is_current = current == Some(i);
                                        let mut text = egui::RichText::new(&item.title)
                                            .size(12.5);
                                        if is_current {
                                            text = text
                                                .color(egui::Color32::WHITE)
                                                .strong();
                                        }
                                        ui.horizontal(|ui| {
                                            if ui
                                                .selectable_label(is_current, text)
                                                .clicked()
                                            {
                                                self.spotify_play_index(i);
                                            }
                                            ui.label(
                                                egui::RichText::new(&item.artists)
                                                    .size(11.0)
                                                    .color(egui::Color32::GRAY),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        egui::RichText::new(Self::fmt_time(
                                                            item.duration_ms as f32 / 1000.0,
                                                        ))
                                                        .family(egui::FontFamily::Name(
                                                            "mono".into(),
                                                        ))
                                                        .size(11.0)
                                                        .color(egui::Color32::GRAY),
                                                    );
                                                },
                                            );
                                        });
                                    }
                                });
                        }
                    });
            });
    }

    fn refresh_playlists(&mut self) {
        self.playlist_list.clear();
        let dir = crate::config::Config::dir().join("playlists");
        let Ok(read) = std::fs::read_dir(&dir) else {
            return;
        };
        let mut files: Vec<PathBuf> = read
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("m3u") || ext.eq_ignore_ascii_case("m3u8")
                })
            })
            .collect();
        files.sort();
        for path in files {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "?".to_string());
            self.playlist_list.push((name, path));
        }
    }

    pub(crate) fn draw_playlists(&mut self, ctx: &egui::Context) {
        if self.playlists_dirty {
            self.refresh_playlists();
            self.playlists_dirty = false;
        }
        let full = ctx.content_rect();
        let width = (full.width() - 116.0).clamp(300.0, 420.0);

        egui::Area::new(egui::Id::unique("playlists-panel"))
            .anchor(egui::Align2::LEFT_TOP, [116.0, 78.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(215))
                    .corner_radius(12)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.horizontal(|ui| {
                            if ui.button("Guardar cola…").clicked() {
                                self.save_queue_as_playlist(ctx);
                            }
                            if ui.button("Importar…").clicked() {
                                self.import_playlist();
                            }
                        });
                        ui.separator();
                        if self.playlist_list.is_empty() {
                            ui.vertical_centered(|ui| {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new(
                                        "Sin listas. Guarda la cola o importa un .m3u8.",
                                    )
                                    .size(12.5)
                                    .color(egui::Color32::GRAY),
                                );
                            });
                        }
                        let height = (full.height() - 210.0).clamp(160.0, 620.0);
                        egui::ScrollArea::vertical()
                            .max_height(height)
                            .show(ui, |ui| {
                                let items = self.playlist_list.clone();
                                for (name, path) in items {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .selectable_label(false, egui::RichText::new(&name).size(13.0))
                                            .clicked()
                                        {
                                            match playlist::load(&path) {
                                                Ok(paths) => {
                                                    self.queue.play_from(paths, Some(0));
                                                    if let Some(p) =
                                                        self.queue.current().cloned()
                                                    {
                                                        if let Err(err) =
                                                            self.play_path(ctx, &p)
                                                        {
                                                            log::error!(
                                                                "No se pudo reproducir: {err:#}"
                                                            );
                                                        } else {
                                                            self.view = View::NowPlaying;
                                                        }
                                                    }
                                                }
                                                Err(err) => {
                                                    log::error!("Playlist {}: {err:#}", name)
                                                }
                                            }
                                        }
                                        if ui.small_button("×").clicked() {
                                            if let Err(err) = std::fs::remove_file(&path) {
                                                log::warn!("No se pudo borrar {name}: {err}");
                                            } else {
                                                log::info!("Lista borrada: {name}");
                                            }
                                            self.refresh_playlists();
                                        }
                                    });
                                }
                            });
                    });
            });
    }

    fn save_queue_as_playlist(&mut self, _ctx: &egui::Context) {
        if self.queue.items().is_empty() {
            log::info!("La cola está vacía");
            return;
        }
        let dir = crate::config::Config::dir().join("playlists");
        let _ = std::fs::create_dir_all(&dir);
        let Some(path) = rfd::FileDialog::new()
            .set_title("Guardar lista")
            .set_directory(&dir)
            .add_filter("Playlist M3U", &["m3u8", "m3u"])
            .set_file_name("mi-lista.m3u8")
            .save_file()
        else {
            return;
        };
        let path = ensure_m3u8_ext(path);
        if let Err(err) = playlist::save(&path, self.queue.items()) {
            log::error!("No se pudo guardar la lista: {err:#}");
            return;
        }
        log::info!("Lista guardada: {}", path.display());
        self.refresh_playlists();
    }

    fn import_playlist(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Importar playlist")
            .add_filter("Playlist M3U", &["m3u8", "m3u"])
            .pick_file()
        else {
            return;
        };
        let dir = crate::config::Config::dir().join("playlists");
        let _ = std::fs::create_dir_all(&dir);
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "lista.m3u8".to_string());
        let dest = dir.join(file_name);
        if !dest.is_file()
            && let Err(err) = std::fs::copy(&path, &dest)
        {
            log::error!("No se pudo copiar la playlist: {err:#}");
            return;
        }
        self.refresh_playlists();
    }
}

/// Garantiza extensión .m3u8 en el archivo elegido para guardar.
fn ensure_m3u8_ext(path: PathBuf) -> PathBuf {
    let ok = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("m3u"));
    if ok {
        path
    } else {
        let mut name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "lista".to_string());
        if name.contains('.') {
            while name.contains('.') {
                name = name.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or(name);
            }
        }
        path.with_file_name(format!("{name}.m3u8"))
    }
}
