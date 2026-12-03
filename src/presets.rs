//! Presets de visualización, compartidos con Veeet.
//!
//! Lee los archivos TOML de `%APPDATA%\veeet\presets\{builtin,user,market}` —
//! la misma carpeta que usa Veeet — y convierte la tabla `[params]` de cada
//! uno directamente a `VisualCfg` (los campos coinciden por diseño).

use std::path::{Path, PathBuf};

use veeet::viz::{VisualCfg, VisualPreset};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Presets de fábrica guardados localmente.
    Builtin,
    /// Presets propios del usuario.
    User,
    /// Presets importados (marketplace local de Veeet).
    Market,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Builtin => "fábrica",
            Self::User => "propios",
            Self::Market => "importados",
        }
    }

    fn dir_name(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::User => "user",
            Self::Market => "market",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PresetEntry {
    pub id: String,
    pub name: String,
    pub origin: Origin,
    pub cfg: VisualCfg,
}

/// Preset de fábrica: la onda de Vizz con sus valores por defecto.
pub fn builtin_default() -> PresetEntry {
    PresetEntry {
        id: "builtin-default".to_string(),
        name: "Onda (fábrica)".to_string(),
        origin: Origin::Builtin,
        cfg: VisualCfg::default(),
    }
}

/// Escanea la carpeta compartida de presets. Si no existe (o está vacía)
/// devuelve solo el preset de fábrica.
pub fn scan(root: &Path) -> Vec<PresetEntry> {
    let mut entries = vec![builtin_default()];
    let origins = [Origin::Builtin, Origin::User, Origin::Market];
    for origin in origins {
        let dir = root.join(origin.dir_name());
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = read
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
            })
            .collect();
        files.sort();
        for path in files {
            if let Some(entry) = parse_file(&path, origin) {
                // Un id repetido gana por orden de carpeta: market > user > builtin.
                if let Some(existing) = entries
                    .iter()
                    .position(|e| e.id == entry.id && e.origin != origin)
                {
                    entries.remove(existing);
                }
                if !entries.iter().any(|e| e.id == entry.id) {
                    entries.push(entry);
                }
            }
        }
    }
    entries
}

/// Aplica un preset a mano: útil al arrastrar un `.veeet.toml` a la ventana.
pub fn parse_file(path: &Path, origin: Origin) -> Option<PresetEntry> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: toml::Value = toml::from_str(&text).ok()?;
    let params = value.get("params")?.as_table()?.to_owned();
    // toml 1.x no trae `from_value`: ida y vuelta por texto.
    let params_str = toml::to_string_pretty(&toml::Value::Table(params)).ok()?;
    let cfg: VisualCfg = toml::from_str(&params_str).ok()?;

    let fallback_id = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "preset".to_string());
    let id = value
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or(fallback_id.clone());
    let name = value
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or(fallback_id);

    Some(PresetEntry {
        id,
        name,
        origin,
        cfg,
    })
}

/// Busca una entrada por id en la lista escaneada.
pub fn find<'a>(entries: &'a [PresetEntry], id: &str) -> Option<&'a PresetEntry> {
    entries.iter().find(|e| e.id == id)
}

/// Clave estable del motor, para mostrar en la UI.
pub fn engine_label(cfg: &VisualCfg) -> &'static str {
    match cfg.preset {
        VisualPreset::WavyForm3 => "Onda",
        VisualPreset::WaveRing => "Anillo",
        VisualPreset::Alchemy => "Alquimia",
        VisualPreset::Ambience => "Ambiente",
        VisualPreset::Scope => "Trazo",
        VisualPreset::Niagara => "Niagara",
        VisualPreset::Windmill => "Molino",
        VisualPreset::XMarks => "X Marca",
        VisualPreset::Particles => "Partículas",
        VisualPreset::Corona => "Corona",
        VisualPreset::Spikes => "Espigas",
        VisualPreset::Sphere => "Esfera",
        VisualPreset::Gravity => "Gravedad",
        VisualPreset::Plenoptic => "Plenóptico",
        VisualPreset::Attractor => "Atractor",
    }
}
