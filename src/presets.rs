//! Escenas del visor. Son las de Veeet, con los ajustes guardados en su carpeta
//! `%APPDATA%\\veeet\\presets`. Aquí solo se leen.

use std::path::Path;

use veeet::config::Config;
use veeet::viz::preset::{read_preset, Preset, PresetStore};
use veeet::viz::VisualCfg;

#[derive(Clone, Debug)]
pub struct PresetEntry {
    pub id: String,
    pub name: String,
    pub cfg: VisualCfg,
}

impl From<Preset> for PresetEntry {
    fn from(preset: Preset) -> Self {
        Self { id: preset.id, name: preset.name, cfg: preset.params }
    }
}

/// Las de fábrica, las del usuario y las importadas, en el orden de Veeet. La
/// lista la arma Veeet: en su carpeta quedan archivos de escenas retiradas.
pub fn scan(root: &Path) -> Vec<PresetEntry> {
    let store = PresetStore::open(root.to_path_buf(), &mut Config::default());
    store.entries().iter().map(|entry| entry.preset.clone().into()).collect()
}

/// Lee un `.veeet.toml` arrastrado a la ventana.
pub fn parse_file(path: &Path) -> Option<PresetEntry> {
    read_preset(path)
        .inspect_err(|err| log::warn!("Escena {}: {err:#}", path.display()))
        .ok()
        .map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_scenes_stay_out_and_saved_settings_are_kept() {
        let root = std::env::temp_dir().join(format!("rnr-scenes-{}", std::process::id()));
        let builtin = root.join("builtin");
        std::fs::create_dir_all(&builtin).unwrap();
        let write = |key: &str, name: &str| {
            let text = format!(
                "id = \"builtin-{key}\"\nname = \"{name}\"\n[params]\npreset = \"{key}\"\nexposure = 2.5\n"
            );
            std::fs::write(builtin.join(format!("{key}.toml")), text).unwrap();
        };
        write("hurricane", "Huracán");
        write("spiral", "Espiral");
        write("sphere", "Esfera");

        let scenes = scan(&root);
        assert_eq!(scenes.len(), 15);
        assert!(!scenes.iter().any(|s| s.name == "Huracán" || s.name == "Espiral"));
        let sphere = scenes.iter().find(|s| s.name == "Esfera").unwrap();
        assert_eq!(sphere.cfg.exposure, 2.5);
        let _ = std::fs::remove_dir_all(&root);
    }
}
