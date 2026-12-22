//! Colores de la interfaz y temas incluidos.

use serde::{Deserialize, Serialize};

/// Los colores que se eligen, en RGB. El resto sale de ellos.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "HexColors", into = "HexColors")]
pub struct Colors {
    /// Columnas y barra de reproducción.
    pub columns: [u8; 3],
    pub center: [u8; 3],
    pub text: [u8; 3],
    pub accent: [u8; 3],
    /// Cuánto se funden las columnas con el centro, de 0 a 100.
    pub blend: u8,
}

impl Default for Colors {
    fn default() -> Self {
        BUILT_IN[0].1
    }
}

impl Colors {
    /// Punto intermedio entre dos juegos de colores.
    pub fn lerp(self, to: Self, t: f32) -> Self {
        let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        let mix = |a: [u8; 3], b: [u8; 3]| [0, 1, 2].map(|i| channel(a[i], b[i]));
        Self {
            columns: mix(self.columns, to.columns),
            center: mix(self.center, to.center),
            text: mix(self.text, to.text),
            accent: mix(self.accent, to.accent),
            blend: channel(self.blend, to.blend),
        }
    }
}

const fn colors(columns: u32, center: u32, text: u32, accent: u32, blend: u8) -> Colors {
    const fn rgb(hex: u32) -> [u8; 3] {
        [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
    }
    Colors {
        columns: rgb(columns),
        center: rgb(center),
        text: rgb(text),
        accent: rgb(accent),
        blend,
    }
}

/// Temas incluidos. El primero es el de fábrica.
pub const BUILT_IN: [(&str, Colors); 25] = [
    ("Aciano", colors(0xA9C6FA, 0xE3ECFD, 0x17206B, 0x9A0B42, 0)),
    ("Jade", colors(0x9CE0C4, 0xE3F7EE, 0x0B4436, 0xA3261A, 0)),
    ("Lavanda", colors(0xCDB9F2, 0xF0E9FC, 0x3A1578, 0x8F0A4C, 0)),
    ("Coral", colors(0xFFB8A2, 0xFFEBE4, 0x5E1030, 0x00565A, 0)),
    ("Girasol", colors(0xF9D36B, 0xFFF6DC, 0x4A2500, 0x0B4C8C, 0)),
    ("Cereza", colors(0x3A0713, 0x6B0F26, 0xFFD3DA, 0xFFB347, 0)),
    ("Atardecer", colors(0x3B0F3F, 0x7A1F3D, 0xFFD9A0, 0xFF9A76, 90)),
    ("Aurora", colors(0x06302F, 0x2A1F5E, 0x9DF5E3, 0x7CF29C, 100)),
    ("Algodón de azúcar", colors(0xA8DCF5, 0xFBCFE3, 0x4A1060, 0xA00A55, 100)),
    ("Neón", colors(0x1B0B3B, 0x5A0F52, 0x5CF2E3, 0xFF6FB5, 85)),
    ("Medianoche", colors(0x0A1030, 0x17235C, 0x8FD3FF, 0xFFC857, 0)),
    ("Carbón", colors(0x101012, 0x1E1E22, 0xF2F2F2, 0xFF8A3D, 0)),
    ("Obsidiana", colors(0x000000, 0x12101C, 0xC9B6FF, 0x5CFFB1, 0)),
    ("Bosque", colors(0x08201A, 0x0F3B2C, 0xB6F5C9, 0xFFD166, 0)),
    ("Ciruela", colors(0x1F0A24, 0x3D1247, 0xF5C2FF, 0xFFB84D, 0)),
    ("Café", colors(0x1C110B, 0x38231A, 0xFFDDB0, 0xFF9F5A, 0)),
    ("Abismo", colors(0x03161F, 0x07384A, 0x7DF0FF, 0xFF9F7D, 0)),
    ("Pizarra", colors(0x151B24, 0x26323F, 0xD6E6F5, 0xF7C948, 0)),
    ("Brasa", colors(0x1A0B08, 0x4A1409, 0xFFD9A8, 0xFF8552, 70)),
    ("Galaxia", colors(0x0C0724, 0x2C1160, 0xC8B5FF, 0xFF7AD9, 85)),
    ("Eclipse", colors(0x08080C, 0x33210A, 0xFFE3A3, 0xFF9640, 80)),
    ("Menta", colors(0xB5EBD6, 0xEFFBF6, 0x0A4A3C, 0xB01245, 0)),
    ("Durazno", colors(0xFFCFB0, 0xFFF3EA, 0x6B1F12, 0x8A1550, 0)),
    ("Arena", colors(0xE6D3B3, 0xFBF6EB, 0x46300F, 0x9A3412, 0)),
    ("Cielo", colors(0xBBDDF8, 0xF1EAFC, 0x1B2F6E, 0x8A1C9C, 80)),
];

/// Cuándo se usa cada tema.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Sigue al sistema.
    #[default]
    System,
    Light,
    Dark,
    /// Claro desde `light_at` y oscuro desde `dark_at`.
    Schedule,
}

