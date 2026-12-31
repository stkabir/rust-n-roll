//! Lo que cambia de un sistema a otro y no cabe en un módulo propio: nombres
//! en los textos, abrir carpetas y el inicio de sesión en Mac y Linux.

use std::ffi::OsStr;

/// Nombre del sistema, para los textos.
pub const NAME: &str = if cfg!(windows) {
    "Windows"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "Linux"
};

/// Botón que abre una carpeta.
pub const OPEN_FOLDER: &str =
    if cfg!(windows) { "Abrir en el Explorador" } else { "Abrir la carpeta" };

/// Abre una carpeta con el programa que use el sistema.
#[cfg(windows)]
pub fn open(folder: impl AsRef<OsStr>) -> std::io::Result<()> {
    std::process::Command::new("explorer").arg(folder).spawn().map(drop)
}

#[cfg(not(windows))]
pub fn open(folder: impl AsRef<OsStr>) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let mut child = std::process::Command::new(opener).arg(folder).spawn()?;
    // Se espera aparte: sin eso quedaría un proceso zombi hasta cerrar la app.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Wayland no deja que una app esconda su ventana: solo minimizarla.
pub fn can_hide_window() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_none_or(|d| d.is_empty())
}

/// Abre la app al iniciar sesión, directo en la bandeja.
#[cfg(not(windows))]
pub fn set_autostart(on: bool) -> Result<(), String> {
    let path = autostart_file().ok_or("no se encontró tu carpeta de usuario")?;
    if !on {
        return match std::fs::remove_file(&path) {
            // Si no estaba, tampoco hay nada que quitar.
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
            _ => Ok(()),
        };
    }
    let exe = installed_exe()?;
    let text = if cfg!(target_os = "macos") { launch_agent(&exe) } else { desktop_entry(&exe) };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    crate::config::write_file(&path, text.as_bytes()).map_err(|err| err.to_string())
}

#[cfg(target_os = "macos")]
fn autostart_file() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
    Some(std::path::Path::new(&home).join(format!("Library/LaunchAgents/{AGENT}.plist")))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn autostart_file() -> Option<std::path::PathBuf> {
    // La misma carpeta base que usa la configuración.
    let base = crate::config::data_dir();
    base.is_absolute().then(|| base.join("autostart/rust-n-roll.desktop"))
}

/// Ruta que seguirá existiendo en el próximo inicio de sesión.
#[cfg(not(windows))]
fn installed_exe() -> Result<String, String> {
    // El AppImage se monta en una carpeta distinta cada vez: vale su archivo.
    let exe = match std::env::var_os("APPIMAGE").filter(|path| !path.is_empty()) {
        Some(file) if cfg!(target_os = "linux") => file.into(),
        _ => std::env::current_exe().map_err(|err| err.to_string())?,
    };
    let exe = exe.to_string_lossy().into_owned();
    if cfg!(target_os = "macos")
        && (exe.starts_with("/Volumes/") || exe.contains("/AppTranslocation/"))
    {
        return Err("primero mueve la app a Aplicaciones".into());
    }
    Ok(exe)
}

/// Identificador de la app en macOS.
#[cfg(any(test, not(windows)))]
const AGENT: &str = "com.staytruemx.rust-n-roll";

#[cfg(any(test, not(windows)))]
fn launch_agent(exe: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{AGENT}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
		<string>--tray</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
</dict>
</plist>
"#
    )
}

#[cfg(any(test, not(windows)))]
fn desktop_entry(exe: &str) -> String {
    // Dentro de comillas se escapan estos cuatro; la barra, otra vez por ser un
    // valor de texto. `%` es una variable del formato.
    let mut quoted = String::new();
    for c in exe.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec=\"{quoted}\" --tray\nIcon=rust-n-roll\nTerminal=false\n",
        crate::text::APP_NAME
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_files_escape_the_path() {
        let agent = launch_agent("/Applications/Rock & Roll.app/Contents/MacOS/rust-n-roll");
        assert!(agent.contains("<string>/Applications/Rock &amp; Roll.app/Contents/MacOS/rust-n-roll</string>"));
        assert!(agent.contains("<string>--tray</string>"));

        let entry = desktop_entry("/home/ana/Mis apps/100% $x.AppImage");
        assert!(entry.contains("Exec=\"/home/ana/Mis apps/100%% \\\\$x.AppImage\" --tray\n"), "{entry}");
        assert!(entry.starts_with("[Desktop Entry]\n"));
    }
}
