//! Piezas de la página de ajustes, con el mismo lenguaje que los menús: filas
//! con título y descripción a la izquierda y su control a la derecha
//! (interruptor, desplegable con lo elegido, botón o barra), separadas por una
//! línea fina dentro de su tarjeta.

use eframe::egui::{
    self, pos2, vec2, Align, Color32, Layout, Popup, PopupCloseBehavior, Rect, Response, Role, Sense, Stroke, Ui,
    UiBuilder, WidgetInfo,
};

use super::theme::{body, Palette};
use super::widgets::{menu, menu_item, paint_icon, text_in, Icon};

/// Espacio arriba y abajo del texto de una fila.
const ROW_PAD: f32 = 10.0;
/// Alto mínimo de una fila, sin su espacio.
const ROW_MIN: f32 = 32.0;
/// Ancho del interruptor.
pub const SWITCH: f32 = 40.0;
/// Ancho de un desplegable.
pub const DROPDOWN: f32 = 180.0;
/// Ancho de una barra para elegir un número.
pub const SLIDER: f32 = 220.0;

/// Línea fina entre filas de una tarjeta.
pub fn rule(ui: &mut Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, p.line.gamma_multiply(0.6)));
}

/// Fila de un ajuste: título y descripción a la izquierda y, en los
/// `control_width` de la derecha, su control, centrado a lo alto.
pub fn row<R>(
    ui: &mut Ui,
    title: &str,
    hint: &str,
    control_width: f32,
    p: &Palette,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    row_with(ui, None, title, hint, control_width, p, control)
}

/// Como `row`, con un icono antes del título.
pub fn row_with<R>(
    ui: &mut Ui,
    icon: Option<(Icon, Color32)>,
    title: &str,
    hint: &str,
    control_width: f32,
    p: &Palette,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let indent = if icon.is_some() { 34.0 } else { 0.0 };
    let width = ui.available_width();
    let text_width = (width - indent - control_width - 16.0).max(80.0);
    let painter = ui.painter().clone();
    let title_galley = painter.layout(title.to_owned(), body(14.0), p.ink, text_width);
    let hint_galley =
        (!hint.is_empty()).then(|| painter.layout(hint.to_owned(), body(12.5), p.muted, text_width));
    let text_height = title_galley.size().y + hint_galley.as_ref().map_or(0.0, |g| 2.0 + g.size().y);
    let height = text_height.max(ROW_MIN) + 2.0 * ROW_PAD;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    if let Some((icon, color)) = icon {
        paint_icon(&painter, pos2(rect.left() + 12.0, rect.center().y), icon, color);
    }
    let left = rect.left() + indent;
    let mut y = rect.center().y - text_height / 2.0;
    let title_height = title_galley.size().y;
    painter.galley(pos2(left, y), title_galley, p.ink);
    y += title_height + 2.0;
    if let Some(galley) = hint_galley {
        painter.galley(pos2(left, y), galley, p.muted);
    }
    let place = Rect::from_min_max(pos2(rect.right() - control_width, rect.top()), rect.right_bottom());
    let mut child = ui.new_child(UiBuilder::new().max_rect(place).layout(Layout::right_to_left(Align::Center)));
    control(&mut child)
}

/// Interruptor. Devuelve si cambió.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str, p: &Palette) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(SWITCH, 22.0), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.12);
    let fill = if *on { p.accent } else { p.line };
    ui.painter().rect_filled(rect, 11.0, fill);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_stroke(rect, 11.0, Stroke::new(1.5, p.ink.gamma_multiply(0.5)), egui::StrokeKind::Outside);
    }
    let knob = pos2(egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t), rect.center().y);
    ui.painter().circle_filled(knob, 8.0, if *on { p.on_accent } else { p.base });
    let value = *on;
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, value, label));
    response.clicked()
}

/// Fila con interruptor. Devuelve si cambió.
pub fn switch_row(ui: &mut Ui, title: &str, hint: &str, on: &mut bool, p: &Palette) -> bool {
    row(ui, title, hint, SWITCH, p, |ui| switch(ui, on, title, p))
}

/// Botón con el valor elegido y una flecha; abre un menú con las opciones.
pub fn dropdown(ui: &mut Ui, label: &str, value: &str, p: &Palette, add: impl FnOnce(&mut Ui)) {
    let (rect, response) = ui.allocate_exact_size(vec2(DROPDOWN, 32.0), Sense::click());
    let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
    let fill = if open || response.hovered() { p.line } else { p.base };
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.5, p.accent), egui::StrokeKind::Inside);
    }
    let text = rect.shrink2(vec2(12.0, 0.0));
    text_in(ui, text.with_max_x(text.right() - 18.0), value, body(13.5), p.ink, Align::Min);
    let c = pos2(text.right() - 5.0, rect.center().y);
    let chevron = vec![c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)];
    ui.painter().add(egui::Shape::line(chevron, Stroke::new(1.5, p.muted)));
    let summary = format!("{label}: {value}");
    response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, &summary));
    let popup = Popup::menu(&response).close_behavior(PopupCloseBehavior::CloseOnClick);
    menu(popup, DROPDOWN - 12.0, p, add);
}

/// Fila con un desplegable de opciones fijas. Devuelve si cambió.
pub fn choice_row<T: PartialEq + Copy>(
    ui: &mut Ui,
    title: &str,
    hint: &str,
    options: &[(T, &str)],
    value: &mut T,
    p: &Palette,
) -> bool {
    let current = options.iter().find(|(option, _)| option == value).map_or("", |(_, name)| *name);
    let mut changed = false;
    row(ui, title, hint, DROPDOWN, p, |ui| {
        dropdown(ui, title, current, p, |ui| {
            for &(option, name) in options {
                if menu_item(ui, name, option == *value, p) && option != *value {
                    *value = option;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Ancho de un botón con este texto.
pub fn button_width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), body(13.5), Color32::WHITE).size().x + 28.0
}

/// Botón secundario, redondo, del color de las opciones.
pub fn button(ui: &mut Ui, text: &str, enabled: bool, p: &Palette) -> Response {
    let size = vec2(button_width(ui, text), 32.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let fill = if enabled && response.hovered() { p.line } else { p.base };
    ui.painter().rect_filled(rect, 16.0, fill);
    ui.painter().rect_stroke(rect, 16.0, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 16.0, Stroke::new(1.5, p.accent), egui::StrokeKind::Inside);
    }
    let color = if enabled { p.ink } else { p.muted };
    text_in(ui, rect, text, body(13.5), color, Align::Center);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    response
}

/// Fila con un botón. Devuelve si se pulsó.
pub fn button_row(ui: &mut Ui, title: &str, hint: &str, text: &str, p: &Palette) -> bool {
    let width = button_width(ui, text);
    row(ui, title, hint, width, p, |ui| button(ui, text, true, p).clicked())
}

/// Varios botones juntos, alineados a la izquierda, debajo de una lista.
pub fn actions(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        add(ui);
    });
    ui.add_space(8.0);
}
