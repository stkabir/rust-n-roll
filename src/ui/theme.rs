//! Colores, letras y estilo de los controles.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

use crate::config::Theme;

#[derive(Clone, Copy)]
pub struct Palette {
    /// Fondo único de la ventana.
    pub base: Color32,
    /// Campos, menús y filas señaladas.
    pub raised: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub danger: Color32,
    pub accent: Color32,
    /// Texto e iconos sobre el acento.
    pub on_accent: Color32,
    /// Lo que está sonando.
    pub live: Color32,
    /// Lo que está activo: pestaña, aleatorio, página abierta.
    pub mark: Color32,
}

/// Rosa del logo: marca lo que está sonando.
pub const PINK: Color32 = Color32::from_rgb(222, 93, 131);

impl Palette {
    /// Colores del logo: azul para los controles y rosa solo para lo que suena.
    /// La mostaza marca lo activo. El fondo es casi neutro.
    pub fn new(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self {
                base: Color32::from_rgb(9, 14, 30),
                raised: Color32::from_rgb(22, 31, 58),
                line: Color32::from_rgb(46, 59, 98),
                ink: Color32::from_rgb(238, 242, 252),
                muted: Color32::from_rgb(150, 164, 198),
                danger: Color32::from_rgb(255, 160, 150),
                accent: Color32::from_rgb(100, 149, 237),
                on_accent: Color32::from_rgb(9, 14, 30),
                live: PINK,
                mark: Color32::from_rgb(225, 173, 1),
            },
            // En fondo claro el azul y el rosa del logo se ven pálidos.
            Theme::Light => Self {
                base: Color32::from_rgb(248, 250, 254),
                raised: Color32::from_rgb(232, 238, 250),
                line: Color32::from_rgb(197, 209, 236),
                ink: Color32::from_rgb(11, 31, 75),
                muted: Color32::from_rgb(82, 97, 135),
                danger: Color32::from_rgb(179, 38, 30),
                accent: Color32::from_rgb(45, 97, 199),
                on_accent: Color32::WHITE,
                live: Color32::from_rgb(190, 48, 94),
                mark: Color32::from_rgb(140, 100, 0),
            },
        }
    }
}

/// Pinta la barra de título de Windows con el fondo de la app (Windows 11).
pub fn paint_caption(hwnd: isize, p: &Palette) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
    };
    for (attribute, color) in [(DWMWA_CAPTION_COLOR, p.base), (DWMWA_TEXT_COLOR, p.muted)] {
        // COLORREF: 0x00BBGGRR.
        let value = u32::from_le_bytes([color.r(), color.g(), color.b(), 0]);
        // SAFETY: la ventana es de este proceso y `value` vive durante la llamada.
        let result = unsafe {
            DwmSetWindowAttribute(HWND(hwnd as _), attribute, (&raw const value).cast(), 4)
        };
        if let Err(err) = result {
            log::debug!("Color de la barra de título: {err}");
        }
    }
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
    v.panel_fill = p.base;
    v.window_fill = p.raised;
    v.window_stroke = Stroke::NONE;
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(12);
    v.extreme_bg_color = p.raised;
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
        state.corner_radius = CornerRadius::same(8);
        state.expansion = 0.0;
    }
    // El foco de teclado se marca con el acento.
    w.active.bg_stroke = Stroke::new(1.5, p.accent);

    ctx.set_theme(egui_theme);
    ctx.set_visuals_of(egui_theme, v);
    ctx.all_styles_mut(|style| {
        style.text_styles.insert(TextStyle::Body, body(13.5));
        style.text_styles.insert(TextStyle::Button, body(13.5));
        style.text_styles.insert(TextStyle::Small, body(12.0));
        style.text_styles.insert(TextStyle::Heading, display(20.0));
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 5.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.slider_rail_height = 4.0;
    });
}
