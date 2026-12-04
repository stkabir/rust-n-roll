//! Página del ecualizador: ajustes rápidos y la curva con sus bandas.

use std::sync::atomic::Ordering;

use eframe::egui::{
    self, pos2, vec2, Align, CursorIcon, EventFilter, Id, Key, Layout, Popup, Rangef, Rect, Role, Sense, Shape, Stroke, Ui,
    WidgetInfo,
};

use super::theme::{body, Palette};
use super::widgets::{chip, empty, menu, menu_item, text_in};
use crate::app::RnrApp;
use crate::eq::{self, preset_gains, EQ_BANDS, EQ_LABELS, EQ_RANGE, PRESETS};

/// Lo que cabe en la gráfica, en dB: las bandas vecinas se suman.
const VISIBLE: f32 = 16.0;

impl RnrApp {
    pub(super) fn draw_equalizer(&mut self, ui: &mut Ui, p: &Palette) {
        let Some((eq, rate)) = self.engine.as_ref().map(|e| (e.eq(), e.output_rate())) else {
            self.page_title(ui, "Ecualizador", p);
            empty(ui, "No hay dispositivo de audio.", p);
            return;
        };
        let mut enabled = eq.enabled.load(Ordering::Relaxed);
        let mut gains = eq.gains();
        let before = (enabled, gains);
        let mut save = false;

        ui.horizontal(|ui| {
            self.page_title(ui, "Ecualizador", p);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                save |= switch(ui, &mut enabled, "Ecualizador", p);
                ui.colored_label(p.muted, if enabled { "Activado" } else { "Apagado" });
                ui.add_space(8.0);
                let label = |secs: f32| match secs {
                    0.0 => "Sin mezcla".to_owned(),
                    secs => format!("Mezcla de {secs} s"),
                };
                let button = ui
                    .button(label(self.crossfade))
                    .on_hover_text("Mezcla el final de un archivo con el inicio del siguiente");
                menu(Popup::menu(&button).gap(4.0), 160.0, p, |ui| {
                    for secs in [0.0, 3.0, 6.0, 12.0] {
                        if menu_item(ui, &label(secs), self.crossfade == secs, p) {
                            self.set_crossfade(secs);
                        }
                    }
                });
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for name in PRESETS {
                let preset = preset_gains(name);
                if chip(ui, name, enabled && gains == preset, p) {
                    (enabled, gains) = (true, preset);
                    save = true;
                }
            }
        });
        let size = vec2(ui.available_width(), (ui.available_height() - 8.0).clamp(130.0, 420.0));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        save |= graph(ui, rect, &mut gains, &mut enabled, rate, p);

        if (enabled, gains) != before {
            eq.set(enabled, gains);
        }
        if save {
            self.save_config();
        }
    }
}

