//! Colores, letras y estilo de los controles. El acento sale de la escena
//! activa, con los mismos valores que usa Veeet.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};
use veeet::viz::VisualPreset;

use crate::config::Theme;

#[derive(Clone, Copy)]
pub struct Palette {
    /// Navegación y barra de reproducción.
    pub rail: Color32,
    /// Fondo de las vistas.
    pub surface: Color32,
    /// Filas señaladas, botones y menús.
    pub raised: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub danger: Color32,
    pub accent: Color32,
}

impl Palette {
    pub fn new(theme: Theme, preset: VisualPreset) -> Self {
        let accent = scene_accent(preset);
        match theme {
            Theme::Dark => Self {
                rail: Color32::from_rgb(16, 26, 39),
                surface: Color32::from_rgb(22, 34, 49),
                raised: Color32::from_rgb(36, 53, 75),
                line: Color32::from_rgb(49, 68, 93),
                ink: Color32::from_rgb(234, 240, 247),
                muted: Color32::from_rgb(157, 176, 198),
                danger: Color32::from_rgb(255, 154, 143),
                accent,
            },
            Theme::Light => Self {
                rail: Color32::from_rgb(220, 231, 243),
                surface: Color32::from_rgb(246, 249, 253),
                raised: Color32::from_rgb(208, 223, 239),
                line: Color32::from_rgb(176, 195, 215),
                ink: Color32::from_rgb(20, 32, 46),
                muted: Color32::from_rgb(76, 96, 119),
                danger: Color32::from_rgb(179, 38, 30),
                // Los acentos están pensados para fondo negro.
                accent: accent.lerp_to_gamma(Color32::from_rgb(10, 50, 90), 0.45),
            },
        }
    }
}

fn scene_accent(preset: VisualPreset) -> Color32 {
    let (r, g, b) = match preset {
        VisualPreset::WavyForm3 => (96, 226, 255),
        VisualPreset::WaveRing => (255, 178, 92),
        VisualPreset::Alchemy => (110, 235, 170),
        VisualPreset::Ambience => (178, 140, 255),
        VisualPreset::Scope => (150, 255, 100),
        VisualPreset::Niagara => (90, 225, 225),
        VisualPreset::Windmill => (255, 140, 110),
        VisualPreset::XMarks => (255, 214, 80),
        VisualPreset::Particles => (255, 120, 200),
        VisualPreset::Corona => (255, 170, 60),
        VisualPreset::Spikes => (164, 235, 12),
        VisualPreset::Sphere => (110, 160, 255),
        VisualPreset::Gravity => (200, 120, 255),
        VisualPreset::Plenoptic => (120, 190, 255),
        VisualPreset::Attractor => (80, 230, 200),
    };
    Color32::from_rgb(r, g, b)
}

/// Outfit: títulos de vista y de canción.
pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("outfit".into()))
}

/// Instrument Sans: todo lo demás.
pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Fuentes OFL de Veeet.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "outfit".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../music-player/assets/fonts/Outfit-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "instrument".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../music-player/assets/fonts/InstrumentSans-Regular.ttf"
        ))),
    );
    // Outfit cae en las mismas fuentes de respaldo, para títulos con símbolos.
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, "instrument".to_owned());
    let mut outfit = proportional.clone();
    outfit.insert(0, "outfit".to_owned());
    fonts.families.insert(FontFamily::Name("outfit".into()), outfit);
    ctx.set_fonts(fonts);
}

/// Colores de las barras deslizantes: riel visible y avance con el acento.
pub fn slider_colors(ui: &mut egui::Ui, p: &Palette) {
    let v = ui.visuals_mut();
    v.selection.bg_fill = p.accent;
    v.widgets.inactive.bg_fill = p.line;
}

/// Aplica la paleta a los controles estándar de egui.
pub fn apply(ctx: &egui::Context, theme: Theme, p: &Palette) {
    let (egui_theme, mut v) = match theme {
        Theme::Dark => (egui::Theme::Dark, egui::Visuals::dark()),
        Theme::Light => (egui::Theme::Light, egui::Visuals::light()),
    };
    v.panel_fill = p.surface;
    v.window_fill = p.raised;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.extreme_bg_color = p.rail;
    v.weak_text_color = Some(p.muted);
    v.selection.bg_fill = p.line;
    v.selection.stroke = Stroke::new(1.0, p.ink);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;

    let w = &mut v.widgets;
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.ink);
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    for (state, fill) in [
        (&mut w.inactive, p.raised),
        (&mut w.hovered, p.line),
        (&mut w.active, p.line),
        (&mut w.open, p.line),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0, p.ink);
        state.corner_radius = CornerRadius::same(6);
        state.expansion = 0.0;
    }
    // El foco de teclado se marca con el acento.
    w.active.bg_stroke = Stroke::new(1.5, p.accent);

    ctx.set_theme(egui_theme);
    ctx.set_visuals_of(egui_theme, v);
    ctx.all_styles_mut(|style| {
        style.text_styles.insert(TextStyle::Body, body(14.0));
        style.text_styles.insert(TextStyle::Button, body(14.0));
        style.text_styles.insert(TextStyle::Small, body(12.0));
        style.text_styles.insert(TextStyle::Heading, display(24.0));
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 32.0;
        style.spacing.slider_rail_height = 4.0;
    });
}
