//! Lista de atajos de teclado (F1 o ?).

use eframe::egui::{self, vec2, Id, RichText, Ui};

use super::theme::{body, display, visuals, Palette};
use super::widgets::menu_line;
use crate::app::RnrApp;
use crate::text;

const MAC: bool = cfg!(target_os = "macos");

/// Atajos por grupo: tecla y lo que hace. Es la referencia de `handle_keys`.
pub const SHORTCUTS: [(&str, &[(&str, &str)]); 3] = [
    (
        "Reproducción",
        &[
            ("Espacio", "Reproducir / pausar"),
            ("N  /  B", "Siguiente / anterior"),
            ("→  /  ←", "Adelantar / retroceder 5 s"),
            ("↑  /  ↓", "Subir / bajar volumen"),
            ("M", "Silenciar"),
            ("S", text::SHUFFLE),
            ("R", "Repetir: no, todo, una"),
        ],
    ),
    (
        "Vista",
        &[
            ("K", "Letra en karaoke"),
            ("F11", "Pantalla completa"),
            ("Esc", "Salir de pantalla completa"),
            ("F1  /  ?", "Esta ayuda"),
        ],
    ),
    (
        text::LIBRARY,
        &[
            (if MAC { "Cmd+F" } else { "Ctrl+F" }, "Buscar"),
            (if MAC { "Cmd+O" } else { "Ctrl+O" }, "Abrir archivos"),
            (if MAC { "Cmd+," } else { "Ctrl+," }, text::SETTINGS),
            ("F5", "Volver a leer las carpetas"),
        ],
    ),
];

impl RnrApp {
    pub(super) fn draw_help(&mut self, ui: &Ui, p: &Palette) {
        if !self.show_help {
            return;
        }
        let frame = egui::Frame::new()
            .fill(p.menu)
            .stroke(egui::Stroke::new(1.0, p.line))
            .corner_radius(12)
            .inner_margin(16);
        let modal = egui::Modal::new(Id::unique("shortcuts")).frame(frame).show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            *ui.visuals_mut() = visuals(p);
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            ui.label(RichText::new("Atajos de teclado").font(display(17.0)).color(p.mark));
            for (title, keys) in SHORTCUTS {
                menu_line(ui, p);
                ui.label(RichText::new(title).font(body(13.0)).color(p.muted));
                egui::Grid::new(title).num_columns(2).spacing(vec2(16.0, 4.0)).show(ui, |ui| {
                    for (key, action) in keys {
                        ui.label(RichText::new(*key).font(body(14.0)).color(p.accent));
                        ui.label(RichText::new(*action).font(body(14.0)).color(p.ink));
                        ui.end_row();
                    }
                });
            }
        });
        if modal.should_close() {
            self.show_help = false;
        }
    }
}
