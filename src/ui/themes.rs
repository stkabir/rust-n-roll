//! Página de temas: los incluidos, los guardados y sus colores.

use eframe::egui::{self, pos2, vec2, Align, Id, Rect, Sense, Slider, Stroke, StrokeKind, Ui};

use super::theme::{body, display, slider_colors, Palette};
use super::widgets::{chip, describe, paint_icon, text_in, Icon};
use crate::app::{system_dark, RnrApp};
use crate::themes::{color_hex, parse_color, Colors, Mode, Theme, BUILT_IN};
use crate::text;

const CARD: egui::Vec2 = egui::vec2(128.0, 70.0);

impl RnrApp {
    pub(super) fn draw_themes(&mut self, ui: &mut Ui, p: &Palette) {
        self.page_title(ui, text::THEMES, p);
        egui::ScrollArea::vertical().id_salt("themes").auto_shrink(false).show(ui, |ui| {
            // Espacio para el borde del tema elegido.
            ui.add_space(4.0);
            let mut chosen: Option<(String, Colors)> = None;
            let mut delete = None;
            // Se resalta el que se ve, aunque venga del modo claro u oscuro.
            let visible = self.mode_colors(ui.ctx());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 10.0);
                for (name, colors) in BUILT_IN {
                    if card(ui, name, colors, visible == colors, p).clicked() {
                        chosen = Some(((*name).to_owned(), colors));
                    }
                }
                for (i, theme) in self.prefs.themes.iter().enumerate() {
                    let active = visible == theme.colors;
                    let response = card(ui, &theme.name, theme.colors, active, p);
                    let corner = Rect::from_min_size(
                        response.rect.right_top() + vec2(-28.0, 2.0),
                        vec2(26.0, 26.0),
                    );
                    if response.contains_pointer() {
                        let id = Id::unique(("delete-theme", i));
                        let button = ui.interact(corner, id, Sense::click());
                        ui.painter().circle_filled(corner.center(), 12.0, p.menu);
                        paint_icon(ui.painter(), corner.center(), Icon::Close, p.ink);
                        describe(&button, "Borrar tema");
                        if button.on_hover_text("Borrar tema").clicked() {
                            delete = Some(i);
                            continue;
                        }
                    }
                    if response.clicked() {
                        chosen = Some((theme.name.clone(), theme.colors));
                    }
                }
            });
            if let Some(i) = delete {
                let theme = self.prefs.themes.remove(i);
                self.notify(format!("Se borró el tema \"{}\".", theme.name));
                self.save_config();
            } else if let Some((name, colors)) = chosen {
                self.choose_theme(ui.ctx(), name, colors);
            }

