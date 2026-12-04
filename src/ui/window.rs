//! Marco propio de la ventana: botones, arrastre y bordes para redimensionar.

use eframe::egui::{
    self, vec2, Align, Color32, CursorIcon, Id, Layout, PointerButton, Rect, ResizeDirection,
    Response, Sense, Ui, UiBuilder, ViewportCommand,
};

use super::theme::Palette;
use super::widgets::{icon_button, Icon};
use crate::app::RnrApp;

/// Alto de la fila de botones.
pub const BUTTONS_HEIGHT: f32 = 34.0;
/// Espacio que ocupan los botones en la esquina.
pub const BUTTONS_WIDTH: f32 = 124.0;
/// Grosor de los bordes que redimensionan, y de sus esquinas.
const EDGE: f32 = 5.0;
const CORNER: f32 = 14.0;

fn is_maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

fn toggle_maximized(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized(ctx)));
}

/// Mueve la ventana al arrastrar esa zona.
pub fn drag_window(ui: &Ui, response: &Response) {
    if response.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Franja superior que hace de barra de título. Va antes que los controles,
/// para que estos reciban sus clics.
pub fn title_strip(ui: &Ui, full: Rect) {
    let strip = full.with_max_y(full.top() + BUTTONS_HEIGHT + 10.0);
    let response = ui.interact(strip, Id::unique("title-strip"), Sense::click_and_drag());
    drag_window(ui, &response);
    if response.double_clicked() {
        toggle_maximized(ui.ctx());
    }
}

impl RnrApp {
    /// Botones de la ventana, siempre en la esquina superior derecha. `floating`:
    /// van sobre el visor, porque la columna derecha no está.
    pub(super) fn draw_window_buttons(&self, ui: &mut Ui, full: Rect, floating: bool, p: &Palette) {
        let inset = if floating { vec2(16.0, 16.0) } else { vec2(10.0, 6.0) };
        let corner = full.right_top() + vec2(-inset.x - BUTTONS_WIDTH, inset.y);
        let rect = Rect::from_min_size(corner, vec2(BUTTONS_WIDTH, BUTTONS_HEIGHT));
        let light = Palette::on_scene(self.shown);
        let p = if floating { &light } else { p };
        if floating {
            ui.painter().rect_filled(rect, BUTTONS_HEIGHT / 2.0, Color32::from_black_alpha(140));
        }
        let builder = UiBuilder::new()
            .id_salt("window-buttons")
            .max_rect(rect.shrink2(vec2(6.0, 1.0)))
            .layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(builder, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if icon_button(ui, Icon::Close, "Cerrar", false, p).clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            let (icon, label) = if is_maximized(ui.ctx()) {
                (Icon::Restore, "Restaurar")
            } else {
                (Icon::Maximize, "Maximizar")
            };
            if icon_button(ui, icon, label, false, p).clicked() {
                toggle_maximized(ui.ctx());
            }
            if icon_button(ui, Icon::Minimize, "Minimizar", false, p).clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
            }
        });
    }
}

/// Bordes para cambiar el tamaño. Van al final, por encima de todo.
pub fn resize_edges(ui: &Ui, full: Rect) {
    if is_maximized(ui.ctx()) {
        return;
    }
    let (w, h) = (full.width(), full.height());
    let size = |x, y| vec2(x, y);
    let corner = size(CORNER, CORNER);
    for (position, size, direction, cursor) in [
        (full.left_top(), size(w, EDGE), ResizeDirection::North, CursorIcon::ResizeNorth),
        (full.left_bottom() - vec2(0.0, EDGE), size(w, EDGE), ResizeDirection::South, CursorIcon::ResizeSouth),
        (full.left_top(), size(EDGE, h), ResizeDirection::West, CursorIcon::ResizeWest),
        (full.right_top() - vec2(EDGE, 0.0), size(EDGE, h), ResizeDirection::East, CursorIcon::ResizeEast),
        (full.left_bottom() - vec2(0.0, CORNER), corner, ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest),
        (full.right_bottom() - corner, corner, ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast),
        (full.left_top(), corner * 0.6, ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest),
        (full.right_top() - vec2(CORNER * 0.6, 0.0), corner * 0.6, ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast),
    ] {
        let id = Id::unique(("resize", direction as u8));
        let response = ui
            .interact(Rect::from_min_size(position, size), id, Sense::drag())
            .on_hover_cursor(cursor);
        if response.drag_started_by(PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}
