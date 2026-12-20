//! Interfaz: biblioteca a la izquierda, visor y contenido al centro, cola a la
//! derecha y la barra de reproducción abajo. Cada archivo aporta un `impl RnrApp`.

mod equalizer;
mod karaoke;
mod library;
mod lists;
mod lyrics;
mod settings;
mod side;
mod sidebar;
pub mod songs;
mod sources;
mod themes;
pub mod theme;
pub mod tracks;
mod transport;
pub mod widgets;
mod window;

use std::time::{Duration, Instant};

use eframe::egui::{
    self, emath::{easing, GuiRounding}, vec2, Align, Color32, CursorIcon, Frame, Id, Layout, Margin, Rangef, Rect,
    Sense, Stroke, Ui, UiBuilder,
};

use eframe::{egui_wgpu, wgpu};
use veeet::viz::render::WaveRenderer;
use veeet::viz::VisualPreset;

use crate::app::{Page, RnrApp};
use crate::config::Config;
use theme::{body, display, Palette};
use widgets::{describe, icon_button, menu, menu_group, menu_item, menu_line, paint_icon, text_in, Icon};

/// Por debajo de este ancho queda una sola columna.
pub const COMPACT: f32 = 760.0;
/// Ancho necesario para ver las dos columnas completas.
const WIDE: f32 = 1000.0;
const BAR_HEIGHT: f32 = 92.0;
/// Anchos posibles de las columnas izquierda y derecha.
const LEFT: Rangef = Rangef { min: 200.0, max: 420.0 };
const RIGHT: Rangef = Rangef { min: 260.0, max: 480.0 };
/// Cuánto dura el título en el visor al empezar una canción y al mover el mouse.
const TITLE_START: Duration = Duration::from_secs(5);
const TITLE_HOVER: Duration = Duration::from_millis(2500);
/// Lo que siempre le queda al centro.
const CENTER: f32 = 360.0;
/// Columna izquierda reducida a iconos.
const RAIL: f32 = 56.0;

/// Lo que rodea al visor en este cuadro.
struct View {
    /// La cola ocupa el lugar de la página, en ventanas angostas.
    side: bool,
    /// Los botones de la ventana van sobre el visor.
    floating: bool,
    /// Sin actividad: se esconden los botones.
    idle: bool,
    /// Dónde empieza la barra de reproducción.
    bar_top: f32,
}