/// Qué tema va en el modo claro y cuál en el oscuro. Sin elegir, vale el
/// tema predeterminado de la app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub mode: Mode,
    /// Nombre de un tema incluido o guardado.
    pub light: Option<String>,
    pub dark: Option<String>,
    /// Minuto del día en que empieza el modo claro con `Mode::Schedule`.
    pub light_at: u16,
    /// Minuto del día en que empieza el modo oscuro con `Mode::Schedule`.
    pub dark_at: u16,
}

impl Default for Appearance {
    fn default() -> Self {
        Self { mode: Mode::System, light: None, dark: None, light_at: 7 * 60, dark_at: 19 * 60 }
    }
}

/// Minutos desde la medianoche, en hora local.
pub fn now_minutes() -> u16 {
    use chrono::Timelike;
    let now = chrono::Local::now();
    (now.hour() * 60 + now.minute()) as u16
}

impl Appearance {
    /// Si el modo vigente es el oscuro. `system_dark` es lo que reporta el
    /// sistema; si no se sabe, `None`.
    pub fn is_dark(&self, system_dark: Option<bool>) -> Option<bool> {
        Some(match self.mode {
            Mode::Light => false,
            Mode::Dark => true,
            Mode::System => system_dark?,
            Mode::Schedule => {
                let (light, dark, now) = (self.light_at, self.dark_at, now_minutes());
                if light <= dark {
                    !(light..dark).contains(&now)
                } else {
                    (dark..light).contains(&now)
                }
            }
        })
    }

    /// El tema elegido para el modo vigente, si lo hay.
    pub fn slot_mut(&mut self, system_dark: Option<bool>) -> Option<&mut Option<String>> {
        let dark = self.is_dark(system_dark)?;
        Some(if dark { &mut self.dark } else { &mut self.light })
    }

    /// Colores del tema elegido para el modo vigente. Si no se sabe el modo,
    /// no se cambia nada.
    pub fn colors(&self, system_dark: Option<bool>, saved: &[Theme]) -> Option<Colors> {
        let name = if self.is_dark(system_dark)? { &self.dark } else { &self.light };
        find(name.as_deref()?, saved)
    }
}

/// Los colores de un tema por su nombre.
pub fn find(name: &str, saved: &[Theme]) -> Option<Colors> {
    saved
        .iter()
        .find(|theme| theme.name == name)
        .map(|theme| theme.colors)
        .or_else(|| BUILT_IN.iter().find(|(other, _)| *other == name).map(|(_, colors)| *colors))
}

/// Tema guardado por el usuario.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub colors: Colors,
}