/// Curva del sonido con un control por banda. Devuelve si terminó un cambio.
fn graph(ui: &Ui, rect: Rect, gains: &mut [f32; 10], enabled: &mut bool, rate: u32, p: &Palette) -> bool {
    ui.painter().rect_filled(rect, 12.0, p.raised.gamma_multiply(0.55));
    let plot = Rect::from_min_max(rect.min + vec2(38.0, 20.0), rect.max - vec2(10.0, 24.0));
    let y_of = |db: f32| plot.center().y - db / VISIBLE * plot.height() / 2.0;
    let band = plot.width() / EQ_BANDS.len() as f32;
    let x_of = |i: usize| plot.left() + band * (i as f32 + 0.5);

    let mut save = false;
    let mut active = [false; 10];
    for (i, gain) in gains.iter_mut().enumerate() {
        let column = Rect::from_x_y_ranges(Rangef::point(x_of(i)).expand(band / 2.0), rect.y_range());
        let id = Id::unique(("eq-band", i));
        let response = ui
            .interact(column, id, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::ResizeVertical);
        let old = *gain;
        if response.double_clicked() {
            *gain = 0.0;
        } else if let Some(pointer) = response.interact_pointer_pos() {
            let db = (plot.center().y - pointer.y) / (plot.height() / 2.0) * VISIBLE;
            *gain = (db * 2.0).round() / 2.0;
        }
        if response.has_focus() {
            // Que las flechas muevan la banda, no el foco.
            let filter = EventFilter { vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
            for (key, step) in [(Key::ArrowUp, 0.5), (Key::ArrowDown, -0.5)] {
                if ui.input(|i| i.key_pressed(key)) {
                    *gain += step;
                    save = true;
                }
            }
        }
        *gain = gain.clamp(-EQ_RANGE, EQ_RANGE);
        *enabled |= *gain != old;
        save |= response.drag_stopped() || response.clicked();
        active[i] = response.hovered() || response.dragged() || response.has_focus();
        let value = *gain as f64;
        response.widget_info(|| WidgetInfo::slider(true, value, format!("{} Hz", EQ_LABELS[i])));
    }

    let painter = ui.painter();
    for db in [EQ_RANGE, 0.0, -EQ_RANGE] {
        let y = y_of(db);
        painter.hline(plot.x_range(), y, Stroke::new(1.0, p.line));
        let label = Rect::from_center_size(pos2(rect.left() + 18.0, y), vec2(32.0, 14.0));
        let text = if db == 0.0 { "0".to_owned() } else { format!("{db:+.0}") };
        text_in(ui, label, &text, body(11.0), p.muted, Align::Center);
    }

    // Apagado, todo se ve tenue.
    let dim = if *enabled { 1.0 } else { 0.4 };
    let (accent, ink) = (p.mark.gamma_multiply(dim), p.ink.gamma_multiply(dim));
    let filters = eq::filters(gains, rate);
    let steps = (plot.width() / 3.0).max(2.0) as usize;
    let curve: Vec<_> = (0..=steps)
        .map(|i| {
            let x = plot.width() * i as f32 / steps as f32;
            // Cada banda es una octava.
            let frequency = EQ_BANDS[0] * 2f32.powf(x / band - 0.5);
            let db: f32 = filters.iter().map(|f| f.gain_at(frequency, rate)).sum();
            pos2(plot.left() + x, y_of(db.clamp(-VISIBLE, VISIBLE)))
        })
        .collect();
    let mut fill = egui::Mesh::default();
    for (i, point) in curve.iter().enumerate() {
        fill.colored_vertex(*point, accent.gamma_multiply(0.22));
        fill.colored_vertex(pos2(point.x, y_of(0.0)), accent.gamma_multiply(0.05));
        if i > 0 {
            let n = i as u32 * 2;
            fill.add_triangle(n - 2, n - 1, n);
            fill.add_triangle(n - 1, n, n + 1);
        }
    }
    painter.add(fill);
    painter.add(Shape::line(curve, Stroke::new(2.0, accent)));

    for (i, gain) in gains.iter().enumerate() {
        let dot = pos2(x_of(i), y_of(*gain));
        let stem = Rangef::new(dot.y.min(y_of(0.0)), dot.y.max(y_of(0.0)));
        painter.vline(dot.x, stem, Stroke::new(2.0, ink.gamma_multiply(0.45)));
        painter.circle_filled(dot, if active[i] { 8.0 } else { 6.0 }, ink);
        painter.circle_filled(dot, if active[i] { 5.0 } else { 3.5 }, accent);
        let color = if active[i] { p.mark } else { p.muted };
        let label = |y| Rect::from_center_size(pos2(dot.x, y), vec2(band, 16.0));
        text_in(ui, label(rect.bottom() - 12.0), EQ_LABELS[i], body(11.5), color, Align::Center);
        if *gain != 0.0 || active[i] {
            let value = format!("{gain:+.1}");
            text_in(ui, label(rect.top() + 11.0), &value, body(11.5), color, Align::Center);
        }
    }
    save
}

fn switch(ui: &mut Ui, on: &mut bool, label: &str, p: &Palette) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(42.0, 24.0), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.12);
    ui.painter().rect_filled(rect, 12.0, p.track.lerp_to_gamma(p.accent, t));
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 12.0, Stroke::new(1.5, p.ink), egui::StrokeKind::Outside);
    }
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    let knob = p.ink.lerp_to_gamma(p.on_accent, t);
    ui.painter().circle_filled(pos2(x, rect.center().y), 8.0, knob);
    let selected = *on;
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, selected, label));
    response.clicked()
}
