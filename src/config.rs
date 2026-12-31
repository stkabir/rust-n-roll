//! Configuración persistente de Rust'n'Roll: `rust-n-roll/config.toml` dentro de
//! [`data_dir`] (`%APPDATA%` en Windows).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::song::Sort;
use crate::themes::{Colors, Theme};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowCfg {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    /// Estaba maximizada al cerrar. La primera vez abre así.
    pub maximized: bool,
}

impl Default for WindowCfg {
    fn default() -> Self {
        Self { width: None, height: None, x: None, y: None, maximized: true }
    }
}

/// Carpeta de presets por defecto: la compartida con Veeet si existe.
pub fn presets_root_opt(override_root: Option<&String>) -> PathBuf {
    if let Some(root) = override_root {
        let path = PathBuf::from(root);
        if path.is_dir() {
            return path;
        }
    }
    data_dir().join("veeet").join("presets")
}

/// `%APPDATA%`, o el perfil del usuario, o la carpeta temporal si no hay
/// ninguno: nunca falla, aunque el entorno venga vacío. En Mac y Linux, la
/// misma carpeta base que usa Veeet.
pub fn data_dir() -> PathBuf {
    if !cfg!(windows) {
        let base = veeet::viz::preset::data_dir().parent().map(Path::to_path_buf);
        return base.filter(|base| base.is_absolute()).unwrap_or_else(std::env::temp_dir);
    }
    std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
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
    /// Id del preset activo (`veeet::preset`); `None` = fábrica.
    pub preset: Option<String>,
    /// Carpeta de presets compartida con Veeet; `None` = `%APPDATA%\veeet\presets`.
    pub presets_root: Option<String>,
    /// Client ID de la app de Spotify del usuario (Developer Dashboard).
    pub spotify_client_id: Option<String>,
    /// Canción actual dentro de la última cola.
    pub session_index: usize,
    pub hide_sidebar: bool,
    pub eq: EqCfg,
    pub window: WindowCfg,
    /// Tope en MB de la caché de audio de Spotify; 0 = sin caché.
    pub spotify_cache_mb: u32,
    /// Calidad de Spotify en kbps: 96, 160 o 320.
    pub spotify_kbps: u16,
    /// Normalizar el volumen de las canciones de Spotify.
    pub spotify_normalize: bool,
    /// Modo sin conexión: solo música de este equipo.
    pub offline: bool,
    /// Cerrar la ventana la deja en la bandeja del sistema.
    pub tray: bool,
    /// Ctrl+Alt+Espacio, →, ← funcionan con la ventana en segundo plano.
    pub global_hotkeys: bool,
    /// El archivo estaba dañado y se empezó con los valores de fábrica.
    #[serde(skip)]
    pub damaged: bool,
    /// Preferencias de la interfaz, al mismo nivel en el archivo.
    #[serde(flatten)]
    pub prefs: UiPrefs,
}