pub fn color_hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Lee un color escrito como `#6495ed`, `#69e`, `rgb(100, 149, 237)`,
/// `100 149 237` o `hsl(219, 79%, 66%)`.
pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let text = text.trim().to_lowercase();
    let body = text.trim_start_matches("rgb").trim_start_matches("hsl");
    let parts: Vec<&str> = body
        .split(|c: char| c.is_whitespace() || "(),%°".contains(c))
        .filter(|part| !part.is_empty())
        .collect();
    if let [a, b, c] = parts[..] {
        let values = [a.parse::<f32>().ok()?, b.parse().ok()?, c.parse().ok()?];
        let hsl = text.starts_with("hsl");
        let limits = if hsl { [360.0, 100.0, 100.0] } else { [255.0; 3] };
        if values.iter().zip(limits).any(|(v, max)| !(0.0..=max).contains(v)) {
            return None;
        }
        return Some(if hsl { hsl_to_rgb(values) } else { values.map(|v| v.round() as u8) });
    }
    let digits = text.strip_prefix('#').unwrap_or(&text);
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some([(value >> 16) as u8, (value >> 8) as u8, value as u8]),
        // Cada dígito se repite: `#69e` es `#6699ee`.
        3 => Some([8, 4, 0].map(|shift| (value >> shift & 0xF) as u8 * 17)),
        _ => None,
    }
}

fn hsl_to_rgb([hue, saturation, light]: [f32; 3]) -> [u8; 3] {
    let (saturation, light) = (saturation / 100.0, light / 100.0);
    let range = saturation * light.min(1.0 - light);
    [0.0, 8.0, 4.0].map(|n| {
        let k = (n + hue / 30.0) % 12.0;
        let value = light - range * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (value * 255.0).round() as u8
    })
}

/// Como se guardan: `#rrggbb`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct HexColors {
    columns: String,
    center: String,
    text: String,
    accent: String,
    blend: u8,
}

impl From<HexColors> for Colors {
    /// Si falta alguno o no es válido, vuelven los de fábrica: mezclar los de
    /// dos temas no daría ninguno.
    fn from(hex: HexColors) -> Self {
        let read = || {
            Some(Self {
                columns: parse_color(&hex.columns)?,
                center: parse_color(&hex.center)?,
                text: parse_color(&hex.text)?,
                accent: parse_color(&hex.accent)?,
                blend: hex.blend.min(100),
            })
        };
        read().unwrap_or_default()
    }
}

impl From<Colors> for HexColors {
    fn from(colors: Colors) -> Self {
        Self {
            columns: color_hex(colors.columns),
            center: color_hex(colors.center),
            text: color_hex(colors.text),
            accent: color_hex(colors.accent),
            blend: colors.blend,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_uses_its_chosen_theme_and_falls_back_to_the_default() {
        let saved = [Theme { name: "Mío".into(), colors: BUILT_IN[5].1 }];
        let mut look = Appearance { dark: Some("Mío".into()), ..Default::default() };
        // Sin elegir el claro, o sin saber qué es el sistema: el predeterminado.
        assert_eq!(look.colors(Some(false), &saved), None);
        assert_eq!(look.colors(None, &saved), None);
        assert_eq!(look.colors(Some(true), &saved), Some(BUILT_IN[5].1));
        look.mode = Mode::Light;
        look.light = Some("Menta".into());
        assert_eq!(look.colors(Some(true), &saved), find("Menta", &saved));
        // Un tema borrado cuenta como sin elegir.
        look.light = Some("Borrado".into());
        assert_eq!(look.colors(None, &saved), None);
    }

    #[test]
    fn colors_can_be_written_in_several_ways() {
        let blue = Some([100, 149, 237]);
        for text in ["#6495ED", "6495ed", "rgb(100, 149, 237)", "100 149 237", "100,149,237"] {
            assert_eq!(parse_color(text), blue, "{text}");
        }
        assert_eq!(parse_color("#69e"), Some([0x66, 0x99, 0xEE]));
        assert_eq!(parse_color("hsl(0, 100%, 50%)"), Some([255, 0, 0]));
        assert_eq!(parse_color("hsl(120 100% 25%)"), Some([0, 128, 0]));
        for text in ["", "#12", "azul", "300, 0, 0", "hsl(0, 200%, 50%)", "1 2", "+12345"] {
            assert_eq!(parse_color(text), None, "{text}");
        }
    }
}
