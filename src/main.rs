#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod engine;
mod eq;
mod library;
mod playlist;
mod presets;
mod queue;
mod smtc;
mod spotify;
mod views;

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
    log::info!("panic hook instalado (tipo: custom si panic hook global está activo)");

    let cfg = config::Config::load();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Rust'n'Roll")
        .with_inner_size([
            cfg.window.width.unwrap_or(1024.0).max(480.0),
            cfg.window.height.unwrap_or(640.0).max(300.0),
        ])
        .with_min_inner_size([480.0, 300.0])
        .with_taskbar(true);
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

    eframe::run_native(
        "Rust'n'Roll",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::RnrApp::new(cc, cfg)))),
    )
}