            ui.add_space(8.0);
            self.draw_modes(ui, p);
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Tus colores").font(display(17.0)).color(p.mark));
            // Editar los colores muestra los propios, aunque el modo tenga tema.
            let before = self.prefs.colors;
            for (color, name, detail) in [
                (&mut self.prefs.colors.columns, "Columnas", "Biblioteca, cola y barra inferior."),
                (&mut self.prefs.colors.center, "Centro", "Inicio, listas y búsqueda."),
                (&mut self.prefs.colors.text, "Texto", "Letras e iconos."),
                (&mut self.prefs.colors.accent, "Resaltado", "Títulos, controles y lo activo."),
            ] {
                color_row(ui, color, name, detail, p);
            }
            ui.horizontal(|ui| {
                slider_colors(ui, p);
                ui.add(Slider::new(&mut self.prefs.colors.blend, 0..=100).suffix("%"));
                ui.label("Mezcla");
                ui.colored_label(p.muted, "Funde las columnas con el centro.");
            });
            ui.colored_label(p.muted, "Ejemplos: #6495ed, rgb(100, 149, 237), hsl(219, 79%, 66%)");
            if self.prefs.colors != before {
                let dark = system_dark(ui.ctx());
                if let Some(slot) = self.prefs.appearance.slot_mut(dark).filter(|slot| slot.is_some()) {
                    *slot = None;
                    self.save_config();
                }
            }
            self.draw_save_theme(ui, p);
            ui.add_space(12.0);
        });
        // Guardar al soltar, no en cada paso mientras se arrastra.
        if self.prefs.colors != self.saved_colors && !ui.input(|i| i.pointer.any_down()) {
            self.saved_colors = self.prefs.colors;
            self.save_config();
        }
    }

    /// Pone un tema. Si el modo vigente tiene tema, el elegido pasa a ser ese tema.
    pub(super) fn choose_theme(&mut self, ctx: &egui::Context, name: String, colors: Colors) {
        self.prefs.colors = colors;
        if let Some(slot) = self.prefs.appearance.slot_mut(system_dark(ctx)).filter(|slot| slot.is_some()) {
            *slot = Some(name);
            self.save_config();
        }
    }

    /// Qué tema va en el modo claro y cuál en el oscuro.
    fn draw_modes(&mut self, ui: &mut Ui, p: &Palette) {
        ui.label(egui::RichText::new("Claro y oscuro").font(display(17.0)).color(p.mark));
        let mut look = self.prefs.appearance.clone();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (mode, label) in [
                (Mode::System, "Como el sistema"),
                (Mode::Light, "Siempre claro"),
                (Mode::Dark, "Siempre oscuro"),
                (Mode::Schedule, "Por horario"),
            ] {
                if chip(ui, label, look.mode == mode, p) {
                    look.mode = mode;
                }
            }
        });
        if look.mode == Mode::Schedule {
            for (label, minutes) in
                [("Claro desde", &mut look.light_at), ("Oscuro desde", &mut look.dark_at)]
            {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt(label)
                        .width(90.0)
                        .selected_text(clock(*minutes))
                        .show_ui(ui, |ui| {
                            for step in (0..24 * 60).step_by(30) {
                                ui.selectable_value(minutes, step, clock(step));
                            }
                        });
                    ui.label(label);
                });
            }
        }
        let names: Vec<String> = BUILT_IN
            .iter()
            .map(|(name, _)| (*name).to_owned())
            .chain(self.prefs.themes.iter().map(|theme| theme.name.clone()))
            .collect();
        for (label, choice) in
            [("Tema en modo claro", &mut look.light), ("Tema en modo oscuro", &mut look.dark)]
        {
            ui.horizontal(|ui| {
                // Un tema borrado cuenta como sin elegir.
                let shown = choice.as_ref().filter(|name| names.contains(name)).cloned();
                egui::ComboBox::from_id_salt(label)
                    .width(190.0)
                    .selected_text(shown.clone().unwrap_or_else(|| "Sin elegir".into()))
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(shown.is_none(), "Sin elegir").clicked() {
                            *choice = None;
                        }
                        for name in &names {
                            if ui.selectable_label(shown.as_ref() == Some(name), name).clicked() {
                                *choice = Some(name.clone());
                            }
                        }
                    });
                ui.label(label);
            });
        }
        ui.colored_label(
            p.muted,
            "Sin elegir, ese modo usa tus colores. Elegir un tema arriba lo asigna al modo que se ve ahora; editar tus colores lo deja sin elegir.",
        );
        if look != self.prefs.appearance {
            self.prefs.appearance = look;
            self.save_config();
        }
    }

    fn draw_save_theme(&mut self, ui: &mut Ui, p: &Palette) {
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.theme_name)
                .hint_text("Nombre del tema")
                .margin(egui::Margin::symmetric(10, 7))
                .desired_width(226.0);
            let enter = ui.add(field).lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let text = egui::RichText::new("Guardar tema").color(p.on_accent);
            let save = ui.add(egui::Button::new(text).fill(p.accent)).clicked() || enter;
            let name = self.theme_name.trim().to_owned();
            if !save || name.is_empty() {
                return;
            }
            let taken = BUILT_IN.iter().any(|(other, _)| *other == name)
                || self.prefs.themes.iter().any(|theme| theme.name == name);
            if taken {
                self.notify(format!("Ya hay un tema llamado \"{name}\"."));
                return;
            }
            self.notify(format!("Se guardó el tema \"{name}\"."));
            self.prefs.themes.push(Theme { name, colors: self.prefs.colors });
            self.theme_name.clear();
            self.save_config();
        });
    }
}

