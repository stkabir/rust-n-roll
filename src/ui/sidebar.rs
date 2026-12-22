//! Columna izquierda: navegación, biblioteca y cuenta.

use eframe::egui::{
    self, vec2, Align, Color32, Layout, Popup, PopupCloseBehavior, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};

use super::songs::{media_card, media_row, paint_cover, HEIGHT};
use super::theme::{body, display, Palette};
use super::transport::BarTool;
use super::widgets::{
    action_at, chip, describe, empty, grid_cells, grid_toggle, icon_button, menu, menu_item, menu_line, menu_note,
    paint_icon, scroll_grid, scroll_rows, text_in, Icon, CARD_GAP,
};
use crate::app::{song_count, Page, PlayingFrom, PlaylistSource, RnrApp, Tab};
use crate::art::ArtCache;
use crate::avatar::Source;
use crate::spotify::LibraryStatus;
use crate::text;

const ACCOUNT_HEIGHT: f32 = 52.0;
/// Ancho mínimo de las tarjetas en la columna.
const CARD: f32 = 92.0;

impl RnrApp {
    /// `rail`: solo iconos. `narrow`: no cabe la columna completa.
    pub(super) fn draw_sidebar(&mut self, ui: &mut Ui, rail: bool, narrow: bool, p: &Palette) {
        let full = ui.available_rect_before_wrap();
        let (top, bottom) = full.split_top_bottom_at_y(full.bottom() - ACCOUNT_HEIGHT);
        let mut account = ui.new_child(UiBuilder::new().max_rect(bottom));
        self.draw_account(&mut account, rail, p);

        let layout = Layout::top_down(if rail { Align::Center } else { Align::Min });
        ui.scope_builder(UiBuilder::new().max_rect(top).layout(layout), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(top));
            ui.spacing_mut().item_spacing.y = 2.0;
            self.draw_brand(ui, rail, narrow, p);
            if nav(ui, Icon::Home, "Inicio", self.page == Page::Home, rail, p) {
                self.page = Page::Home;
                self.show_content();
            }
            if nav(ui, Icon::Search, "Buscar", self.page == Page::Search, rail, p) {
                self.open_search();
            }
            let row = ui.available_rect_before_wrap();
            if nav(ui, Icon::Library, text::LIBRARY, self.page == Page::Songs, rail, p) {
                self.show_tracks(Page::Songs);
            }
            if rail {
                // El engrane de la cuenta no cabe aquí.
                if nav(ui, Icon::Settings, "Ajustes (Ctrl+,)", self.page == Page::Settings, rail, p) {
                    self.open_settings();
                }
                menu_line(ui, p);
                self.draw_playlist_covers(ui, p);
                return;
            }
            // Van encima de la fila, para recibir sus propios clics.
            let place = Rect::from_min_size(row.right_top() + vec2(-70.0, 4.0), vec2(64.0, 32.0));
            let layout = Layout::left_to_right(Align::Center);
            let mut corner = ui.new_child(UiBuilder::new().max_rect(place).layout(layout));
            corner.spacing_mut().item_spacing.x = 0.0;
            if grid_toggle(&mut corner, &mut self.prefs.grid_library, p) {
                self.save_config();
            }
            self.draw_add_button(&mut corner, p);
            ui.add_space(8.0);
            self.draw_library(ui, p);
        });
    }

    /// Logo, nombre de la app y el botón que minimiza la columna.
    fn draw_brand(&mut self, ui: &mut Ui, rail: bool, narrow: bool, p: &Palette) {
        const LOGO: f32 = 34.0;
        let width = if rail { LOGO } else { ui.available_width() };
        let (rect, _) = ui.allocate_exact_size(vec2(width, LOGO + 8.0), Sense::hover());
        let x = if rail { rect.center().x } else { rect.left() + 22.0 };
        let logo = Rect::from_center_size(Pos2::new(x, rect.top() + LOGO / 2.0), Vec2::splat(LOGO));
        egui::Image::new(&self.logo).paint_at(ui, logo);
        if !rail {
            let name = Rect::from_min_max(logo.right_top() + vec2(10.0, 0.0), rect.max - vec2(40.0, 8.0));
            text_in(ui, name, text::APP_NAME, display(18.0), p.mark, Align::Min);
        }
        let toggled = if rail {
            !narrow && icon_button(ui, Icon::Sidebar, "Abrir columna", false, p).clicked()
        } else {
            let place = Rect::from_min_size(rect.right_top() + vec2(-38.0, 1.0), vec2(32.0, 32.0));
            let mut corner = ui.new_child(UiBuilder::new().max_rect(place));
            icon_button(&mut corner, Icon::Sidebar, "Minimizar columna", false, p).clicked()
        };
        if toggled {
            self.prefs.mini_sidebar = !self.prefs.mini_sidebar;
            self.save_config();
        }
    }

    fn draw_add_button(&mut self, ui: &mut Ui, p: &Palette) {
        let add = icon_button(ui, Icon::Plus, "Agregar música", false, p);
        menu(Popup::menu(&add), 210.0, p, |ui| {
            if menu_item(ui, "Abrir archivos… (Ctrl+O)", false, p) {
                self.open_file();
            }
            if menu_item(ui, "Agregar carpeta…", false, p) {
                self.add_music_folder();
            }
            if menu_item(ui, "Importar lista…", false, p) {
                self.import_playlist();
            }
            if !self.prefs.music_folders.is_empty() && menu_item(ui, "Actualizar biblioteca (F5)", false, p) {
                self.rescan_library();
            }
        });
    }

    fn draw_library(&mut self, ui: &mut Ui, p: &Palette) {
        let podcasts = self.spotify.library == LibraryStatus::Ready && !self.spotify.is_offline();
        let visible: Vec<Tab> = Tab::ALL
            .into_iter()
            .filter(|&tab| tab != Tab::Podcasts || podcasts)
            .filter(|tab| !self.prefs.hidden_tabs.iter().any(|key| key == tab.key()))
            .collect();
        // La pestaña abierta se ocultó: pasa a la primera que se ve.
        if !visible.contains(&self.tab) {
            match visible.first() {
                Some(&tab) => self.tab = tab,
                None => return,
            }
        }
        // Con una sola pestaña no hace falta elegir.
        if visible.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for &tab in &visible {
                    if chip(ui, tab.label(), self.tab == tab, p) {
                        self.tab = tab;
                    }
                }
            });
        }
        ui.add_space(6.0);
        match self.tab {
            Tab::Playlists => self.draw_playlists(ui, p),
            Tab::Albums => self.draw_groups(ui, "Álbum", p),
            Tab::Artists => self.draw_groups(ui, "Artista", p),
            Tab::Podcasts => self.draw_groups(ui, "Podcast", p),
            Tab::Folders => self.draw_groups(ui, "Carpeta", p),
            Tab::Genres => self.draw_groups(ui, "Género", p),
            Tab::Years => self.draw_groups(ui, "Año", p),
        }
    }

    /// Nombre de la lista abierta; vacío si no hay.
    /// La lista de la barra lateral que se ve en la página.
    pub(super) fn shown_list(&self) -> Option<PlayingFrom> {
        match (self.page, &self.opened) {
            (Page::Songs, _) => Some(PlayingFrom::All),
            (Page::Opened, Some(o)) if o.kind == "Lista" => Some(PlayingFrom::Playlist(o.title.clone())),
            (Page::Opened, Some(o)) => {
                Some(PlayingFrom::Group(o.kind, o.title.clone(), o.author.clone()))
            }
            _ => None,
        }
    }

    /// La música que suena salió de esta lista.
    fn plays(&self, from: &PlayingFrom) -> bool {
        self.wants_play() && self.playing_from.as_ref() == Some(from)
    }

    fn opened_title(&self) -> String {
        match (self.page, &self.opened) {
            (Page::Opened, Some(opened)) => opened.title.clone(),
            _ => String::new(),
        }
    }

    /// Portadas de las listas, para la columna reducida a iconos.
    fn draw_playlist_covers(&mut self, ui: &mut Ui, p: &Palette) {
        const COVER: f32 = 40.0;
        let current = self.opened_title();
        let pinned: Vec<bool> =
            self.playlists.iter().map(|list| self.is_pinned(&list.source)).collect();
        let (mut open, mut pin) = (None, None);
        let (playlists, art) = (&self.playlists, &mut self.art);
        scroll_rows(ui, "playlist-covers", COVER + 6.0, playlists.len(), |ui, i| {
            let playlist = &playlists[i];
            let size = vec2(ui.available_width(), COVER + 6.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let cover = Rect::from_center_size(rect.center(), Vec2::splat(COVER));
            paint_cover(ui, cover, playlist.art.as_deref(), art, p);
            if response.hovered() || response.has_focus() || playlist.name == current {
                let stroke = Stroke::new(2.0, p.accent);
                ui.painter().rect_stroke(cover, 6.0, stroke, egui::StrokeKind::Inside);
            }
            describe(&response, &playlist.name);
            menu(Popup::context_menu(&response), 150.0, p, |ui| {
                let label = if pinned[i] { text::UNPIN } else { text::PIN };
                if menu_item(ui, label, false, p) {
                    pin = Some(playlist.source.clone());
                }
            });
            if response.on_hover_text(&playlist.name).clicked() {
                open = Some(playlist.clone());
            }
        });
        if let Some(source) = pin {
            self.toggle_pin(&source);
        }
        if let Some(playlist) = open {
            self.open_playlist(&playlist);
        }
    }

    fn draw_playlists(&mut self, ui: &mut Ui, p: &Palette) {
        let mut open = None;
        let mut delete = None;
        let mut all = false;
        let current = self.opened_title();
        let grid = self.prefs.grid_library;
        let pinned: Vec<bool> =
            self.playlists.iter().map(|list| self.is_pinned(&list.source)).collect();
        let mut pin = None;
        let all_playing = self.plays(&PlayingFrom::All);
        let playing: Vec<bool> = self
            .playlists
            .iter()
            .map(|list| self.plays(&PlayingFrom::Playlist(list.name.clone())))
            .collect();
        let (playlists, art) = (&self.playlists, &mut self.art);
        let count = song_count(self.songs.len());
        let on_songs = self.page == Page::Songs;
        media_list(ui, "playlists", grid, playlists.len() + 1, |ui, i, cell| {
            let Some(i) = i.checked_sub(1) else {
                let title = text::ALL_SONGS;
                all = media(ui, cell, None, title, &count, on_songs, all_playing, art, p).clicked();
                return;
            };
            let playlist = &playlists[i];
            let detail = match &playlist.source {
                PlaylistSource::Liked | PlaylistSource::Spotify(_) => "Spotify",
                PlaylistSource::File(_) => text::ON_THIS_PC,
            };
            let key = playlist.art.as_deref();
            let active = playlist.name == current;
            let response =
                media(ui, cell, key, &playlist.name, detail, active, playing[i], art, p);
            // En las tarjetas, los botones van en la esquina de la portada.
            let spot = match cell {
                Some(_) => response.rect.right_top() + vec2(-19.0, 19.0),
                None => response.rect.right_center() - vec2(22.0, 0.0),
            };
            let label = if pinned[i] { text::UNPIN } else { text::PIN };
            if action_at(ui, &response, spot, Icon::Pin, label, p) {
                pin = Some(playlist.source.clone());
            } else if let PlaylistSource::File(path) = &playlist.source
                && action_at(ui, &response, spot - vec2(32.0, 0.0), Icon::Close, "Borrar lista", p)
            {
                delete = Some((playlist.name.clone(), path.clone()));
            } else if response.clicked() {
                open = Some(playlist.clone());
            }
            if pinned[i] && !response.contains_pointer() {
                if cell.is_some() {
                    ui.painter().circle_filled(spot, 13.0, p.raised);
                }
                paint_icon(ui.painter(), spot, Icon::Pin, p.mark);
            }
        });
        if let Some(source) = pin {
            self.toggle_pin(&source);
        }
        if all {
            self.show_tracks(Page::Songs);
        }
        if let Some((name, path)) = delete {
            self.delete_playlist(&name, &path);
        }
        if let Some(playlist) = open {
            self.open_playlist(&playlist);
        }
    }

    fn draw_groups(&mut self, ui: &mut Ui, kind: &'static str, p: &Palette) {
        let (none, none_remote) = (Vec::new(), Vec::new());
        let groups = match kind {
            "Artista" => &self.artists,
            "Carpeta" => &self.folders,
            "Género" => &self.genres,
            "Año" => &self.years,
            "Podcast" => &none,
            _ => &self.albums,
        };
        // Los de Spotify van después de los que están en este equipo.
        let remote = match kind {
            "Álbum" => &self.spotify.albums,
            "Artista" => &self.spotify.artists,
            "Podcast" => &self.spotify.shows,
            _ => &none_remote,
        };
        if groups.is_empty() && remote.is_empty() {
            let text = match kind {
                "Podcast" => "Tus podcasts guardados aparecen aquí.",
                _ => "Tu música guardada aparece aquí.",
            };
            empty(ui, text, p);
            return;
        }
        let current = match (self.page, &self.opened) {
            (Page::Opened, Some(opened)) if opened.kind == kind => {
                Some((opened.title.as_str(), opened.author.as_str()))
            }
            _ => None,
        };
        let (mut open, mut open_remote, mut rescan) = (None, None, false);
        let playing: Vec<bool> = groups
            .iter()
            .map(|g| (g.title.clone(), g.detail.clone()))
            .chain(remote.iter().map(|r| (r.name.clone(), r.detail.clone())))
            .map(|(title, detail)| self.plays(&PlayingFrom::Group(kind, title, detail)))
            .collect();
        let (grid, art) = (self.prefs.grid_library, &mut self.art);
        media_list(ui, kind, grid, groups.len() + remote.len(), |ui, i, cell| {
            let Some(r) = i.checked_sub(groups.len()) else {
                let group = &groups[i];
                let key = group.songs.iter().find_map(|s| s.art.as_deref());
                let detail = match group.detail.as_str() {
                    "" => song_count(group.songs.len()),
                    detail => detail.to_owned(),
                };
                let active = current == Some((group.title.as_str(), group.detail.as_str()));
                let response = media(ui, cell, key, &group.title, &detail, active, playing[i], art, p);
                if kind == "Carpeta" {
                    menu(Popup::context_menu(&response), 150.0, p, |ui| {
                        if menu_item(ui, "Volver a leer", false, p) {
                            rescan = true;
                        }
                    });
                }
                if response.clicked() {
                    open = Some(group.clone());
                }
                return;
            };
            let item = &remote[r];
            let active = current == Some((item.name.as_str(), item.detail.as_str()));
            let detail = match (kind, item.detail.as_str()) {
                ("Podcast", _) => "Podcast",
                ("Artista", _) => "Artista en Spotify",
                (_, "") => "Spotify",
                (_, detail) => detail,
            };
            let key = item.art.as_deref();
            if media(ui, cell, key, &item.name, detail, active, playing[i], art, p).clicked() {
                open_remote = Some(item.clone());
            }
        });
        if rescan {
            self.rescan_library();
        }
        if let Some(item) = open_remote {
            self.open_remote(kind, &item);
        }
        if let Some(group) = open {
            self.open_group(kind, &group);
        }
    }

    fn draw_account(&mut self, ui: &mut Ui, rail: bool, p: &Palette) {
        let size = vec2(ui.available_width(), ACCOUNT_HEIGHT - 4.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        if response.hovered() {
            ui.painter().rect_filled(rect, 10.0, p.raised);
        }
        if response.has_focus() {
            let stroke = Stroke::new(1.5, p.accent);
            ui.painter().rect_stroke(rect, 10.0, stroke, egui::StrokeKind::Inside);
        }
        let center = if rail { rect.center() } else { rect.left_center() + vec2(26.0, 0.0) };
        self.paint_avatar(ui, center, p);
        if !rail {
            let name = match self.spotify.profile.name.as_str() {
                "" => "Cuenta",
                name => name,
            };
            let status = match self.spotify.library {
                _ if self.spotify.is_offline() => "Sin conexión",
                LibraryStatus::Ready => "Spotify conectado",
                LibraryStatus::NoClientId => "Conecta Spotify",
                LibraryStatus::LoginPending => "Autoriza en el navegador",
                _ => "Inicia sesión en Spotify",
            };
            let text = rect.with_min_x(center.x + 32.0).with_max_x(rect.right() - 42.0);
            let (above, below) = text.split_top_bottom_at_y(text.center().y);
            let above = above.with_min_y(above.bottom() - 19.0);
            text_in(ui, above, name, body(14.0), p.ink, Align::Min);
            text_in(ui, below.with_max_y(below.top() + 17.0), status, body(12.0), p.muted, Align::Min);
        }
        describe(&response, "Cuenta y ajustes");
        // Los clics en el campo de la dirección no deben cerrarlo.
        let popup = Popup::menu(&response)
            .gap(4.0)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        menu(popup, 250.0, p, |ui| self.draw_account_menu(ui, p));
        if !rail {
            // Va encima de la fila, para recibir sus propios clics.
            let place = Rect::from_center_size(rect.right_center() - vec2(22.0, 0.0), vec2(32.0, 32.0));
            let mut corner = ui.new_child(UiBuilder::new().max_rect(place));
            let active = self.page == Page::Settings;
            if icon_button(&mut corner, Icon::Settings, "Ajustes (Ctrl+,)", active, p).clicked() {
                self.open_settings();
            }
        }
    }

    /// Foto elegida, la de Spotify o la inicial del nombre, con un punto que
    /// indica si Spotify está conectado.
    fn paint_avatar(&mut self, ui: &Ui, center: Pos2, p: &Palette) {
        const RADIUS: f32 = 17.0;
        let profile = &self.spotify.profile;
        let photo = self
            .avatar
            .texture
            .clone()
            .or_else(|| profile.art.as_deref().and_then(|key| self.art.get(key)));
        let place = Rect::from_center_size(center, Vec2::splat(RADIUS * 2.0));
        let painter = ui.painter();
        painter.circle_stroke(center, RADIUS + 3.0, Stroke::new(1.5, p.mark));
        // También detrás de la foto, que puede ser transparente.
        painter.circle_filled(center, RADIUS - 0.5, p.accent);
        if let Some(texture) = photo {
            egui::Image::new(&texture).corner_radius(RADIUS as u8).paint_at(ui, place);
        } else {
            match profile.name.chars().next() {
                Some(initial) => {
                    let initial = initial.to_uppercase().to_string();
                    text_in(ui, place, &initial, display(17.0), p.on_accent, Align::Center);
                }
                None => paint_icon(painter, center, Icon::Person, p.on_accent),
            }
        }
        let dot = center + vec2(13.0, 13.0);
        painter.circle_filled(dot, 6.5, p.far);
        if self.spotify.library == LibraryStatus::Ready {
            painter.circle_filled(dot, 4.5, Color32::from_rgb(30, 190, 95));
        } else {
            painter.circle_stroke(dot, 3.8, Stroke::new(1.5, p.muted));
        }
    }

    fn draw_account_menu(&mut self, ui: &mut Ui, p: &Palette) {
        match self.spotify.library {
            LibraryStatus::LoggedOut | LibraryStatus::Failed(_)
                if menu_item(ui, "Iniciar sesión en Spotify", false, p) =>
            {
                self.spotify.login();
                ui.close();
            }
            LibraryStatus::LoginPending if menu_item(ui, "Cancelar inicio de sesión", false, p) => {
                self.spotify.cancel_login(LibraryStatus::LoggedOut);
                ui.close();
            }
            _ => {}
        }
        // Ajustes tiene su engrane junto a la cuenta. Estas dos solo van aquí si
        // no están en la barra.
        let pages = [(BarTool::Equalizer, Page::Equalizer), (BarTool::Themes, Page::Themes)];
        let missing: Vec<_> = pages.into_iter().filter(|(tool, _)| !self.tool_shown(*tool)).collect();
        if !missing.is_empty() {
            for (tool, page) in missing {
                if menu_item(ui, tool.label(), self.page == page, p) {
                    self.page = page;
                    self.show_page();
                    ui.close();
                }
            }
            menu_line(ui, p);
        }
        self.draw_avatar_menu(ui, p);
    }

    fn draw_avatar_menu(&mut self, ui: &mut Ui, p: &Palette) {
        if menu_item(ui, "Elegir foto…", false, p) {
            ui.close();
            self.choose_avatar();
        }
        if self.avatar.texture.is_some() && menu_item(ui, "Quitar foto", false, p) {
            ui.close();
            if let Err(err) = self.avatar.remove() {
                self.notify(format!("No se pudo quitar la foto: {err}"));
            }
        }
        let mut save = false;
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.avatar.url)
                .hint_text("https:// de una imagen")
                .margin(egui::Margin::symmetric(10, 8))
                .desired_width(ui.available_width() - 56.0 - 6.0);
            let field = ui.add(field);
            save = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let text = egui::RichText::new("Usar").color(p.on_accent);
            let size = vec2(56.0, field.rect.height());
            save |= ui.add(egui::Button::new(text).fill(p.accent).min_size(size)).clicked();
        });
        if save && !self.avatar.url.trim().is_empty() {
            let url = std::mem::take(&mut self.avatar.url);
            self.avatar.choose(Source::Url(url));
            ui.close();
        }
        menu_note(ui, "PNG o JPEG, hasta 5 MB.", p);
    }

    /// Tarjetas con portada; devuelve la que se eligió.
    pub(super) fn draw_cards(
        &mut self,
        ui: &mut Ui,
        rows: usize,
        cards: &[(Option<&str>, &str, &str)],
        p: &Palette,
    ) -> Option<usize> {
        let (columns, cell) = grid_cells(ui.available_width() - 12.0, 124.0);
        let mut clicked = None;
        ui.spacing_mut().item_spacing = vec2(CARD_GAP, CARD_GAP);
        for (line, cards) in cards.chunks(columns).take(rows).enumerate() {
            ui.horizontal(|ui| {
                for (i, (key, title, detail)) in cards.iter().enumerate() {
                    if media_card(ui, cell, *key, title, detail, false, false, &mut self.art, p).clicked() {
                        clicked = Some(line * columns + i);
                    }
                }
            });
        }
        clicked
    }
}