/// Preferencias que la app usa tal cual: se guardan sin copiarlas una por una.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    /// Salida de audio elegida, por nombre; `None` = la predeterminada.
    pub output_device: Option<String>,
    /// Última carpeta usada en el diálogo de archivos.
    pub last_dir: Option<String>,
    /// Carpetas indexadas por la biblioteca.
    pub music_folders: Vec<String>,
    /// Listas fijadas, por su identidad.
    pub pins: Vec<String>,
    /// La columna izquierda está reducida a iconos.
    pub mini_sidebar: bool,
    /// El título de la canción no se quita del visor.
    pub keep_title: bool,
    /// El visor cambia de escena solo.
    pub scene_shuffle: crate::scene_shuffle::SceneShuffleCfg,
    /// Dónde está Veeet, para abrirlo desde el menú de escenas.
    pub veeet_exe: Option<String>,
    /// La biblioteca de la columna izquierda se ve en cuadrícula.
    pub grid_library: bool,
    /// Las canciones de la página se ven en cuadrícula.
    pub grid_songs: bool,
    /// En el karaoke, el visor ocupa todo el fondo.
    pub karaoke_scene: bool,
    /// Ancho de las columnas izquierda y derecha.
    pub columns: [f32; 2],
    /// La interfaz se mueve con la música.
    pub animate: bool,
    #[serde(rename = "palette")]
    pub colors: Colors,
    /// Orden de las canciones en las listas.
    pub sort: Sort,
    /// Segundos que se mezclan dos archivos seguidos; 0 = sin mezcla.
    pub crossfade: f32,
    /// Se abre al iniciar sesión en Windows, en la bandeja.
    pub autostart: bool,
    /// Temas guardados por el usuario.
    pub themes: Vec<Theme>,
    /// Qué tema va en el modo claro y cuál en el oscuro.
    pub appearance: crate::themes::Appearance,
    /// Carátula de la canción actual en la cola.
    pub cover_queue: bool,
    /// Forma de la carátula junto al título en el visor.
    pub scene_cover: CoverStyle,
    /// Forma de la carátula de la canción que suena en la cola.
    pub queue_cover: CoverStyle,
    /// Tamaño de la carátula de la barra de cristal.
    pub glass_cover: CoverSize,
    /// Con el visor ampliado, la carátula queda siempre en su esquina.
    pub cover_always: bool,
    /// Estilo de la barra de reproducción.
    pub bar_style: BarStyle,
    /// Opacidad del fondo de la barra de cristal, de 0 (transparente) a 100.
    pub glass_opacity: u8,
    /// Pestañas de la biblioteca que no se muestran, por su clave.
    pub hidden_tabs: Vec<String>,
    /// Botones de la barra de reproducción, en orden y por su clave.
    pub bar_tools: Vec<String>,
    /// Botones sobre el visor, en orden y por su clave.
    pub scene_tools: Vec<String>,
}

/// Forma de la carátula sobre el visor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoverStyle {
    None,
    #[default]
    Square,
    Cd,
    Vinyl,
    Cassette,
    /// Caja de CD, con la portada detrás de la tapa.
    CdCase,
}

/// Tamaño de la carátula que sobresale de la barra de cristal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoverSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Estilo de la barra de reproducción.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BarStyle {
    /// A todo lo ancho, con fondo propio.
    Clasic,
    /// Los botones sobre la columna central, con fondo tan opaco como se elija
    /// (transparente de fábrica).
    #[default]
    Glass,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            volume: 0.8,
            preset: None,
            presets_root: None,
            spotify_client_id: None,
            session_index: 0,
            hide_sidebar: false,
            eq: EqCfg::default(),
            window: WindowCfg::default(),
            spotify_cache_mb: 2048,
            spotify_kbps: 320,
            spotify_normalize: false,
            offline: false,
            tray: false,
            global_hotkeys: false,
            damaged: false,
            prefs: UiPrefs::default(),
        }
    }
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            output_device: None,
            last_dir: None,
            music_folders: Vec::new(),
            pins: Vec::new(),
            mini_sidebar: false,
            keep_title: false,
            scene_shuffle: Default::default(),
            veeet_exe: None,
            grid_library: false,
            grid_songs: false,
            karaoke_scene: true,
            columns: [250.0, 310.0],
            animate: true,
            colors: Colors::default(),
            sort: Sort::default(),
            crossfade: 0.0,
            autostart: false,
            themes: Vec::new(),
            appearance: Default::default(),
            cover_queue: false,
            scene_cover: CoverStyle::default(),
            queue_cover: CoverStyle::default(),
            glass_cover: CoverSize::default(),
            cover_always: true,
            bar_style: BarStyle::default(),
            glass_opacity: 0,
            hidden_tabs: Vec::new(),
            bar_tools: ["like", "sidebar", "lyrics", "queue", "devices", "volume"].map(String::from).to_vec(),
            scene_tools: ["scenes", "karaoke", "expand", "fullscreen"].map(String::from).to_vec(),
        }
    }
}

impl Config {
    pub fn dir() -> PathBuf {
        data_dir().join("rust-n-roll")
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
        Self::load_from(&Self::path())
    }

