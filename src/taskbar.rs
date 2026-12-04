//! Miniatura de la barra de tareas: muestra solo el visor, con controles de
//! reproducción debajo.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{
    DefSubclassProc, ITaskbarList3, SetWindowSubclass, TaskbarList, THBF_ENABLED, THBN_CLICKED,
    THB_FLAGS, THB_ICON, THB_TOOLTIP, THUMBBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIcon, GetSystemMetrics, RegisterWindowMessageW, HICON, SM_CXSMICON, WM_COMMAND,
};

use crate::smtc::SmtcCommand;

const PREVIOUS: u32 = 1;
const TOGGLE: u32 = 2;
const NEXT: u32 = 3;

/// Lo que necesita el procedimiento de la ventana. Vive lo que vive la app.
struct Shared {
    /// Mensaje de Windows: el botón de la barra de tareas ya existe.
    created: u32,
    ready: AtomicBool,
    clicks: mpsc::Sender<u32>,
}

struct Icons {
    previous: HICON,
    play: HICON,
    pause: HICON,
    next: HICON,
}

pub struct Taskbar {
    hwnd: HWND,
    list: ITaskbarList3,
    icons: Icons,
    shared: &'static Shared,
    clicks: mpsc::Receiver<u32>,
    /// Estado que muestran los botones; `None` si aún no se agregan.
    playing: Option<bool>,
    clip: RECT,
}

impl Taskbar {
    /// Llamar desde el hilo de la ventana, antes de que se muestre.
    pub fn new(hwnd: isize, color: [u8; 3]) -> windows::core::Result<Self> {
        let hwnd = HWND(hwnd as _);
        let (tx, clicks) = mpsc::channel();
        // SAFETY: la ventana es de este hilo, y `shared` no se libera nunca.
        unsafe {
            let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
            list.HrInit()?;
            let shared: &'static Shared = Box::leak(Box::new(Shared {
                created: RegisterWindowMessageW(w!("TaskbarButtonCreated")),
                ready: AtomicBool::new(false),
                clicks: tx,
            }));
            SetWindowSubclass(hwnd, Some(on_message), 1, shared as *const Shared as usize).ok()?;
            let icons = Icons {
                previous: icon(color, |x, y| {
                    triangle(x, y, 0.85, 0.25) || ((0.14..0.26).contains(&x) && bar(y))
                })?,
                play: icon(color, |x, y| triangle(x, y, 0.2, 0.9))?,
                pause: icon(color, |x, y| {
                    ((0.2..0.42).contains(&x) || (0.58..0.8).contains(&x)) && bar(y)
                })?,
                next: icon(color, |x, y| {
                    triangle(x, y, 0.15, 0.75) || ((0.74..0.86).contains(&x) && bar(y))
                })?,
            };
            Ok(Self { hwnd, list, icons, shared, clicks, playing: None, clip: RECT::default() })
        }
    }

    /// Botones pulsados desde la última vez.
    pub fn poll(&self) -> Vec<SmtcCommand> {
        self.clicks
            .try_iter()
            .filter_map(|id| match id {
                PREVIOUS => Some(SmtcCommand::Previous),
                TOGGLE => Some(SmtcCommand::Toggle),
                NEXT => Some(SmtcCommand::Next),
                _ => None,
            })
            .collect()
    }

    /// Pone al día los botones y la parte de la ventana que se ve, en píxeles
    /// `[izquierda, arriba, derecha, abajo]`.
    pub fn update(&mut self, playing: bool, [left, top, right, bottom]: [i32; 4]) {
        // Se repite si el Explorador se reinicia.
        if self.shared.ready.swap(false, Ordering::Relaxed) {
            self.playing = None;
            self.clip = RECT::default();
            let buttons = self.buttons(playing);
            // SAFETY: la ventana y los iconos siguen vivos.
            match unsafe { self.list.ThumbBarAddButtons(self.hwnd, &buttons) } {
                Ok(()) => self.playing = Some(playing),
                Err(err) => log::warn!("Botones de la miniatura: {err}"),
            }
        }
        let Some(shown) = self.playing else {
            return;
        };
        if shown != playing {
            self.playing = Some(playing);
            let buttons = self.buttons(playing);
            // SAFETY: igual que arriba.
            if let Err(err) = unsafe { self.list.ThumbBarUpdateButtons(self.hwnd, &buttons) } {
                log::warn!("Botones de la miniatura: {err}");
            }
        }
        let clip = RECT { left, top, right, bottom };
        if clip != self.clip && right > left && bottom > top {
            self.clip = clip;
            // SAFETY: `clip` vive durante la llamada.
            if let Err(err) = unsafe { self.list.SetThumbnailClip(self.hwnd, &clip) } {
                log::warn!("Recorte de la miniatura: {err}");
            }
        }
    }

    fn buttons(&self, playing: bool) -> [THUMBBUTTON; 3] {
        let button = |id, icon, label: &str| {
            let mut tip = [0u16; 260];
            for (to, from) in tip.iter_mut().zip(label.encode_utf16()) {
                *to = from;
            }
            THUMBBUTTON {
                dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
                iId: id,
                iBitmap: 0,
                hIcon: icon,
                szTip: tip,
                dwFlags: THBF_ENABLED,
            }
        };
        let (icon, label) =
            if playing { (self.icons.pause, "Pausar") } else { (self.icons.play, "Reproducir") };
        [
            button(PREVIOUS, self.icons.previous, "Anterior"),
            button(TOGGLE, icon, label),
            button(NEXT, self.icons.next, "Siguiente"),
        ]
    }
}

unsafe extern "system" fn on_message(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` es el `Shared` que se filtró en `new`.
    let shared = unsafe { &*(data as *const Shared) };
    if message == shared.created {
        shared.ready.store(true, Ordering::Relaxed);
    } else if message == WM_COMMAND && (wparam.0 >> 16) as u32 & 0xFFFF == THBN_CLICKED {
        let _ = shared.clicks.send(wparam.0 as u32 & 0xFFFF);
        return LRESULT(0);
    }
    // SAFETY: se llama dentro del procedimiento de la ventana.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Triángulo con la base en `base` y la punta en `tip`, en fracciones del icono.
fn triangle(x: f32, y: f32, base: f32, tip: f32) -> bool {
    let t = (x - tip) / (base - tip);
    (0.0..=1.0).contains(&t) && (y - 0.5).abs() <= 0.38 * t
}

fn bar(y: f32) -> bool {
    (0.12..0.88).contains(&y)
}

/// Icono de un color; `inside` dice qué puntos se pintan.
fn icon(color: [u8; 3], inside: impl Fn(f32, f32) -> bool) -> windows::core::Result<HICON> {
    const SAMPLES: i32 = 4;
    // SAFETY: consulta sin efectos.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let at = |p: i32, sample: i32| {
                (p as f32 + (sample as f32 + 0.5) / SAMPLES as f32) / size as f32
            };
            let hits = (0..SAMPLES * SAMPLES)
                .filter(|i| inside(at(x, i % SAMPLES), at(y, i / SAMPLES)))
                .count() as i32;
            let alpha = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
            pixels.extend([color[2], color[1], color[0], alpha]);
        }
    }
    // Con 32 bits manda el canal alfa; la máscara solo debe existir.
    let mask = vec![0u8; (((size + 15) / 16) * 2 * size) as usize];
    // SAFETY: los dos búferes tienen el tamaño que corresponde a `size`.
    unsafe { CreateIcon(None, size, size, 1, 32, mask.as_ptr(), pixels.as_ptr()) }
}
