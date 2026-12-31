#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Las funciones de dibujo reciben rectángulos, paletas y estados sueltos:
// agruparlos en structs solo para clippy no las haría más claras.
#![allow(clippy::too_many_arguments)]

mod app;
mod art;
mod avatar;
mod config;
mod engine;
mod eq;
#[cfg(target_os = "macos")]
mod finder;
mod instance;
mod library;
mod lyrics;
mod online;
mod playlist;
mod presets;
mod queue;
mod scene_shuffle;
mod smtc;
mod song;
mod spotify;
mod system;
mod tags;
mod text;
#[cfg(windows)]
mod taskbar;
mod themes;
mod tray;
mod ui;
mod update;
mod watch;

use eframe::egui;

fn main() -> eframe::Result {
    // La awareness de DPI la maneja eframe/winit por nosotros.
    // rspotify escribe tokens y códigos de acceso en el log: callarlo siempre,
    // aunque RUST_LOG pida más detalle.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .filter_module("rspotify", log::LevelFilter::Warn)
        .filter_module("rspotify_http", log::LevelFilter::Warn)
        .filter_module("ureq", log::LevelFilter::Info)
        .init();
    // Que ningún panic muera en silencio: al log, a `crash.log` (en la versión
    // instalada no hay consola) y, si cierra la app, en un aviso.
    std::panic::set_hook(Box::new(|info| {
        log::error!("PANIC: {info}");
        let path = crash_log(&info.to_string());
        if std::thread::current().name() == Some("main") {
            crash_dialog(&info.to_string(), path.as_deref());
        }
    }));

    let args = instance::Args::parse();
    let primary = match instance::claim(&args) {
        instance::Claim::Primary(primary) => primary,
        instance::Claim::Forwarded => return Ok(()),
    };

    update::cleanup();
    // Antes de abrir: el archivo con el que se abrió la app llega muy pronto.
    #[cfg(target_os = "macos")]
    finder::install();
    let cfg = config::Config::load();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(text::APP_NAME)
        .with_inner_size([
            cfg.window.width.unwrap_or(1280.0).max(480.0),
            cfg.window.height.unwrap_or(760.0).max(480.0),
        ])
        .with_min_inner_size([480.0, 480.0])
        // Como se cerró; el tamaño guardado es el de la ventana sin maximizar.
        .with_maximized(cfg.window.maximized)
        .with_decorations(false)
        // Al abrir con Windows (`--tray`) la ventana empieza escondida.
        .with_visible(!(cfg.tray && args.tray))
        .with_taskbar(true);
    match eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo/app-icon-256.png")) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(err) => log::warn!("Icono de la ventana: {err}"),
    }
    // El nombre del `.desktop`: así el escritorio reconoce la ventana.
    #[cfg(target_os = "linux")]
    {
        viewport = viewport.with_app_id("rust-n-roll");
    }
    if let (Some(x), Some(y)) = (cfg.window.x, cfg.window.y) {
        viewport = viewport.with_position([x, y]);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            surface: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
            ..Default::default()
        },
        ..Default::default()
    };

    let result = eframe::run_native(
        text::APP_NAME,
        native_options,
        Box::new(move |cc| Ok(Box::new(app::RnrApp::new(cc, cfg, primary, args.files)))),
    );
    // Ya cerrada, para que la nueva no choque con los puertos de esta.
    update::relaunch();
    result
}

/// Agrega el panic a `crash.log`, con la pila. Devuelve dónde quedó.
fn crash_log(message: &str) -> Option<std::path::PathBuf> {
    use std::io::Write;
    let path = config::Config::dir().join("crash.log");
    std::fs::create_dir_all(config::Config::dir()).ok()?;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok()?;
    let thread = std::thread::current();
    let backtrace = std::backtrace::Backtrace::force_capture();
    writeln!(
        file,
        "[{}] v{} hilo {:?}: {message}\n{backtrace}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        env!("CARGO_PKG_VERSION"),
        thread.name().unwrap_or("?"),
    )
    .ok()?;
    Some(path)
}

/// Avisa que la app se cerró por un error, y dónde está el detalle.
fn crash_dialog(message: &str, log: Option<&std::path::Path>) {
    let detail = match log {
        Some(path) => format!("El detalle quedó en:\n{}", path.display()),
        None => "No se pudo guardar el detalle.".to_owned(),
    };
    let text = format!("Rust'n'Roll se cerró por un error inesperado.\n\n{message}\n\n{detail}");
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        use windows::core::HSTRING;
        // SAFETY: cuadro modal sin ventana dueña; las cadenas viven hasta que vuelve.
        unsafe {
            MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(text::APP_NAME), MB_OK | MB_ICONERROR);
        }
    }
    #[cfg(not(windows))]
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(text::APP_NAME)
        .set_description(text)
        .show();
}
