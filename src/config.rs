//! Configuración persistente de Rust'n'Roll en `%APPDATA%\rust-n-roll\config.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "oscuro",
            Self::Light => "claro",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WindowCfg {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub x: Option<f32>,
    pub y: Option<f32>,
}

/// Carpeta de presets por defecto: la compartida con Veeet si existe.
pub fn presets_root_opt(override_root: Option<&String>) -> PathBuf {
    if let Some(root) = override_root {
        let path = PathBuf::from(root);
        if path.is_dir() {
            return path;
        }
    }
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::var("USERPROFILE").map(PathBuf::from).unwrap());
    base.join("veeet").join("presets")
}

/// Estado del ecualizador persistido en la config.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EqCfg {
    pub enabled: bool,
    /// Ganancias por banda en dB (−12..+12).
    pub gains: Vec<f32>,
}

impl Default for EqCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            gains: vec![0.0; 10],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub volume: f32,
    pub theme: Theme,
    /// Id del preset activo (`veeet::preset`); `None` = fábrica.
    pub preset: Option<String>,
    /// Carpeta de presets compartida con Veeet; `None` = `%APPDATA%\veeet\presets`.
    pub presets_root: Option<String>,
    /// Última carpeta usada en el diálogo de archivos.
    pub last_dir: Option<String>,
    /// Carpetas indexadas por la biblioteca.
    pub music_folders: Vec<String>,
    /// Client ID de la app de Spotify del usuario (Developer Dashboard).
    pub spotify_client_id: Option<String>,
    pub eq: EqCfg,
    pub window: WindowCfg,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            volume: 0.8,
            theme: Theme::default(),
            preset: None,
            presets_root: None,
            last_dir: None,
            music_folders: Vec::new(),
            spotify_client_id: None,
            eq: EqCfg::default(),
            window: WindowCfg::default(),
        }
    }
}

impl Config {
    pub fn dir() -> PathBuf {
        let base = std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::var("USERPROFILE").map(PathBuf::from).unwrap());
        base.join("rust-n-roll")
    }

    pub fn path() -> PathBuf {
        Self::dir().join("config.toml")
    }

    /// Carpeta de presets: la compartida con Veeet si existe (decisión del
    /// proyecto), o una propia si el usuario la sobrescribió en la config.
    pub fn presets_root(&self) -> PathBuf {
        presets_root_opt(self.presets_root.as_ref())
    }

    pub fn load() -> Self {
        match std::fs::read_to_string(Self::path()) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(config) => config,
                Err(err) => {
                    log::warn!("config.toml inválido ({err}); usando valores por defecto");
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self) {
        let dir = Self::dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            log::warn!("No se pudo crear {}: {err}", dir.display());
            return;
        }
        match toml::to_string_pretty(self) {
            Ok(text) => {
                if let Err(err) = std::fs::write(Self::path(), text) {
                    log::warn!("No se pudo guardar la config: {err}");
                }
            }
            Err(err) => log::warn!("No se pudo serializar la config: {err}"),
        }
    }
}