/// Biblioteca en filas o en cuadrícula. `add` recibe el ancho de la tarjeta.
fn media_list(
    ui: &mut Ui,
    id: &str,
    grid: bool,
    count: usize,
    mut add: impl FnMut(&mut Ui, usize, Option<f32>),
) {
    if grid {
        scroll_grid(ui, id, CARD, count, |ui, i, width| add(ui, i, Some(width)));
    } else {
        scroll_rows(ui, id, HEIGHT, count, |ui, i| add(ui, i, None));
    }
}

/// Tarjeta de ese ancho, o una fila.
fn media(
    ui: &mut Ui,
    cell: Option<f32>,
    key: Option<&str>,
    title: &str,
    detail: &str,
    active: bool,
    playing: bool,
    art: &mut ArtCache,
    p: &Palette,
) -> egui::Response {
    match cell {
        Some(width) => media_card(ui, width, key, title, detail, active, playing, art, p),
        None => media_row(ui, key, title, detail, "", active, playing, Sense::click(), art, p),
    }
}

/// Entrada de navegación: icono y nombre, o solo el icono.
fn nav(ui: &mut Ui, icon: Icon, label: &str, active: bool, rail: bool, p: &Palette) -> bool {
    if rail {
        return icon_button(ui, icon, label, active, p).clicked();
    }
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    if response.hovered() || active {
        ui.painter().rect_filled(rect, 8.0, p.raised);
    }
    if response.has_focus() {
        let stroke = Stroke::new(1.5, p.accent);
        ui.painter().rect_stroke(rect, 8.0, stroke, egui::StrokeKind::Inside);
    }
    let color = if active { p.mark } else { p.ink };
    paint_icon(ui.painter(), rect.left_center() + vec2(22.0, 0.0), icon, color);
    text_in(ui, rect.with_min_x(rect.left() + 46.0), label, display(15.0), color, Align::Min);
    describe(&response, label);
    response.clicked()
}
