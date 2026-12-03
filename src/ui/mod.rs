//! Interfaz: navegación a la izquierda, reproducción abajo y la vista al
//! centro. Cada archivo aporta un `impl RnrApp` con su parte.

mod library;
mod playlists;
mod side;
mod spotify;
pub mod theme;
mod transport;
pub mod widgets;

use std::time::Duration;

use eframe::egui::{self, vec2, Align, Color32, Frame, Margin, Sense, Ui};

use crate::app::{RnrApp, View};
use theme::{body, Palette};
use widgets::{paint_icon, text_in, Icon};

/// Por debajo de este ancho la interfaz se compacta.
const COMPACT: f32 = 760.0;

impl RnrApp {
    pub(crate) fn draw(&mut self, ui: &mut Ui) {
        let p = Palette::new(self.theme, self.visual.preset);
        let full = ui.max_rect();
        let compact = full.width() < COMPACT;

        // A pantalla completa el visor ocupa todo y los controles van encima,
        // ocultos tras 2.5 s sin mover el mouse.
        if self.fullscreen {
            self.paint_scene(ui, full);
            if self.last_input.elapsed() > Duration::from_millis(2500) {
                return;
            }
        }

        egui::Panel::bottom("transport")
            .exact_size(104.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(p.rail).inner_margin(Margin::symmetric(16, 8)))
            .show(ui, |ui| self.draw_transport(ui, compact, &p));
        egui::Panel::left("nav")
            .exact_size(if compact { 56.0 } else { 152.0 })
            .show_separator_line(false)
            .frame(Frame::new().fill(p.rail).inner_margin(Margin::same(8)))
            .show(ui, |ui| self.draw_nav(ui, compact, &p));

        let page = Frame::new().fill(p.surface).inner_margin(Margin::symmetric(20, 16));
        if self.side.is_some() {
            // En ventanas angostas el panel ocupa el lugar de la vista.
            if compact {
                egui::CentralPanel::default()
                    .frame(page)
                    .show(ui, |ui| self.draw_side(ui, &p));
                return;
            }
            egui::Panel::right("side")
                .exact_size(340.0)
                .show_separator_line(false)
                .frame(page)
                .show(ui, |ui| self.draw_side(ui, &p));
        }

        if self.view == View::NowPlaying {
            egui::CentralPanel::no_frame().show(ui, |ui| self.draw_now(ui));
        } else {
            egui::CentralPanel::default().frame(page).show(ui, |ui| match self.view {
                View::NowPlaying => {}
                View::Library => self.draw_library(ui, &p),
                View::Playlists => self.draw_playlists(ui, &p),
                View::Spotify => self.draw_spotify(ui, &p),
            });
        }
        self.draw_notice(ui, &p);
    }

    fn paint_scene(&mut self, ui: &Ui, rect: egui::Rect) {
        self.scene_size = rect.size();
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        ui.painter().add(eframe::egui_wgpu::Callback::new_paint_callback(
            rect,
            veeet::viz::render::WaveCallback,
        ));
    }

    fn draw_now(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        if !self.fullscreen {
            self.paint_scene(ui, rect);
        }
        if self.now_meta.is_none() {
            let hint = "Abre un archivo con Ctrl+O, arrástralo aquí o elige una canción de Spotify.";
            let hint_rect = rect.with_min_y(rect.bottom() - 56.0).shrink(16.0);
            text_in(ui, hint_rect, hint, body(14.0), Color32::from_gray(190), Align::Center);
        }
    }

    fn draw_nav(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (icon, label, view) in [
            (Icon::Wave, "Ahora", View::NowPlaying),
            (Icon::Albums, "Biblioteca", View::Library),
            (Icon::List, "Listas", View::Playlists),
            (Icon::Spotify, "Spotify", View::Spotify),
        ] {
            let current = self.view == view;
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
            if current || response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect, 6.0, p.raised);
            }
            let color = if current { p.accent } else { p.muted };
            paint_icon(ui.painter(), rect.left_center() + vec2(20.0, 0.0), icon, color);
            if !compact {
                let color = if current { p.ink } else { p.muted };
                let text = rect.with_min_x(rect.left() + 42.0);
                text_in(ui, text, label, body(14.0), color, Align::Min);
            }
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, current, label)
            });
            let clicked = response.clicked();
            if compact {
                response.on_hover_text(label);
            }
            if clicked {
                self.view = view;
                // En ventanas angostas el panel lateral taparía la vista.
                if compact {
                    self.side = None;
                }
                self.library_dirty |= view == View::Library;
                self.playlists_dirty |= view == View::Playlists;
            }
        }
    }

    /// Aviso breve sobre la barra de reproducción.
    fn draw_notice(&mut self, ui: &Ui, p: &Palette) {
        let Some((text, since)) = &self.notice else {
            return;
        };
        if since.elapsed() > Duration::from_secs(6) {
            self.notice = None;
            return;
        }
        egui::Area::new(egui::Id::unique("notice"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -116.0])
            .interactable(false)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(p.raised)
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.label(text);
                    });
            });
    }
}
