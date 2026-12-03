//! Interfaz: el visor siempre a la vista, un panel con la música a su lado y
//! la barra de reproducción abajo. Cada archivo aporta un `impl RnrApp`.

mod library;
mod side;
mod songs;
mod sources;
pub mod theme;
mod transport;
pub mod widgets;

use std::time::Duration;

use eframe::egui::{
    self, emath::easing, vec2, Align, Color32, Frame, Id, Layout, Margin, Rect, Sense, Ui,
    UiBuilder,
};

use eframe::{egui_wgpu, wgpu};
use veeet::viz::render::WaveRenderer;

use crate::app::{Panel, RnrApp};
use theme::{body, display, Palette};
use widgets::text_in;

/// Por debajo de este ancho el panel va debajo del visor.
const COMPACT: f32 = 760.0;
const BAR_HEIGHT: f32 = 104.0;

impl RnrApp {
    pub(crate) fn draw(&mut self, ui: &mut Ui) {
        let p = Palette::new(self.theme, self.visual.preset);
        let full = ui.max_rect();
        let compact = full.width() < COMPACT;

        // A pantalla completa los controles se ocultan tras 2.5 s sin uso.
        if self.fullscreen && self.last_input.elapsed() > Duration::from_millis(2500) {
            self.draw_scene(ui, full, full);
            return;
        }

        let (content, bar) = full.split_top_bottom_at_y(full.bottom() - BAR_HEIGHT);
        let open = ui.ctx().animate_bool_with_time_and_easing(
            Id::unique("panel-open"),
            self.panel_open,
            0.2,
            easing::cubic_out,
        );
        // El panel empuja al visor en vez de taparlo.
        let (panel, free) = if compact {
            let height = (content.height() * 0.6).round();
            let edge = content.bottom() - height * open;
            let panel = Rect::from_min_size(
                egui::pos2(content.left(), edge),
                vec2(content.width(), height),
            );
            (panel, content.with_max_y(edge))
        } else {
            let width = (content.width() * 0.42).clamp(340.0, 480.0).round();
            let edge = content.left() + width * open;
            let panel = Rect::from_min_size(
                egui::pos2(edge - width, content.top()),
                vec2(width, content.height()),
            );
            (panel, content.with_min_x(edge))
        };

        let scene = if self.fullscreen { full } else { free };
        self.draw_scene(ui, scene, free);
        if open > 0.0 {
            let visible = panel.intersect(content);
            region(ui, panel, visible, p.surface, vec2(16.0, 14.0), |ui| self.draw_panel(ui, &p));
        }
        region(ui, bar, bar, p.rail, vec2(16.0, 8.0), |ui| self.draw_transport(ui, compact, &p));
        self.draw_notice(ui, free, &p);
    }

    fn draw_panel(&mut self, ui: &mut Ui, p: &Palette) {
        match self.panel {
            Panel::Library => self.draw_library(ui, p),
            Panel::Queue => self.draw_queue(ui, p),
            Panel::Equalizer => self.draw_equalizer(ui, p),
            Panel::Scenes => self.draw_scenes(ui, p),
            Panel::Sources => {
                self.panel_title(ui, "Fuentes de música", p);
                self.draw_sources(ui, p);
            }
        }
    }

    /// Muestra una página del panel; si ya estaba a la vista, la cierra.
    pub(super) fn toggle_panel(&mut self, panel: Panel) {
        if self.panel_open && self.panel == panel {
            self.panel_open = false;
        } else {
            self.panel = panel;
            self.panel_open = true;
        }
    }

    /// El visor, en `rect`. `free` es la parte que ningún control tapa.
    fn draw_scene(&mut self, ui: &mut Ui, rect: Rect, free: Rect) {
        self.scene_size = rect.size();
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            SceneCallback(rect.size()),
        ));
        let response = ui.interact(free, Id::unique("scene"), Sense::click());
        if response.double_clicked() {
            self.set_fullscreen(ui.ctx(), !self.fullscreen);
        }

        // Título en grande durante unos segundos al empezar cada canción.
        let area = free.shrink2(vec2(28.0, 24.0));
        let title = area.with_min_y(area.bottom() - 70.0).with_max_y(area.bottom() - 28.0);
        let artist = area.with_min_y(area.bottom() - 26.0);
        let painter = ui.painter().with_clip_rect(free);
        let mut overlay = ui.new_child(UiBuilder::new().max_rect(free));
        overlay.set_clip_rect(painter.clip_rect());
        match (self.queue.current(), self.started_at) {
            (None, _) => {
                let hint = "Elige una canción para empezar";
                text_in(&overlay, artist, hint, body(15.0), Color32::from_gray(190), Align::Min);
            }
            (Some(song), Some(started)) => {
                let t = started.elapsed().as_secs_f32();
                let alpha = (t / 0.4).min((6.0 - t) / 1.2).clamp(0.0, 1.0);
                if alpha > 0.0 {
                    let white = Color32::from_white_alpha((alpha * 255.0) as u8);
                    let soft = Color32::from_white_alpha((alpha * 200.0) as u8);
                    text_in(&overlay, title, &song.title, display(34.0), white, Align::Min);
                    text_in(&overlay, artist, song.artist_label(), body(17.0), soft, Align::Min);
                }
            }
            _ => {}
        }
    }

    /// Aviso breve sobre el visor, con opción de deshacer.
    fn draw_notice(&mut self, ui: &Ui, free: Rect, p: &Palette) {
        let Some(notice) = &self.notice else {
            return;
        };
        let seconds = if notice.undo.is_some() { 10 } else { 5 };
        if notice.since.elapsed() > Duration::from_secs(seconds) {
            self.notice = None;
            return;
        }
        let mut undo = false;
        egui::Area::new(Id::unique("notice"))
            .fixed_pos(free.center_top() + vec2(0.0, 16.0))
            .pivot(egui::Align2::CENTER_TOP)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(p.raised)
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width((free.width() - 64.0).clamp(160.0, 420.0));
                        ui.label(&notice.text);
                        if notice.undo.is_some() {
                            undo = ui.add(egui::Button::new("Deshacer").fill(p.line)).clicked();
                        }
                    });
            });
        if undo && let Some(undo) = self.notice.take().and_then(|n| n.undo) {
            self.undo(undo);
        }
    }
}

/// Pinta la escena de Veeet con el tamaño de su área. El callback de Veeet usa
/// el de la ventana completa, y en un área menor la deformaría.
struct SceneCallback(egui::Vec2);

impl egui_wgpu::CallbackTrait for SceneCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(renderer) = resources.get_mut::<WaveRenderer>() {
            let size = self.0 * screen.pixels_per_point;
            let area = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [size.x.round() as u32, size.y.round() as u32],
                pixels_per_point: screen.pixels_per_point,
            };
            renderer.prepare(device, queue, &area, encoder);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(renderer) = resources.get::<WaveRenderer>() {
            renderer.paint(pass);
        }
    }
}

/// Zona con fondo propio. `visible` recorta lo que aún no entra en pantalla.
fn region(
    ui: &mut Ui,
    rect: Rect,
    visible: Rect,
    fill: Color32,
    margin: egui::Vec2,
    add: impl FnOnce(&mut Ui),
) {
    ui.painter().rect_filled(visible, 0.0, fill);
    let builder = UiBuilder::new()
        .max_rect(rect.shrink2(margin))
        .layout(Layout::top_down(Align::Min));
    ui.scope_builder(builder, |ui| {
        ui.set_clip_rect(visible);
        add(ui);
    });
}