    fn load_from(path: &Path) -> Self {
        let result = fs::read_to_string(path)
            .map_err(anyhow::Error::from)
            .and_then(|text| Ok(toml::from_str::<Config>(&text)?));
        match result {
            Ok(config) => config,
            Err(_) if !path.exists() => Config::default(),
            Err(err) => {
                log::warn!("config.toml inválido ({err:#}); usando valores por defecto");
                // El próximo guardado lo reemplaza: conservar una copia.
                if let Err(err) = fs::copy(path, path.with_extension("bak.toml")) {
                    log::warn!("No se pudo copiar la config dañada: {err}");
                }
                Config { damaged: true, ..Config::default() }
            }
        }
    }

    /// Guarda ya, en este hilo. Para el cierre de la app.
    pub fn save(&self) {
        self.write_numbered(SAVES.fetch_add(1, Ordering::Relaxed) + 1);
    }

    /// Guarda en un hilo aparte, para no frenar la interfaz con el disco.
    pub fn save_in_background(self) {
        let number = SAVES.fetch_add(1, Ordering::Relaxed) + 1;
        let spawned = std::thread::Builder::new()
            .name("rnr-config".into())
            .spawn(move || self.write_numbered(number));
        if let Err(err) = spawned {
            log::warn!("No se pudo guardar la config: {err}");
        }
    }

    /// Escribe salvo que ya se haya escrito una versión más nueva.
    fn write_numbered(&self, number: u64) {
        let mut last = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);
        if number <= *last {
            return;
        }
        self.write();
        *last = number;
    }

    fn write(&self) {
        let dir = Self::dir();
        if let Err(err) = fs::create_dir_all(&dir) {
            log::warn!("No se pudo crear {}: {err}", dir.display());
            return;
        }
        match toml::to_string_pretty(self) {
            Ok(text) => {
                if let Err(err) = write_file(&Self::path(), text.as_bytes()) {
                    log::warn!("No se pudo guardar la config: {err}");
                }
            }
            Err(err) => log::warn!("No se pudo serializar la config: {err}"),
        }
    }
}

/// Número del último guardado pedido.
static SAVES: AtomicU64 = AtomicU64::new(0);
/// Número del último guardado escrito; el candado ordena las escrituras.
static WRITTEN: Mutex<u64> = Mutex::new(0);

/// Escribe un archivo completo o deja el anterior intacto.
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    let mut file = File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_file_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("rnr-config-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        assert!(!Config::load_from(&path).damaged);
        write_file(&path, b"volume = ").unwrap();
        assert!(Config::load_from(&path).damaged);
        assert_eq!(fs::read(dir.join("config.bak.toml")).unwrap(), b"volume = ");
        write_file(&path, b"volume = 0.5").unwrap();
        assert_eq!(Config::load_from(&path).volume, 0.5);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn older_colors_give_way_to_the_factory_theme() {
        let text = "volume = 0.5\n[palette]\nbackground = \"#949ebb\"\ntext = \"#ffffff\"";
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.volume, 0.5);
        assert_eq!(config.prefs.colors, Colors::default());
    }

    #[test]
    fn prefs_keep_their_old_place_in_the_file() {
        let text = "volume = 0.5
karaoke_scene = false
columns = [200.0, 300.0]
[eq]
enabled = true
gains = []";
        let config: Config = toml::from_str(text).unwrap();
        assert!(!config.prefs.karaoke_scene);
        assert_eq!(config.prefs.columns, [200.0, 300.0]);
        assert!(config.eq.enabled);
        let written = toml::to_string_pretty(&config).unwrap();
        assert!(written.contains("karaoke_scene = false"), "{written}");
        assert!(!written.contains("[prefs]"), "{written}");
    }

    #[test]
    fn colors_survive_a_restart() {
        let colors = Colors { columns: [1, 2, 3], ..Default::default() };
        let themes = vec![Theme { name: "Mío".into(), colors }];
        let pins = vec!["liked".into()];
        let prefs = UiPrefs { colors, themes: themes.clone(), pins, ..Default::default() };
        let config = Config { prefs, ..Default::default() };
        let text = toml::to_string_pretty(&config).unwrap();
        assert!(text.contains("#010203"));
        let read: Config = toml::from_str(&text).unwrap();
        assert_eq!((read.prefs.colors, read.prefs.themes), (colors, themes));
    }
}
