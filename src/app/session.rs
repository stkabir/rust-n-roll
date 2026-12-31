//! Escenas de Veeet, sesión y configuración guardada.

use super::*;

impl RnrApp {
    // ——— Escenas y configuración ——————————————————————————————————

    pub(crate) fn apply_preset(&mut self, entry: PresetEntry) {
        self.visual = entry.cfg;
        self.active_preset_id = Some(entry.id);
        // Elegida a mano: se queda esa, sin aleatorio.
        self.prefs.scene_shuffle.enabled = false;
        self.scene_shuffle.restart();
        self.save_config();
    }

    /// La escena que se ve; sin elección guardada, la primera.
    pub(crate) fn active_scene_id(&self) -> Option<String> {
        self.active_preset_id.clone().or_else(|| self.presets.first().map(|e| e.id.clone()))
    }

    /// Enciende o apaga las escenas aleatorias.
    pub(crate) fn set_scene_shuffle(&mut self, on: bool) {
        self.prefs.scene_shuffle.enabled = on;
        self.scene_shuffle.restart();
        self.save_config();
    }

    /// Pasa ya a otra escena del aleatorio, con su fundido.
    pub(crate) fn next_scene(&mut self) {
        self.scene_shuffle.skip();
    }

    /// Pone otra de las escenas que entran en el aleatorio. No guarda la
    /// config: cambia seguido y la elegida a mano es la que se recuerda.
    pub(super) fn shuffle_scene(&mut self) {
        let current = self.active_scene_id().unwrap_or_default();
        let ids: Vec<&str> = self.presets.iter().map(|e| e.id.as_str()).collect();
        let candidates = self.prefs.scene_shuffle.candidates(&ids);
        let Some(id) = self.scene_shuffle.pick(&candidates, &current).map(str::to_owned) else {
            return;
        };
        if let Some(entry) = self.presets.iter().find(|e| e.id == id) {
            self.visual = entry.cfg.clone();
            self.active_preset_id = Some(id);
        }
    }

    /// Carpeta de escenas en uso.
    pub(crate) fn presets_root(&self) -> std::path::PathBuf {
        crate::config::presets_root_opt(self.presets_root_cfg.as_ref())
    }

    /// Vuelve a leer la carpeta compartida con Veeet.
    pub(crate) fn rescan_presets(&mut self) {
        self.presets = presets::scan(&self.presets_root());
        // La escena que se ve también pudo cambiar.
        if let Some(id) = &self.active_preset_id
            && let Some(entry) = self.presets.iter().find(|entry| entry.id == *id)
        {
            self.visual = entry.cfg.clone();
        }
    }

    /// Abre Veeet en la escena que se ve, para editarla ahí.
    pub(crate) fn open_in_veeet(&mut self) {
        let Some(exe) = self.find_veeet() else {
            self.notify("Descarga Veeet en veeet.staytruemx.com para editar escenas.".into());
            return;
        };
        let mut command = std::process::Command::new(&exe);
        if let Some(id) = self.active_scene_id() {
            command.env("VEEET_PRESET", id);
        }
        if let Err(err) = command.spawn() {
            self.notify(format!("No se pudo abrir Veeet: {err}"));
            // Quizá se movió: la próxima vez se vuelve a buscar.
            self.prefs.veeet_exe = None;
            self.save_config();
        }
    }

