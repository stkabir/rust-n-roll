#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod art;
mod avatar;
mod config;
mod engine;
mod eq;
mod library;
mod lyrics;
mod playlist;
mod presets;
mod queue;
mod scene_shuffle;
mod smtc;
mod song;
mod spotify;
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
    // Que ningún panic muera en silencio: todo al log.
    std::panic::set_hook(Box::new(|info| {
        log::error!("PANIC: {info}");
    }));

    update::cleanup();
    let cfg = config::Config::load();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Rust'n'Roll")
        .with_inner_size([
            cfg.window.width.unwrap_or(1280.0).max(480.0),
            cfg.window.height.unwrap_or(760.0).max(480.0),
        ])
        .with_min_inner_size([480.0, 480.0])
        // Siempre abre maximizada; el tamaño guardado es para restaurar.
        .with_maximized(true)
        .with_decorations(false)
        // Al abrir con Windows (`--tray`) la ventana empieza escondida.
        .with_visible(!(cfg.tray && std::env::args().any(|arg| arg == "--tray")))
        .with_taskbar(true);
    match eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo/app-icon-256.png")) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(err) => log::warn!("Icono de la ventana: {err}"),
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
        "Rust'n'Roll",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::RnrApp::new(cc, cfg)))),
    );
    // Ya cerrada, para que la nueva no choque con los puertos de esta.
    update::relaunch();
    result
}
