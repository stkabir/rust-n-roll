//! Barra de reproducción: canción a la izquierda, controles y progreso al
//! centro, y columnas, dispositivos y volumen a la derecha.

use eframe::egui::{
    self, vec2, Align, Layout, Popup, PopupCloseBehavior, Rect, Sense, Ui, UiBuilder,
};

use super::songs::paint_cover;
use super::theme::{body, display, Palette};
use super::widgets::{bar, fmt_time, icon_button, menu, menu_item, menu_line, menu_note, play_button, text_in, Icon};
use crate::app::{Page, RnrApp, Side};
use crate::queue::Repeat;
use crate::spotify::LibraryStatus;
use std::time::Duration;

/// Ancho de los botones de la derecha con la barra de volumen.
/// Segundos entre consultas de los equipos mientras el menú está abierto.
const OUTPUTS_REFRESH: f64 = 5.0;
const EXTRAS: f32 = 394.0;

/// El ecualizador y los temas caben en la barra. Si no, van en el menú de la cuenta.
pub(super) fn tools_fit(ctx: &egui::Context) -> bool {
    ctx.content_rect().width() >= 980.0
}

impl RnrApp {
    pub(super) fn draw_transport(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        let full = ui.available_rect_before_wrap();
        // El centro cede espacio para que quepan los botones de la derecha.
        let room = full.width() - 2.0 * EXTRAS;
        let center_width =
            if compact { 212.0 } else { (full.width() * 0.4).min(room).clamp(300.0, 640.0) };
        let center = Rect::from_center_size(full.center(), vec2(center_width, full.height()));
        let left = full.with_max_x(center.left() - 12.0);
        let right = full.with_min_x(center.right() + 12.0);

        self.draw_track(ui, left, p);
        let (controls, progress) = center.split_top_bottom_at_y(center.bottom() - 22.0);
        let controls = Rect::from_center_size(controls.center(), vec2(212.0, controls.height()));
        let row = UiBuilder::new().max_rect(controls).layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(row, |ui| self.draw_controls(ui, p));
        self.draw_progress(ui, progress, p);
        let row = UiBuilder::new().max_rect(right).layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(row, |ui| self.draw_extras(ui, compact, p));
    }

    pub(super) fn draw_progress(&mut self, ui: &Ui, rect: Rect, p: &Palette) {
        let duration = self.duration_secs();
        if duration <= 0.0 {
            return;
        }
        let mut value = self.seek_value.unwrap_or_else(|| self.position_secs()).min(duration);
        let line = rect.shrink2(vec2(44.0, 0.0));
        let response = bar(ui, line, "seek", &mut value, duration, "Posición", p);
        if response.clicked() || response.drag_stopped() {
            self.seek(value);
            self.seek_value = None;
        } else if response.dragged() {
            self.seek_value = Some(value);
        }
        let (start, end) = (rect.with_max_x(line.left()), rect.with_min_x(line.right()));
        text_in(ui, start, &fmt_time(value), body(12.0), p.muted, Align::Min);
        text_in(ui, end, &fmt_time(duration), body(12.0), p.muted, Align::Max);
    }