impl RnrApp {
    pub(crate) fn draw(&mut self, ui: &mut Ui) {
        let center_colors = Palette::center(self.shown);
        let columns = Palette::columns(self.shown);
        let (p, k) = (&center_colors, &columns);
        let full = ui.max_rect();
        if self.karaoke {
            self.draw_karaoke(ui, full);
            self.draw_notice(ui, full, p, 16.0);
            return;
        }
        let compact = full.width() < COMPACT;
        let slide = |id: &str, open: bool| {
            let easing = easing::cubic_out;
            ui.ctx().animate_bool_with_time_and_easing(Id::unique(id), open, 0.2, easing)
        };

        // Con el visor ampliado, la barra aparece al acercar el cursor abajo. Una
        // columna abierta la deja fija.
        let fixed = !self.scene_big || self.sidebar_open || self.side_open;
        let shown = slide("bar-shown", fixed || self.near_bar(ui, full));
        let bar_top = full.bottom() - (BAR_HEIGHT * shown).round();
        let bar = Rect::from_min_size(
            egui::pos2(full.left(), bar_top),
            vec2(full.width(), BAR_HEIGHT),
        );
        let reserved = (BAR_HEIGHT * slide("bar-fixed", fixed)).round();
        let content = full.with_max_y(full.bottom() - reserved);

        let right_open = slide("side-open", self.side_open && !compact);
        let left_open = slide("sidebar-open", self.sidebar_open);
        // Sin espacio para la columna completa, no se puede abrir.
        let narrow = compact || (self.side_open && full.width() < WIDE);
        let rail = narrow || self.mini_sidebar;
        // La izquierda cede a la derecha su espacio mínimo.
        let free = full.width() - CENTER;
        let left_width =
            self.columns[0].min(free - RIGHT.min * right_open).clamp(LEFT.min, LEFT.max);
        let left_width = egui::lerp(left_width..=RAIL, slide("sidebar-rail", rail)).round();
        let right_width =
            self.columns[1].min(free - left_width * left_open).clamp(RIGHT.min, RIGHT.max);
        let (left, rest) =
            content.split_left_right_at_x(content.left() + (left_width * left_open).round());
        let (center, right) = rest.split_left_right_at_x(rest.right() - (right_width * right_open).round());

        ui.painter().rect_filled(full, 0.0, k.far);
        if !self.fullscreen {
            window::title_strip(ui, full);
        }
        // Las columnas entran y salen deslizándose, sin cambiar de ancho.
        if left_open > 0.0 {
            let column = Rect::from_min_max(
                egui::pos2(left.right() - left_width, left.top()),
                left.right_bottom(),
            );
            paint_zone(ui, left, k);
            let margin = vec2(if rail { 6.0 } else { 10.0 }, 8.0);
            region(ui, "left", column, left, k, margin, |ui| self.draw_sidebar(ui, rail, narrow, k));
        }
        // Sin la columna derecha, los botones de la ventana van sobre el visor.
        let floating = right_open < 0.5;
        // Con el mouse quieto, sobre el visor ampliado no queda nada.
        let idle = self.scene_big
            && self.last_input.elapsed() > Duration::from_millis(2500)
            && !egui::Popup::is_any_open(ui.ctx());
        if idle && !fixed {
            ui.ctx().set_cursor_icon(CursorIcon::None);
        }
        let view = View {
            side: compact && self.side_open,
            floating: floating && !self.fullscreen,
            idle,
            bar_top,
        };
        self.draw_center(ui, center, view, p, k);
        if right_open > 0.0 {
            paint_zone(ui, right, k);
            let below = right.with_min_y(right.top() + window::BUTTONS_HEIGHT);
            let column = Rect::from_min_size(below.min, vec2(right_width, below.height()));
            let margin = vec2(side::SIDE_MARGIN, 12.0);
            region(ui, "right", column, below, k, margin, |ui| self.draw_side(ui, k));
        }
        if left_open == 1.0 && !rail {
            self.resize_column(ui, 0, left, k);
        }
        if right_open == 1.0 {
            self.resize_column(ui, 1, right, k);
        }
        if shown > 0.0 {
            self.draw_bar(ui, bar, compact, k);
        }
        if !self.fullscreen {
            if !(floating && idle) {
                self.draw_window_buttons(ui, full, floating, k);
            }
            window::resize_edges(ui, full);
        }
        self.draw_playlist_picker(ui, p);
        let banner = self.draw_connection_banner(ui, center, p);
        self.draw_notice(ui, center, p, if banner { 64.0 } else { 16.0 });
    }

    /// Borde de una columna, que cambia su ancho al arrastrarlo. Doble clic le
    /// devuelve el original.
    fn resize_column(&mut self, ui: &Ui, index: usize, column: Rect, k: &Palette) {
        let (x, limits) = if index == 0 { (column.right(), LEFT) } else { (column.left(), RIGHT) };
        let edge = Rect::from_x_y_ranges(Rangef::point(x).expand(4.0), column.y_range());
        let response = ui
            .interact(edge, Id::unique(("resize-column", index)), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        if response.hovered() || response.dragged() {
            ui.painter().vline(x, column.y_range(), Stroke::new(2.0, k.accent));
        }
        if response.double_clicked() {
            self.columns[index] = Config::default().columns[index];
            self.save_config();
        } else if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let width = if index == 0 { pointer.x - column.left() } else { column.right() - pointer.x };
            self.columns[index] = width.clamp(limits.min, limits.max);
        }
        if response.drag_stopped() {
            self.save_config();
        }
    }

    /// El cursor está donde aparece la barra, o la está usando.
    fn near_bar(&self, ui: &Ui, full: Rect) -> bool {
        let id = Id::unique("bar-near");
        let was_near = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        // Ya visible, incluye el botón que trae el contenido, justo encima.
        let height = if was_near { BAR_HEIGHT + 48.0 } else { 70.0 };
        let zone = full.with_min_y(full.bottom() - height);
        let inside = ui.ctx().pointer_latest_pos().is_some_and(|pos| zone.contains(pos));
        let busy = was_near
            && (ui.input(|i| i.pointer.any_down()) || egui::Popup::is_any_open(ui.ctx()));
        ui.data_mut(|d| d.insert_temp(id, inside || busy));
        inside || busy
    }