    /// El ejecutable de Veeet: el recordado, uno junto a esta app o en el
    /// PATH, o el que elija el usuario.
    pub(super) fn find_veeet(&mut self) -> Option<PathBuf> {
        if let Some(path) = self.prefs.veeet_exe.as_ref().map(PathBuf::from)
            && path.is_file()
        {
            return Some(path);
        }
        let names: &[&str] = if cfg!(windows) {
            &["Veeet-x64.exe", "veeet.exe"]
        } else if cfg!(target_os = "macos") {
            &["Veeet.app"]
        } else {
            &["veeet", "Veeet-linux.AppImage"]
        };
        // En Mac las apps no están en el PATH sino en estas carpetas.
        let applications = cfg!(target_os = "macos")
            .then(|| {
                let home = std::env::var_os("HOME").map(|home| Path::new(&home).join("Applications"));
                std::iter::once(PathBuf::from("/Applications")).chain(home)
            })
            .into_iter()
            .flatten();
        let here = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
        let path_dirs = std::env::var_os("PATH")
            .map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
            .unwrap_or_default();
        let found = here
            .into_iter()
            .chain(applications)
            .chain(path_dirs)
            .flat_map(|dir| names.iter().map(move |name| veeet_binary(dir.join(name))))
            .find(|path| path.is_file())
            .or_else(|| {
                let dialog = rfd::FileDialog::new().set_title("¿Dónde está Veeet?");
                let dialog = if cfg!(windows) {
                    dialog.add_filter("Veeet", &["exe"])
                } else if cfg!(target_os = "macos") {
                    dialog.set_directory("/Applications").add_filter("Veeet", &["app"])
                } else {
                    dialog
                };
                dialog.pick_file().map(veeet_binary)
            })?;
        self.prefs.veeet_exe = Some(found.to_string_lossy().into_owned());
        self.save_config();
        Some(found)
    }

    /// Lee las escenas de otra carpeta, o de la de Veeet con `None`.
    pub(crate) fn set_presets_root(&mut self, root: Option<String>) {
        self.presets_root_cfg = root;
        self.rescan_presets();
        self.save_config();
    }

    /// Abre la carpeta de escenas, creándola si no existe.
    pub(crate) fn open_presets_root(&mut self) {
        let root = self.presets_root();
        let opened = std::fs::create_dir_all(&root).and_then(|()| crate::system::open(&root));
        if let Err(err) = opened {
            self.notify(format!("No se pudo abrir {}: {err}", root.display()));
        }
    }

    /// Recuerda la cola y la canción actual para la próxima vez.
    pub(super) fn save_session(&self) {
        if let Err(err) = playlist::save(&session_path(), self.queue.items()) {
            log::warn!("No se pudo guardar la sesión: {err}");
        }
        self.save_config();
    }

    /// Pide guardar la config. Se escribe en segundo plano poco después, así
    /// varios cambios seguidos (un deslizador, varios clics) son una escritura.
    pub(crate) fn save_config(&self) {
        if self.save_due.get().is_none() {
            self.save_due.set(Some(Instant::now() + SAVE_DELAY));
        }
    }

    /// Escribe la config pedida si ya toca.
    pub(super) fn flush_config(&self) {
        if self.save_due.get().is_some_and(|due| Instant::now() >= due) {
            self.save_due.set(None);
            self.current_config().save_in_background();
        }
    }

    /// Escribe la config ahora, en este hilo. Para el cierre.
    pub(super) fn save_config_now(&self) {
        self.save_due.set(None);
        self.current_config().save();
    }

    pub(super) fn current_config(&self) -> Config {
        let eq = self.engine.as_ref().map(|engine| {
            let eq = engine.eq();
            crate::config::EqCfg {
                enabled: eq.enabled.load(Ordering::Relaxed),
                gains: eq.gains().to_vec(),
            }
        });
        Config {
            volume: self.volume,
            prefs: self.prefs.clone(),
            spotify_cache_mb: self.spotify.options.cache_mb,
            spotify_kbps: self.spotify.options.kbps,
            spotify_normalize: self.spotify.options.normalize,
            offline: self.spotify.is_offline(),
            tray: self.tray.is_some(),
            global_hotkeys: self.hotkeys.is_some(),
            damaged: false,
            hide_sidebar: !(self.sidebar_open || self.columns_before.0),
            preset: self.active_preset_id.clone(),
            presets_root: self.presets_root_cfg.clone(),
            spotify_client_id: self.spotify.client_id.clone(),
            session_index: self.queue.index().unwrap_or(0),
            eq: eq.unwrap_or_default(),
            window: crate::config::WindowCfg {
                width: Some(self.window_size[0]),
                height: Some(self.window_size[1]),
                x: self.window_pos.map(|p| p[0]),
                y: self.window_pos.map(|p| p[1]),
                maximized: self.window_maximized,
            },
        }
    }
}

/// El ejecutable de una `.app` de Mac, o la misma ruta si es un archivo.
fn veeet_binary(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|ext| ext == "app") {
        path.join("Contents/MacOS/veeet")
    } else {
        path
    }
}
