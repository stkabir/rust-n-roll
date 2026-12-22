//! Ajustes rápidos del menú ⋯ de la barra: ecualizador, tema, carátulas y la
//! barra, sin abrir su página. Cada grupo es un submenú que dice a la derecha
//! lo que tiene elegido, para leerlo sin abrirlo.

use std::sync::atomic::Ordering;

use eframe::egui::{self, Color32, Ui};

use super::theme::Palette;
use super::transport::{BarTool, Strip};
use super::widgets::{
    menu_group_with, menu_heading, menu_item, menu_item_with, menu_line, menu_toggle, Icon, Lead,
};
use super::SettingsTab;
use crate::app::{Page, RnrApp};
use crate::config::{BarStyle, CoverSize, CoverStyle};
use crate::eq::{GENRES, PRESETS};
use crate::themes::{Colors, Mode, BUILT_IN};
use crate::text;

/// Alto máximo de una lista larga dentro de un submenú.
const LIST_HEIGHT: f32 = 360.0;

pub(super) const COVERS: [(CoverStyle, &str); 6] = [
    (CoverStyle::None, "Sin carátula"),
    (CoverStyle::Square, "Cuadrada"),
    (CoverStyle::Cd, "CD"),
    (CoverStyle::Vinyl, "Vinilo"),
    (CoverStyle::Cassette, "Casete"),
    (CoverStyle::CdCase, "Caja de CD"),
];

pub(super) const SIZES: [(CoverSize, &str); 3] =
    [(CoverSize::Small, "Chica"), (CoverSize::Medium, "Mediana"), (CoverSize::Large, "Grande")];

pub(super) const MODES: [(Mode, &str); 4] = [
    (Mode::System, "Como el sistema"),
    (Mode::Light, "Siempre claro"),
    (Mode::Dark, "Siempre oscuro"),
    (Mode::Schedule, "Por horario"),
];

pub(super) const BAR_STYLES: [(BarStyle, &str); 2] = [(BarStyle::Glass, "Glass"), (BarStyle::Clasic, "Clásica")];

const OPACITIES: [(u8, &str); 4] = [(0, "Transparente"), (25, "25 %"), (50, "50 %"), (75, "75 %")];

pub(super) const CROSSFADES: [(f32, &str); 4] = [(0.0, "Sin mezcla"), (3.0, "3 s"), (6.0, "6 s"), (12.0, "12 s")];

