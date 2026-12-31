//! Colores, letras y estilo de los controles.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

use crate::themes::Colors;

#[derive(Clone, Copy)]
pub struct Palette {
    /// Fondo de la zona, arriba.
    pub base: Color32,
    /// Fondo de la zona, abajo: se acerca al de la otra si el tema mezcla.
    pub far: Color32,
    /// Campos, botones y filas señaladas.
    pub raised: Color32,
    /// Fondo de los menús.
    pub menu: Color32,
    pub line: Color32,
    /// Riel de las barras, oscuro para que resalte el avance.
    pub track: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub danger: Color32,
    pub accent: Color32,
    /// Texto e iconos sobre el acento.
    pub on_accent: Color32,
    /// Títulos, lo que suena y lo que está activo.
    pub mark: Color32,
}

fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn luminance(color: Color32) -> f32 {
    let [r, g, b, _] = egui::Rgba::from(color).to_array();
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// El mismo color, ajustado solo lo necesario para leerse: se aclara en fondos
/// oscuros; en los claros se vuelve más intenso y luego más oscuro.
fn readable(color: Color32, background: Color32, dark: bool, min: f32) -> Color32 {
    let steps = (0..=20).map(|i| i as f32 / 20.0);
    if dark {
        return steps
            .map(|t| color.lerp_to_gamma(Color32::WHITE, t))
            .find(|c| contrast(*c, background) >= min)
            .unwrap_or(Color32::WHITE);
    }
    let [r, g, b, _] = color.to_array();
    let (low, high) = (r.min(g).min(b) as f32, r.max(g).max(b) as f32);
    // Más saturación con el mismo brillo. Un gris no tiene tono que reforzar.
    let boost = if high - low > 12.0 { ((high * 0.75) / (high - low)).max(1.0) } else { 1.0 };
    let deep = |c: u8| (high - (high - c as f32) * boost) as u8;
    let deep = Color32::from_rgb(deep(r), deep(g), deep(b));
    steps
        .clone()
        .map(|t| color.lerp_to_gamma(deep, t))
        .chain(steps.map(|t| deep.lerp_to_gamma(Color32::BLACK, t)))
        .find(|c| contrast(*c, background) >= min)
        .unwrap_or(Color32::BLACK)
}

fn is_dark(color: Color32) -> bool {
    contrast(Color32::WHITE, color) > contrast(Color32::BLACK, color)
}

/// Variaciones del fondo, con su mismo tono: columnas, campos y líneas.
fn surfaces(background: [u8; 3], dark: bool) -> [Color32; 3] {
    let base = background.map(f32::from);
    let color = |[r, g, b]: [f32; 3]| Color32::from_rgb(r as u8, g as u8, b as u8);
    let shades = if dark {
        [(0.72, 0.0), (1.3, 8.0), (1.6, 22.0)]
            .map(|(scale, offset)| color(base.map(|c| c * scale + offset)))
    } else {
        // Se quita más de lo que el color ya tiene menos, para reforzar su tono.
        let missing = base.map(|c| 255.0 - c);
        let most = missing.into_iter().fold(0.0, f32::max);
        let drop = if most < 8.0 {
            [44.0; 3]
        } else {
            missing.map(|m| m / most * (most * 1.9).clamp(44.0, 76.0))
        };
        [0.28, 0.52, 1.0].map(|share| color([0, 1, 2].map(|i| base[i] - drop[i] * share)))
    };
    // Un tono medio no puede acercarse más al del texto: se aleja.
    let (text, away) =
        if dark { (Color32::WHITE, Color32::BLACK) } else { (Color32::BLACK, Color32::WHITE) };
    if contrast(text, shades[1]) >= 4.5 {
        return shades;
    }
    [0.14, 0.28, 0.45].map(|t| rgb(background).lerp_to_gamma(away, t))
}

/// Cada zona de la ventana tiene su fondo. El texto va en letras e iconos; el
/// resaltado, en títulos, controles y lo activo.
impl Palette {
    pub fn center(colors: Colors) -> Self {
        Self::zone(colors.center, colors.columns, colors)
    }

    /// Columnas y barra de reproducción.
    pub fn columns(colors: Colors) -> Self {
        Self::zone(colors.columns, colors.center, colors)
    }

    fn zone(background: [u8; 3], other: [u8; 3], colors: Colors) -> Self {
        let base = rgb(background);
        let accent = rgb(colors.accent);
        let dark = is_dark(base);
        let [panel, raised, line] = surfaces(background, dark);
        let text = if dark { Color32::WHITE } else { Color32::BLACK };
        // Las dos zonas se encuentran a la mitad, si ahí el texto aún se lee.
        let mix = colors.blend as f32 / 200.0;
        let far = (0..=10)
            .rev()
            .map(|i| base.lerp_to_gamma(rgb(other), mix * i as f32 / 10.0))
            .find(|c| contrast(text, *c) >= contrast(text, base).min(5.5))
            .unwrap_or(base);
        // El texto debe leerse en el menos favorable de los fondos.
        let worst = [base, far, if dark { raised } else { far }]
            .into_iter()
            .min_by(|a, b| contrast(text, *a).total_cmp(&contrast(text, *b)))
            .unwrap_or(base);
        Self {
            base,
            far,
            raised,
            menu: if dark { panel } else { base.lerp_to_gamma(Color32::WHITE, 0.7) },
            line,
            track: if dark { line } else { line.lerp_to_gamma(Color32::BLACK, 0.35) },
            ink: readable(rgb(colors.text), worst, dark, 5.2),
            muted: readable(rgb(colors.text), worst, dark, 4.2),
            danger: readable(Color32::from_rgb(200, 30, 30), worst, dark, 4.5),
            accent,
            on_accent: if contrast(Color32::WHITE, accent) > 4.5 {
                Color32::WHITE
            } else {
                Color32::from_rgb(44, 22, 34)
            },
            mark: readable(accent, worst, dark, 3.0),
        }
    }

    /// Sobre el visor, que siempre es negro.
    pub fn on_scene(colors: Colors) -> Self {
        let light = |color, min| readable(rgb(color), Color32::BLACK, true, min);
        Self {
            ink: light(colors.text, 11.0),
            muted: light(colors.text, 8.0),
            mark: light(colors.accent, 7.0),
            ..Self::center(colors)
        }
    }
}

/// Esquinas redondeadas y borde de la ventana, con los colores de la app
/// (Windows 11).
#[cfg(windows)]
pub fn frame_window(hwnd: isize, p: &Palette) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    // COLORREF: 0x00BBGGRR.
    let border = u32::from_le_bytes([p.line.r(), p.line.g(), p.line.b(), 0]);
    let round = DWMWCP_ROUND.0 as u32;
    for (attribute, value) in
        [(DWMWA_BORDER_COLOR, border), (DWMWA_WINDOW_CORNER_PREFERENCE, round)]
    {
        // SAFETY: la ventana es de este proceso y `value` vive durante la llamada.
        let result = unsafe {
            DwmSetWindowAttribute(HWND(hwnd as _), attribute, (&raw const value).cast(), 4)
        };
        if let Err(err) = result {
            log::debug!("Marco de la ventana: {err}");
        }
    }
}