/// Muestra de un tema: una ventana en miniatura con sus colores.
fn card(ui: &mut Ui, name: &str, colors: Colors, active: bool, p: &Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(CARD + vec2(0.0, 24.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let sample = Rect::from_min_size(rect.min, CARD);
    let (center, columns) = (Palette::center(colors), Palette::columns(colors));
    let painter = ui.painter();
    painter.rect_filled(sample, 10.0, columns.base);
    let page = Rect::from_min_max(sample.min + vec2(36.0, 0.0), sample.max - vec2(0.0, 18.0));
    let mut mesh = egui::Mesh::default();
    for (corner, color) in [
        (page.left_top(), center.base),
        (page.right_top() - vec2(10.0, 0.0), center.base),
        (page.right_bottom() - vec2(10.0, 0.0), center.far),
        (page.left_bottom(), center.far),
    ] {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
    for (i, width) in [44.0, 62.0, 52.0].into_iter().enumerate() {
        let line = Rect::from_min_size(page.min + vec2(8.0, 10.0 + i as f32 * 12.0), vec2(width, 5.0));
        painter.rect_filled(line, 2.5, if i == 0 { center.mark } else { center.ink });
    }
    for i in 0..3 {
        let line = Rect::from_min_size(sample.min + vec2(8.0, 12.0 + i as f32 * 11.0), vec2(20.0, 4.0));
        painter.rect_filled(line, 2.0, columns.ink);
    }
    painter.circle_filled(pos2(sample.center().x, sample.bottom() - 9.0), 6.0, columns.accent);

    if active || response.hovered() || response.has_focus() {
        let stroke = Stroke::new(if active { 3.0 } else { 1.5 }, p.mark);
        painter.rect_stroke(sample, 10.0, stroke, StrokeKind::Outside);
    }
    let label = Rect::from_min_max(pos2(rect.left(), sample.bottom() + 4.0), rect.max);
    text_in(ui, label, name, body(13.0), if active { p.mark } else { p.ink }, Align::Center);
    describe(&response, name);
    response
}

fn color_row(ui: &mut Ui, color: &mut [u8; 3], name: &str, detail: &str, p: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size = vec2(56.0, 32.0);
        let swatch = ui.color_edit_button_srgb(color).on_hover_text("Cambiar color");
        // Una muestra igual al fondo se perdería sin borde.
        let stroke = Stroke::new(1.5, p.ink);
        ui.painter().rect_stroke(swatch.rect, 8.0, stroke, StrokeKind::Inside);
        // Mientras se escribe manda el texto; si no, el color vigente.
        let id = Id::unique(("color-text", name));
        let draft = ui.data(|d| d.get_temp::<String>(id));
        let mut text = draft
            .filter(|_| ui.memory(|m| m.has_focus(id)))
            .unwrap_or_else(|| color_hex(*color));
        let valid = parse_color(&text).is_some();
        let field = egui::TextEdit::singleline(&mut text)
            .id(id)
            .text_color(if valid { p.ink } else { p.danger })
            .margin(egui::Margin::symmetric(10, 7))
            .desired_width(160.0);
        let field = ui.add(field).on_hover_text("HEX, RGB o HSL");
        if field.changed()
            && let Some(written) = parse_color(&text)
        {
            *color = written;
        }
        ui.data_mut(|d| d.insert_temp(id, text));
        ui.label(name);
        ui.colored_label(p.muted, detail);
    });
}

/// `HH:MM` de un minuto del día.
fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}