/// Nombre de la opción elegida de una lista.
fn name_of<T: PartialEq>(options: &[(T, &'static str)], value: &T) -> &'static str {
    options.iter().find(|(option, _)| option == value).map_or("", |(_, name)| name)
}

fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn swatch(colors: &Colors) -> Lead {
    Lead::Swatch(rgb(colors.center), rgb(colors.accent))
}

impl RnrApp {
    pub(super) fn draw_quick_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let (eq_name, eq_on) = self.eq_name();
        menu_group_with(ui, Lead::Icon(Icon::Equalizer), text::EQUALIZER, &eq_name, eq_on, p, |ui| {
            self.draw_quick_eq(ui, p)
        });
        let theme = self.theme_name(ui.ctx());
        menu_group_with(ui, Lead::Icon(Icon::Palette), "Tema", &theme, false, p, |ui| self.draw_quick_theme(ui, p));
        let cover = name_of(&COVERS, &self.prefs.scene_cover);
        menu_group_with(ui, Lead::Icon(Icon::Scenes), "Carátula", cover, false, p, |ui| self.draw_quick_cover(ui, p));
        let style = name_of(&BAR_STYLES, &self.prefs.bar_style);
        menu_group_with(ui, Lead::Icon(Icon::Rows), "Barra", style, false, p, |ui| self.draw_quick_bar(ui, p));
        menu_line(ui, p);
        let fade = self.prefs.crossfade > 0.0;
        let value = if fade { name_of(&CROSSFADES, &self.prefs.crossfade) } else { "No" };
        menu_group_with(ui, Lead::Icon(Icon::Shuffle), "Mezcla", value, fade, p, |ui| {
            self.draw_quick_crossfade(ui, p)
        });
        let left = self.sleep_left().map(|left| format!("{} min", left.as_secs().div_ceil(60)));
        let value = left.as_deref().unwrap_or("No");
        menu_group_with(ui, Lead::Icon(Icon::Pause), "Apagar en", value, left.is_some(), p, |ui| {
            self.draw_quick_sleep(ui, p)
        });
        if menu_toggle(ui, Lead::Icon(Icon::Wave), "Mover al ritmo", self.prefs.animate, p) {
            self.prefs.animate = !self.prefs.animate;
            self.save_config();
        }
    }

    /// Nombre del ajuste del ecualizador y si está prendido.
    pub(super) fn eq_name(&self) -> (String, bool) {
        let Some(eq) = self.engine.as_ref().map(|e| e.eq()) else {
            return (String::new(), false);
        };
        if !eq.enabled.load(Ordering::Relaxed) {
            return ("Apagado".into(), false);
        }
        let gains = eq.gains();
        let name = PRESETS.iter().find(|preset| preset.gains == gains).map_or("Personal", |preset| preset.name);
        (name.into(), true)
    }

    /// Nombre del tema que se ve.
    pub(super) fn theme_name(&self, ctx: &egui::Context) -> String {
        let visible = self.mode_colors(ctx);
        BUILT_IN
            .iter()
            .find(|(_, colors)| *colors == visible)
            .map(|(name, _)| (*name).to_owned())
            .or_else(|| self.prefs.themes.iter().find(|theme| theme.colors == visible).map(|theme| theme.name.clone()))
            .unwrap_or_else(|| "Personal".into())
    }

    /// Temporizador: pausa la música pasado un rato.
    fn draw_quick_sleep(&mut self, ui: &mut Ui, p: &Palette) {
        if let Some(left) = self.sleep_left() {
            let minutes = left.as_secs().div_ceil(60);
            menu_heading(ui, &format!("Se pausa en {minutes} min"), p);
            if menu_item(ui, "Cancelar temporizador", false, p) {
                self.set_sleep(None);
            }
            menu_line(ui, p);
        }
        for minutes in [15, 30, 45, 60, 90] {
            if menu_item(ui, &format!("{minutes} min"), false, p) {
                self.set_sleep(Some(std::time::Duration::from_secs(minutes * 60)));
            }
        }
        if self.wants_play() && menu_item(ui, "Al terminar esta canción", false, p) {
            let left = (self.duration_secs() - self.position_secs()).max(0.0);
            self.set_sleep(Some(std::time::Duration::from_secs_f32(left)));
        }
    }

    /// Mezclar el final de un archivo con el inicio del siguiente.
    fn draw_quick_crossfade(&mut self, ui: &mut Ui, p: &Palette) {
        for (secs, label) in CROSSFADES {
            if menu_item(ui, label, self.prefs.crossfade == secs, p) {
                self.set_crossfade(secs);
            }
        }
    }

    /// Estilo, fondo y botones de la barra.
    fn draw_quick_bar(&mut self, ui: &mut Ui, p: &Palette) {
        let mut changed = false;
        let style = name_of(&BAR_STYLES, &self.prefs.bar_style);
        menu_group_with(ui, Lead::None, "Estilo", style, false, p, |ui| {
            for (style, label) in BAR_STYLES {
                if menu_item(ui, label, self.prefs.bar_style == style, p) {
                    self.prefs.bar_style = style;
                    changed = true;
                }
            }
        });
        if self.prefs.bar_style == BarStyle::Glass {
            let opacity = name_of(&OPACITIES, &self.prefs.glass_opacity);
            let value = if opacity.is_empty() { format!("{} %", self.prefs.glass_opacity) } else { opacity.into() };
            menu_group_with(ui, Lead::None, "Fondo", &value, false, p, |ui| {
                for (opacity, label) in OPACITIES {
                    if menu_item(ui, label, self.prefs.glass_opacity == opacity, p) {
                        self.prefs.glass_opacity = opacity;
                        changed = true;
                    }
                }
            });
        }
        for (strip, label) in [(Strip::Bar, "Botones de la barra"), (Strip::Scene, "Botones del visor")] {
            let shown = self.tools_of(strip).len().to_string();
            menu_group_with(ui, Lead::None, label, &shown, false, p, |ui| {
                for tool in BarTool::ALL {
                    if menu_toggle(ui, Lead::Icon(tool.icon()), tool.label(), self.strip_has(strip, tool), p) {
                        self.toggle_tool(strip, tool);
                    }
                }
            });
        }
        menu_line(ui, p);
        if menu_item(ui, "Ordenar botones…", false, p) {
            self.settings_tab = SettingsTab::Appearance;
            self.page = Page::Settings;
            self.show_page();
            ui.close();
        }
        if changed {
            self.save_config();
        }
    }

    fn draw_quick_eq(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(eq) = self.engine.as_ref().map(|e| e.eq()) else {
            menu_heading(ui, "Sin audio", p);
            self.see_all(ui, Page::Equalizer, p);
            return;
        };
        let enabled = eq.enabled.load(Ordering::Relaxed);
        let gains = eq.gains();
        let mut change = None;
        if menu_toggle(ui, Lead::None, "Prendido", enabled, p) {
            change = Some((!enabled, gains));
        }
        menu_line(ui, p);
        for genre in GENRES {
            let presets = || PRESETS.iter().filter(move |preset| preset.genre == genre);
            let chosen = presets().find(|preset| enabled && preset.gains == gains);
            let value = chosen.map_or("", |preset| preset.name);
            menu_group_with(ui, Lead::None, genre, value, chosen.is_some(), p, |ui| {
                for preset in presets() {
                    if menu_item(ui, preset.name, enabled && preset.gains == gains, p) {
                        change = Some((true, preset.gains));
                    }
                }
            });
        }
        if let Some((on, gains)) = change {
            eq.set(on, gains);
            self.save_config();
        }
        self.see_all(ui, Page::Equalizer, p);
    }

    /// Última opción de un submenú: abre la página con todo.
    fn see_all(&mut self, ui: &mut Ui, page: Page, p: &Palette) {
        menu_line(ui, p);
        if menu_item(ui, "Ver todo…", false, p) {
            self.page = page;
            self.show_page();
            ui.close();
        }
    }

    fn draw_quick_theme(&mut self, ui: &mut Ui, p: &Palette) {
        let mut look = self.prefs.appearance.clone();
        let mode = name_of(&MODES, &look.mode);
        menu_group_with(ui, Lead::None, "Modo", mode, false, p, |ui| {
            for (mode, label) in MODES {
                if menu_item(ui, label, look.mode == mode, p) {
                    look.mode = mode;
                }
            }
        });
        if look != self.prefs.appearance {
            self.prefs.appearance = look;
            self.save_config();
        }
        menu_line(ui, p);
        let visible = self.mode_colors(ui.ctx());
        let mut chosen = None;
        egui::ScrollArea::vertical().max_height(LIST_HEIGHT).show(ui, |ui| {
            if !self.prefs.themes.is_empty() {
                menu_heading(ui, "Tuyos", p);
                for theme in &self.prefs.themes {
                    if menu_item_with(ui, swatch(&theme.colors), &theme.name, visible == theme.colors, p) {
                        chosen = Some((theme.name.clone(), theme.colors));
                    }
                }
                menu_heading(ui, "De la app", p);
            }
            for (name, colors) in BUILT_IN {
                if menu_item_with(ui, swatch(&colors), name, visible == colors, p) {
                    chosen = Some((name.to_owned(), colors));
                }
            }
        });
        if let Some((name, colors)) = chosen {
            self.choose_theme(ui.ctx(), name, colors);
        }
        self.see_all(ui, Page::Themes, p);
    }

    fn draw_quick_cover(&mut self, ui: &mut Ui, p: &Palette) {
        let mut changed = false;
        let mut pick = |ui: &mut Ui, value: &mut CoverStyle| {
            for (style, label) in COVERS {
                if menu_item(ui, label, *value == style, p) {
                    *value = style;
                    changed = true;
                }
            }
        };
        let scene = name_of(&COVERS, &self.prefs.scene_cover);
        menu_group_with(ui, Lead::None, "En el visor", scene, false, p, |ui| pick(ui, &mut self.prefs.scene_cover));
        let queue = name_of(&COVERS, &self.prefs.queue_cover);
        menu_group_with(ui, Lead::None, "En la cola", queue, false, p, |ui| pick(ui, &mut self.prefs.queue_cover));
        if self.prefs.bar_style == BarStyle::Glass && self.prefs.scene_cover != CoverStyle::None {
            let size = name_of(&SIZES, &self.prefs.glass_cover);
            menu_group_with(ui, Lead::None, "Tamaño", size, false, p, |ui| {
                for (size, label) in SIZES {
                    if menu_item(ui, label, self.prefs.glass_cover == size, p) {
                        self.prefs.glass_cover = size;
                        changed = true;
                    }
                }
            });
        }
        menu_line(ui, p);
        if menu_toggle(ui, Lead::None, "Título siempre visible", self.prefs.keep_title, p) {
            self.prefs.keep_title = !self.prefs.keep_title;
            changed = true;
        }
        if self.prefs.scene_cover != CoverStyle::None
            && menu_toggle(ui, Lead::None, "Siempre al ampliar", self.prefs.cover_always, p)
        {
            self.prefs.cover_always = !self.prefs.cover_always;
            changed = true;
        }
        if menu_toggle(ui, Lead::None, "Grande en la cola", self.prefs.cover_queue, p) {
            self.prefs.cover_queue = !self.prefs.cover_queue;
            changed = true;
        }
        if changed {
            self.save_config();
        }
    }
}