    fn draw_bar(&mut self, ui: &mut Ui, bar: Rect, compact: bool, k: &Palette) {
        ui.painter().rect_filled(bar, 0.0, k.far);
        // Que los clics en la barra no lleguen al visor.
        ui.interact(bar, Id::unique("bar"), Sense::click_and_drag());
        region(ui, "transport", bar, bar, k, vec2(16.0, 10.0), |ui| self.draw_transport(ui, compact, k));
    }

    /// Visor arriba y página debajo. En ventanas angostas, la cola ocupa el
    /// lugar de la página.
    fn draw_center(&mut self, ui: &mut Ui, rect: Rect, view: View, p: &Palette, k: &Palette) {
        let View { side, floating, idle, bar_top } = view;
        let t = ui.ctx().animate_bool_with_time_and_easing(
            Id::unique("scene-big"),
            (self.scene_big || self.page_hidden) && !side,
            0.2,
            easing::cubic_out,
        );
        // El visor es más alto que el contenido, salvo cuando la cola va debajo.
        let list = !side && matches!(self.page, Page::Songs | Page::Opened);
        let share = ui.ctx().animate_value_with_time(
            Id::unique("scene-share"),
            if side { 0.35 } else if list { 0.55 } else { 0.6 },
            0.2,
        );
        let height = egui::lerp(rect.height() * share..=rect.height(), t);
        let (scene, page) = rect.split_top_bottom_at_y(rect.top() + height);
        let scene = scene.round_to_pixels(ui.pixels_per_point());
        let free = scene.with_max_y(scene.bottom().min(bar_top));
        self.draw_scene(ui, scene, free);

        let menu_open = egui::Popup::is_any_open(ui.ctx());
        if !side && !idle && (ui.rect_contains_pointer(free) || menu_open) {
            self.draw_scene_buttons(ui, free, floating, p);
        }
        if page.height() >= 40.0 {
            if side {
                paint_zone(ui, page, k);
                let margin = vec2(side::SIDE_MARGIN, 12.0);
                region(ui, "right-below", page, page, k, margin, |ui| self.draw_side(ui, k));
            } else {
                paint_zone(ui, page, p);
                region(ui, "page", page, page, p, vec2(14.0, 4.0), |ui| self.draw_page(ui, p));
            }
        }
        if !side && !idle {
            let above_bar = rect.with_max_y(rect.bottom().min(bar_top));
            self.draw_handle(ui, above_bar, scene.bottom(), p);
        }
    }