    fn draw_track(&mut self, ui: &mut Ui, mut rect: Rect, p: &Palette) {
        let Some(song) = self.queue.current().cloned() else {
            return;
        };
        if rect.width() > 150.0 {
            let cover =
                Rect::from_center_size(rect.left_center() + vec2(28.0, 0.0), vec2(56.0, 56.0));
            paint_cover(ui, cover, song.art.as_deref(), &mut self.art, p);
            rect.min.x += 68.0;
        }
        let heart = song.is_spotify() && self.spotify.library == LibraryStatus::Ready;
        if heart {
            rect.max.x -= 36.0;
        }
        let title_width = ui
            .painter()
            .layout_no_wrap(song.title.clone(), display(14.5), p.ink)
            .size()
            .x
            .min(rect.width());
        let artist = song.artist_label();
        if artist.is_empty() {
            text_in(ui, rect, &song.title, display(14.5), p.mark, Align::Min);
        } else {
            let (above, below) = rect.split_top_bottom_at_y(rect.center().y);
            let above = above.with_min_y(above.bottom() - 22.0);
            let below = below.with_max_y(below.top() + 20.0);
            text_in(ui, above, &song.title, display(14.5), p.mark, Align::Min);
            text_in(ui, below, artist, body(12.5), p.muted, Align::Min);
        }
        if heart {
            let artist_width = ui
                .painter()
                .layout_no_wrap(artist.to_owned(), body(12.5), p.ink)
                .size()
                .x
                .min(rect.width());
            let x = rect.left() + title_width.max(artist_width) + 22.0;
            let place = Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(32.0, 32.0));
            let liked = self.spotify.is_liked(&song.id);
            let (icon, label) = if liked {
                (Icon::HeartFull, "Quitar de tus favoritas")
            } else {
                (Icon::Heart, "Guardar en tus favoritas")
            };
            let mut child = ui.new_child(UiBuilder::new().max_rect(place));
            if icon_button(&mut child, icon, label, liked, p).clicked() {
                self.spotify.toggle_like(song);
                self.library_dirty = true;
            }
        }
    }

    pub(super) fn draw_controls(&mut self, ui: &mut Ui, p: &Palette) {
        ui.spacing_mut().item_spacing.x = 10.0;
        if icon_button(ui, Icon::Shuffle, "Aleatorio", self.queue.shuffle(), p).clicked() {
            self.toggle_shuffle();
        }
        if icon_button(ui, Icon::Previous, "Anterior (B)", false, p).clicked() {
            self.skip_prev();
        }
        let playing = self.is_playing();
        let label = if playing { "Pausar (espacio)" } else { "Reproducir (espacio)" };
        if play_button(ui, playing, self.spotify.loading, label, p).clicked() {
            self.toggle_play();
        }
        if icon_button(ui, Icon::Next, "Siguiente (N)", false, p).clicked() {
            self.skip_next();
        }
        let (icon, label) = match self.queue.repeat {
            Repeat::Off => (Icon::Repeat, "Repetir la lista"),
            Repeat::All => (Icon::Repeat, "Repetir esta canción"),
            Repeat::One => (Icon::RepeatOne, "No repetir"),
        };
        if icon_button(ui, icon, label, self.queue.repeat != Repeat::Off, p).clicked() {
            self.cycle_repeat();
        }
    }

    fn draw_extras(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        ui.spacing_mut().item_spacing.x = 4.0;
        if !compact {
            if icon_button(ui, Icon::Fullscreen, "Pantalla completa (F11)", false, p).clicked() {
                self.set_fullscreen(ui.ctx(), !self.fullscreen);
            }
            // Lo que ocupan el volumen y los demás botones.
            if ui.available_width() > 342.0 {
                self.draw_volume(ui, 90.0, p);
            }
            let (icon, label) = if self.muted {
                (Icon::Muted, "Activar sonido (M)")
            } else {
                (Icon::Volume, "Silenciar (M)")
            };
            if icon_button(ui, icon, label, false, p).clicked() {
                self.muted = !self.muted;
            }
        }
        self.draw_outputs_button(ui, p);
        let mut tabs = vec![(Icon::Queue, "Cola", Side::Queue)];
        if !compact {
            tabs.push((Icon::Lyrics, "Letra", Side::Lyrics));
        }
        for (icon, label, side) in tabs {
            let active = self.side_open && self.side == side;
            if icon_button(ui, icon, label, active, p).clicked() {
                self.side = side;
                self.side_open = !active;
            }
        }
        if tools_fit(ui.ctx()) {
            for (icon, label, page) in
                [(Icon::Equalizer, "Ecualizador", Page::Equalizer), (Icon::Palette, "Temas", Page::Themes)]
            {
                let active = self.page == page && !self.scene_big && !self.page_hidden;
                if icon_button(ui, icon, label, active, p).clicked() {
                    if active {
                        self.page_hidden = true;
                    } else {
                        self.page = page;
                        self.show_content();
                    }
                }
            }
        }
        let label = if self.sidebar_open { "Ocultar biblioteca" } else { "Mostrar biblioteca" };
        if icon_button(ui, Icon::Sidebar, label, self.sidebar_open, p).clicked() {
            self.sidebar_open = !self.sidebar_open;
            self.save_config();
        }
    }

    fn draw_volume(&mut self, ui: &mut Ui, width: f32, p: &Palette) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        let line = rect.shrink2(vec2(10.0, 0.0));
        let volume = bar(ui, line, "volume", &mut self.volume, 1.0, "Volumen", p);
        if volume.dragged() || volume.clicked() {
            self.muted = false;
        }
    }

    fn draw_outputs_button(&mut self, ui: &mut Ui, p: &Palette) {
        let elsewhere = match &self.spotify.remote {
            Some(remote) => Some(format!("Sonando en {}", remote.device_name)),
            None => self
                .spotify
                .outputs
                .iter()
                .flatten()
                .find(|o| o.active && !o.is_this_app() && !self.is_playing())
                .map(|o| format!("Sonando en {}", o.name)),
        };
        let label = elsewhere.as_deref().unwrap_or("Dispositivos");
        let button = icon_button(ui, Icon::Devices, label, elsewhere.is_some(), p);
        if button.clicked() {
            self.spotify.load_outputs();
        }
        let popup =
            Popup::menu(&button).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        menu(popup, 240.0, p, |ui| self.draw_outputs(ui, p));
    }

    fn draw_outputs(&mut self, ui: &mut Ui, p: &Palette) {
        match self.spotify.outputs.clone() {
            _ if self.spotify.library != LibraryStatus::Ready => {
                menu_note(ui, "Inicia sesión en Spotify para ver tus dispositivos.", p);
            }
            None => menu_note(ui, "Buscando dispositivos…", p),
            Some(outputs) if outputs.is_empty() => {
                menu_note(ui, "Abre Spotify en otro equipo para que aparezca.", p);
            }
            Some(mut outputs) => {
                // Mientras el menú está abierto, aparecen y desaparecen equipos.
                let (id, now) = (ui.scope_id().with("outputs-refresh"), ui.input(|i| i.time));
                if ui.data(|d| d.get_temp::<f64>(id)).is_none_or(|last| now - last > OUTPUTS_REFRESH) {
                    ui.data_mut(|d| d.insert_temp(id, now));
                    self.spotify.refresh_outputs();
                }
                ui.ctx().request_repaint_after(Duration::from_secs_f64(OUTPUTS_REFRESH));
                // Este equipo, el que suena, y luego el resto por nombre.
                outputs.sort_by_cached_key(|o| (!o.is_this_app(), !o.active, o.name.to_lowercase()));
                for output in outputs {
                    let name = if output.is_this_app() { "Este equipo" } else { &output.name };
                    if menu_item(ui, name, output.active, p) && !output.active {
                        self.spotify.send_to(output);
                        ui.close();
                    }
                }
            }
        }
        if self.queue.current().is_some_and(|s| !s.is_spotify()) {
            menu_note(ui, "Tus archivos solo suenan en este equipo.", p);
        }
        menu_line(ui, p);
        menu_note(ui, "Volumen", p);
        self.draw_volume(ui, 236.0, p);
        ui.add_space(6.0);
    }
}
