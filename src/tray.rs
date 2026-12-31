//! Icono en la bandeja del sistema y atajos globales de teclado.

use std::sync::mpsc::Sender;

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use crate::text;

/// Lo que se pide desde la bandeja o el teclado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Next,
    Previous,
    Show,
    Quit,
    /// Archivos que otra instancia pidió abrir.
    Open(Vec<std::path::PathBuf>),
    /// Pedido que no cambia nada.
    Nothing,
}

pub struct Tray {
    _icon: TrayIcon,
}

impl Tray {
    /// Los eventos llegan a `commands` y despiertan la ventana, que puede estar
    /// escondida.
    pub fn new(ctx: &egui::Context, commands: Sender<Command>) -> Option<Self> {
        let bytes = include_bytes!("../assets/logo/app-icon-256.png");
        let image = image::load_from_memory(bytes).ok()?.resize(32, 32, image::imageops::FilterType::Lanczos3);
        let (width, height) = (image.width(), image.height());
        let icon = Icon::from_rgba(image.to_rgba8().into_raw(), width, height).ok()?;

        let item = |text: &str| MenuItem::new(text, true, None);
        let (show, toggle, previous, next, quit) =
            (item("Mostrar"), item("Reproducir / pausar"), item("Anterior"), item("Siguiente"), item("Salir"));
        let menu = Menu::new();
        menu.append_items(&[
            &show,
            &PredefinedMenuItem::separator(),
            &toggle,
            &previous,
            &next,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .ok()?;
        let ids: [(MenuId, Command); 5] = [
            (show.id().clone(), Command::Show),
            (toggle.id().clone(), Command::Toggle),
            (previous.id().clone(), Command::Previous),
            (next.id().clone(), Command::Next),
            (quit.id().clone(), Command::Quit),
        ];
        let (tx, wake) = (commands.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if let Some((_, command)) = ids.iter().find(|(id, _)| *id == *event.id()) {
                let _ = tx.send(command.clone());
                wake.request_repaint();
            }
        })));
        let wake = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                let _ = commands.send(Command::Show);
                wake.request_repaint();
            }
        }));
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(text::APP_NAME)
            .with_icon(icon)
            .build()
            .inspect_err(|err| log::warn!("Bandeja del sistema: {err}"))
            .ok()?;
        Some(Self { _icon: icon })
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        MenuEvent::set_event_handler(None);
        TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
    }
}

/// Atajos que funcionan con la ventana en segundo plano.
pub struct Hotkeys {
    _manager: GlobalHotKeyManager,
}

impl Hotkeys {
    /// Ctrl+Alt+Espacio, Ctrl+Alt+→ y Ctrl+Alt+←.
    pub fn new(ctx: &egui::Context, commands: Sender<Command>) -> Option<Self> {
        let manager = GlobalHotKeyManager::new()
            .inspect_err(|err| log::warn!("Atajos globales: {err}"))
            .ok()?;
        let keys = [
            (Code::Space, Command::Toggle),
            (Code::ArrowRight, Command::Next),
            (Code::ArrowLeft, Command::Previous),
        ]
        .map(|(code, command)| (HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), code), command));
        for (key, _) in &keys {
            if let Err(err) = manager.register(*key) {
                log::warn!("No se pudo registrar el atajo {key:?}: {err}");
            }
        }
        let wake = ctx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state != HotKeyState::Pressed {
                return;
            }
            if let Some((_, command)) = keys.iter().find(|(key, _)| key.id() == event.id) {
                let _ = commands.send(command.clone());
                wake.request_repaint();
            }
        }));
        Some(Self { _manager: manager })
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        GlobalHotKeyEvent::set_event_handler(None::<fn(GlobalHotKeyEvent)>);
    }
}

#[cfg(not(windows))]
pub use crate::system::set_autostart;

/// Abre la app al iniciar sesión en Windows, directo en la bandeja.
#[cfg(windows)]
pub fn set_autostart(on: bool) -> Result<(), String> {
    use std::ffi::c_void;
    use windows::core::{w, HSTRING};
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    };
    let (key, name) = (w!(r"Software\Microsoft\Windows\CurrentVersion\Run"), w!("RustNRoll"));
    // SAFETY: los punteros apuntan a datos que viven durante la llamada.
    unsafe {
        if on {
            let exe = std::env::current_exe().map_err(|err| err.to_string())?;
            let value = HSTRING::from(format!("\"{}\" --tray", exe.display()));
            let bytes = (value.len() + 1) * 2;
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key,
                name,
                REG_SZ.0,
                Some(value.as_ptr().cast::<c_void>()),
                bytes as u32,
            )
            .ok()
            .map_err(|err| err.to_string())
        } else {
            // Si no estaba, tampoco hay nada que quitar.
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name);
            Ok(())
        }
    }
}