#[cfg(not(windows))]
pub fn frame_window(_window: isize, _p: &Palette) {}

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
            "../../../veeet/assets/fonts/Outfit-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "instrument".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../veeet/assets/fonts/InstrumentSans-Regular.ttf"
        ))),
    );
    // Outfit cae en las mismas fuentes de respaldo, para títulos con símbolos.
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, "instrument".to_owned());
    let mut outfit = proportional.clone();
    outfit.insert(0, "outfit".to_owned());
    fonts.families.insert(FontFamily::Name("outfit".into()), outfit);
    // Letra a mano para la cinta del casete: la de Windows, si está.
    let mut hand = fonts.families[&FontFamily::Proportional].clone();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    if let Ok(bytes) = std::fs::read(std::path::Path::new(&windir).join("Fonts").join("Inkfree.ttf")) {
        fonts.font_data.insert("hand".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
        hand.insert(0, "hand".to_owned());
    }
    fonts.families.insert(FontFamily::Name("hand".into()), hand);
    ctx.set_fonts(fonts);
}

/// Letra a mano, para la cinta del casete.
pub fn hand(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("hand".into()))
}

/// Colores de las barras deslizantes: riel visible y avance con el acento.
pub fn slider_colors(ui: &mut egui::Ui, p: &Palette) {
    let v = ui.visuals_mut();
    v.selection.bg_fill = p.accent;
    v.widgets.inactive.bg_fill = p.track;
}

/// Colores de los controles estándar de egui con esa paleta.
pub fn visuals(p: &Palette) -> egui::Visuals {
    let mut v = egui::Visuals::light();
    v.panel_fill = p.base;
    v.window_fill = p.menu;
    v.window_stroke = Stroke::new(1.0, p.line);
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

    v
}

pub fn apply(ctx: &egui::Context, p: &Palette) {
    ctx.set_theme(egui::Theme::Light);
    ctx.set_visuals_of(egui::Theme::Light, visuals(p));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::BUILT_IN;

    #[test]
    fn text_is_readable_on_any_background() {
        let levels = || (0..=255u8).step_by(15);
        for (r, g, b) in levels().flat_map(|r| levels().flat_map(move |g| levels().map(move |b| (r, g, b)))) {
            check(Palette::center(Colors { center: [r, g, b], ..Default::default() }), &format!("{r},{g},{b}"));
            // También con la mezcla al máximo.
            let mixed = Colors { columns: [r, g, b], blend: 100, ..Default::default() };
            check(Palette::columns(mixed), &format!("{r},{g},{b} mezclado"));
        }
        for (name, colors) in BUILT_IN {
            check(Palette::center(colors), name);
            check(Palette::columns(colors), name);
        }
    }

    /// Si contrastan por sí solos, se ven tal como se eligieron.
    #[test]
    fn built_in_themes_have_strong_contrast() {
        for (name, colors) in BUILT_IN {
            for background in [colors.columns, colors.center] {
                let text = contrast(rgb(colors.text), rgb(background));
                let accent = contrast(rgb(colors.accent), rgb(background));
                assert!(text >= 7.0, "texto de {name}: {text}");
                assert!(accent >= 4.5, "resaltado de {name}: {accent}");
            }
        }
    }

    fn check(p: Palette, background: &str) {
        for (place, surface) in [("fondo", p.base), ("fondo bajo", p.far), ("menús", p.menu)] {
            for (text, color, min) in
                [("texto", p.ink, 4.0), ("secundario", p.muted, 4.0), ("título", p.mark, 2.9)]
            {
                let found = contrast(color, surface);
                assert!(found >= min, "{text} en {place} con {background}: {found}");
            }
        }
        assert!(contrast(p.ink, p.raised) >= 3.0, "botones con {background}");
    }
}
