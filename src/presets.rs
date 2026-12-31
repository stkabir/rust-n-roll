//! Escenas del visor. Son las de Veeet, con los ajustes guardados en su carpeta
//! `%APPDATA%\\veeet\\presets`. Aquí solo se leen.

use std::path::Path;

use veeet::viz::preset::{list, read_preset, Preset};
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
    list(root).into_iter().map(|entry| entry.preset.into()).collect()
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
    use veeet::viz::{SceneGroup, VisualPreset};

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
        write("sphere_bubble", "Esfera");

        let scenes = scan(&root);
        assert_eq!(scenes.len(), VisualPreset::all().len());
        let retired = ["builtin-hurricane", "builtin-spiral"];
        assert!(!scenes.iter().any(|s| retired.contains(&s.id.as_str())));
        let sphere = scenes.iter().find(|s| s.name == "Burbuja").unwrap();
        assert_eq!(sphere.cfg.exposure, 2.5);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn exported_scenes_keep_the_group_of_their_engine() {
        let file = std::env::temp_dir().join(format!("rnr-group-{}.veeet.toml", std::process::id()));
        let shared = Preset {
            id: "mi-galaxia".into(),
            name: "Mi galaxia".into(),
            params: VisualCfg::defaults_for(VisualPreset::Galaxy),
            ..Preset::default()
        };
        // El mismo texto que escribe «Exportar…» en Veeet.
        std::fs::write(&file, veeet::viz::preset::preset_to_string(&shared).unwrap()).unwrap();
        let scene = parse_file(&file).unwrap();
        assert_eq!(scene.cfg.preset.group(), SceneGroup::Sky);
        let _ = std::fs::remove_file(&file);
    }
}