    /// Botones sobre el visor: elegir escena y ampliarlo.
    fn draw_scene_buttons(&mut self, ui: &mut Ui, scene: Rect, floating: bool, p: &Palette) {
        let light = Palette::on_scene(self.shown);
        let shift = if floating { window::BUTTONS_WIDTH + 14.0 } else { 0.0 };
        let corner = scene.right_top() + vec2(-118.0 - shift, 16.0);
        let pill = Rect::from_min_size(corner, vec2(108.0, 34.0));
        ui.painter().rect_filled(pill, 17.0, Color32::from_black_alpha(140));
        let builder = UiBuilder::new()
            .id_salt("scene-buttons")
            .max_rect(pill.shrink2(vec2(4.0, 1.0)))
            .layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(builder, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let scenes = icon_button(ui, Icon::Scenes, "Escenas", false, &light);
            if scenes.clicked() {
                self.rescan_presets();
            }
            // Sigue abierto al elegir, para comparar escenas.
            let popup = egui::Popup::menu(&scenes)
                .gap(6.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            let height = ui.ctx().content_rect().height() - 220.0;
            menu(popup, 180.0, p, |ui| {
                let shuffle = self.shuffle_cfg.enabled;
                if menu_item(ui, "Aleatorio", shuffle, p) {
                    self.set_scene_shuffle(!shuffle);
                }
                if shuffle && menu_item(ui, "Siguiente escena", false, p) {
                    self.next_scene();
                }
                menu_line(ui, p);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height)
                    .show(ui, |ui| self.draw_scenes(ui, p));
                menu_line(ui, p);
                if menu_item(ui, "Editar en Veeet…", false, p) {
                    self.open_in_veeet();
                    ui.close();
                }
            });
            if icon_button(ui, Icon::Lyrics, "Karaoke (K)", false, &light).clicked() {
                self.set_karaoke(ui.ctx(), true);
            }
            let (icon, label) = if self.scene_big {
                (Icon::Shrink, "Reducir visor")
            } else {
                (Icon::Expand, "Ampliar visor")
            };
            if icon_button(ui, icon, label, false, &light).clicked() {
                self.toggle_scene();
            }
        });
    }

    fn draw_scenes(&mut self, ui: &mut Ui, p: &Palette) {
        let mut chosen = None;
        // Sin elección guardada se usa la primera.
        let active = self
            .active_preset_id
            .as_deref()
            .or_else(|| self.presets.first().map(|entry| entry.id.as_str()));
        let mut drawn = Vec::new();
        for entry in &self.presets {
            let Some(group) = scene_group(entry.cfg.preset) else {
                if menu_item(ui, &entry.name, active == Some(&entry.id), p) {
                    chosen = Some(entry.clone());
                }
                continue;
            };
            // El grupo va completo donde aparece su primera escena.
            if drawn.contains(&group) {
                continue;
            }
            drawn.push(group);
            let members = || self.presets.iter().filter(|e| scene_group(e.cfg.preset) == Some(group));
            let has_active = members().any(|e| active == Some(&e.id));
            menu_group(ui, group, has_active, p, |ui| {
                for entry in members() {
                    let name = short_name(&entry.name);
                    if menu_item(ui, &name, active == Some(&entry.id), p) {
                        chosen = Some(entry.clone());
                    }
                }
            });
        }
        if let Some(entry) = chosen {
            self.apply_preset(entry);
        }
    }

    fn toggle_scene(&mut self) {
        if self.scene_big {
            self.shrink_scene();
        } else {
            self.enlarge_scene();
        }
    }

    /// Botón en la unión del visor con el contenido, que minimiza la página o la trae.
    fn draw_handle(&mut self, ui: &mut Ui, rect: Rect, edge: f32, p: &Palette) {
        let y = edge.min(rect.bottom() - 18.0);
        let pill = Rect::from_center_size(egui::pos2(rect.center().x, y), vec2(52.0, 22.0));
        let response = ui.interact(pill, Id::unique("scene-handle"), Sense::click());
        let active = response.hovered() || response.has_focus();
        let (fill, color) = if active { (p.accent, p.on_accent) } else { (p.base, p.ink) };
        ui.painter().rect_filled(pill, 11.0, fill);
        ui.painter().rect_stroke(pill, 11.0, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        let hidden = self.scene_big || self.page_hidden;
        let (icon, label) = if hidden {
            (Icon::Up, "Mostrar contenido")
        } else {
            (Icon::Down, "Ocultar contenido")
        };
        paint_icon(ui.painter(), pill.center(), icon, color);
        describe(&response, label);
        if response.on_hover_text(label).clicked() {
            if hidden {
                self.show_content();
            } else {
                self.page_hidden = true;
            }
        }
    }

    /// Solo la escena, sin título ni controles.
    fn paint_scene(&mut self, ui: &Ui, rect: Rect) {
        self.scene_rect = rect;
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            SceneCallback(rect.size()),
        ));
    }

    /// El visor, en `rect`. `free` es la parte que ningún control tapa.
    fn draw_scene(&mut self, ui: &mut Ui, rect: Rect, free: Rect) {
        self.paint_scene(ui, rect);
        let response = ui.interact(free, Id::unique("scene"), Sense::click_and_drag());
        if !self.fullscreen {
            window::drag_window(ui, &response);
        }
        if response.double_clicked() {
            self.set_fullscreen(ui.ctx(), !self.fullscreen);
        }

        // Título en grande al empezar cada canción y al mover el mouse sobre el visor.
        if response.contains_pointer() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
            self.scene_hover = Some(Instant::now());
        }
        let recent = |at: Option<Instant>, time| at.is_some_and(|at| at.elapsed() < time);
        let show = self.keep_title
            || recent(self.started_at, TITLE_START)
            || recent(self.scene_hover, TITLE_HOVER);
        let alpha = ui.ctx().animate_bool_with_time(Id::unique("scene-title"), show, 0.6);
        let area = free.shrink2(vec2(28.0, 24.0));
        let title = area.with_min_y(area.bottom() - 70.0).with_max_y(area.bottom() - 28.0);
        let artist = area.with_min_y(area.bottom() - 26.0);
        let painter = ui.painter().with_clip_rect(free);
        let mut overlay = ui.new_child(UiBuilder::new().max_rect(free));
        overlay.set_clip_rect(painter.clip_rect());
        match self.queue.current() {
            None => {
                let logo = Rect::from_min_size(title.left_top() - vec2(0.0, 6.0), vec2(48.0, 48.0));
                egui::Image::new(&self.logo).paint_at(&overlay, logo);
                let hint = "Elige una canción para empezar";
                text_in(&overlay, artist, hint, body(15.0), Color32::from_gray(190), Align::Min);
            }
            Some(song) if alpha > 0.0 => {
                let light = Palette::on_scene(self.shown);
                let (bright, soft) =
                    (light.mark.gamma_multiply(alpha), light.ink.gamma_multiply(alpha));
                text_in(&overlay, title, &song.title, display(30.0), bright, Align::Min);
                text_in(&overlay, artist, song.artist_label(), body(15.0), soft, Align::Min);
            }
            Some(_) => {}
        }
    }

    /// Aviso breve sobre el visor, con opción de deshacer.
    /// Aviso fijo mientras Spotify está desconectado. Devuelve si se mostró.
    fn draw_connection_banner(&mut self, ui: &Ui, free: Rect, p: &Palette) -> bool {
        use crate::spotify::device::Device;
        use crate::spotify::PlaybackStatus;
        let (text, retry) = match &self.spotify.playback {
            PlaybackStatus::Reconnecting => ("Se perdió la conexión con Spotify. Reconectando…", false),
            PlaybackStatus::Failed(_)
                if !self.spotify.is_offline() && Device::has_credentials(&crate::config::Config::dir()) =>
            {
                ("Spotify se desconectó.", true)
            }
            _ => return false,
        };
        let mut again = false;
        egui::Area::new(Id::unique("connection-banner"))
            .fixed_pos(free.center_top() + vec2(0.0, 16.0))
            .pivot(egui::Align2::CENTER_TOP)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(p.raised)
                    .stroke(Stroke::new(1.0, p.danger))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width((free.width() - 64.0).clamp(160.0, 420.0));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(text);
                            if retry {
                                again = ui.add(egui::Button::new("Intentar de nuevo").fill(p.line)).clicked();
                            }
                        });
                    });
            });
        if again {
            self.spotify.connect(true);
        }
        true
    }

    fn draw_notice(&mut self, ui: &Ui, free: Rect, p: &Palette, top: f32) {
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
            .fixed_pos(free.center_top() + vec2(0.0, top))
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

/// El submenú ya dice el tipo: «Esfera pulso» se muestra como «Pulso».
pub(super) fn short_name(name: &str) -> String {
    let rest = ["Esfera ", "Plenóptico "].iter().find_map(|prefix| name.strip_prefix(prefix));
    let mut chars = rest.unwrap_or(name).chars();
    chars.next().into_iter().flat_map(char::to_uppercase).chain(chars).collect()
}

/// Submenú donde van las escenas de un mismo tipo de motor.
pub(super) fn scene_group(engine: VisualPreset) -> Option<&'static str> {
    use VisualPreset::*;
    match engine {
        SphereBubble | SpherePulse | Gravity => Some("Esferas"),
        PlenCircles | PlenLines | PlenBars => Some("Plenóptico"),
        Lorenz | Rossler | Aizawa | Thomas => Some("Atractores"),
        _ => None,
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

/// Fondo de una zona, con su degradado si el tema mezcla colores.
fn paint_zone(ui: &Ui, rect: Rect, p: &Palette) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), p.base);
    mesh.colored_vertex(rect.right_top(), p.base);
    mesh.colored_vertex(rect.right_bottom(), p.far);
    mesh.colored_vertex(rect.left_bottom(), p.far);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
}

/// Zona con sus propios colores. `visible` recorta lo que no está en pantalla.
/// El nombre le da una identidad fija: sin él, cambiaría cuando aparece algo
/// antes, y egui cerraría los menús recién abiertos.
fn region(
    ui: &mut Ui,
    name: &str,
    rect: Rect,
    visible: Rect,
    p: &Palette,
    margin: egui::Vec2,
    add: impl FnOnce(&mut Ui),
) {
    let builder = UiBuilder::new()
        .scope_id(Id::unique(("region", name)))
        .max_rect(rect.shrink2(margin))
        .layout(Layout::top_down(Align::Min));
    ui.scope_builder(builder, |ui| {
        ui.set_clip_rect(visible);
        *ui.visuals_mut() = theme::visuals(p);
        add(ui);
    });
}
