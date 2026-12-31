//! Barra de reproducción, igual en sus dos estilos: canción a la izquierda, la
//! reproducción con su progreso al centro y, a la derecha, los botones que elige
//! el usuario y el menú ⋯.

use eframe::egui::{
    vec2, Align, Layout, Popup, PopupCloseBehavior, Rect, Sense, Ui, UiBuilder,
};

use super::songs::paint_cover;
use super::theme::{body, display, Palette};
use super::widgets::{
    bar, fmt_time, icon_button, menu, menu_group_with, menu_heading, menu_item, menu_item_with, menu_line,
    menu_note, menu_toggle, play_button, text_in, Icon, Lead,
};
use crate::app::{Page, RnrApp, Side};
use crate::queue::Repeat;
use crate::spotify::LibraryStatus;
use std::time::Duration;
use crate::text;

/// Segundos entre consultas de los equipos mientras el menú está abierto.
const OUTPUTS_REFRESH: f64 = 5.0;
/// Ancho de la barra de volumen junto a su botón.
const VOLUME_WIDTH: f32 = 90.0;
/// Ancho de un botón de icono.
const BUTTON: f32 = 32.0;
/// Espacio entre botones.
const GAP: f32 = 4.0;
/// Ancho del menú ⋯.
const MORE_WIDTH: f32 = 260.0;

/// Un botón de la barra. El usuario elige cuáles se ven y en qué orden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarTool {
    Like,
    Sidebar,
    Lyrics,
    Queue,
    Devices,
    Volume,
    Fullscreen,
    Equalizer,
    Themes,
    Settings,
    /// Menú para elegir la escena del visor.
    Scenes,
    Karaoke,
    /// Ampliar o reducir el visor.
    Expand,
}

/// Dónde van los botones: la barra de reproducción o arriba del visor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Strip {
    Bar,
    Scene,
}

impl BarTool {
    pub(crate) const ALL: [BarTool; 13] = [
        BarTool::Like,
        BarTool::Sidebar,
        BarTool::Lyrics,
        BarTool::Queue,
        BarTool::Devices,
        BarTool::Volume,
        BarTool::Fullscreen,
        BarTool::Equalizer,
        BarTool::Themes,
        BarTool::Settings,
        BarTool::Scenes,
        BarTool::Karaoke,
        BarTool::Expand,
    ];

    /// Nombre estable con que se guarda en la configuración.
    pub(crate) fn key(self) -> &'static str {
        match self {
            BarTool::Like => "like",
            BarTool::Sidebar => "sidebar",
            BarTool::Lyrics => "lyrics",
            BarTool::Queue => "queue",
            BarTool::Devices => "devices",
            BarTool::Volume => "volume",
            BarTool::Fullscreen => "fullscreen",
            BarTool::Equalizer => "equalizer",
            BarTool::Themes => "themes",
            BarTool::Settings => "settings",
            BarTool::Scenes => "scenes",
            BarTool::Karaoke => "karaoke",
            BarTool::Expand => "expand",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            BarTool::Like => "Favorita de Spotify",
            BarTool::Sidebar => text::LIBRARY,
            BarTool::Lyrics => "Letra",
            BarTool::Queue => "Cola",
            BarTool::Devices => text::DEVICES,
            BarTool::Volume => text::VOLUME,
            BarTool::Fullscreen => "Pantalla completa",
            BarTool::Equalizer => text::EQUALIZER,
            BarTool::Themes => text::THEMES,
            BarTool::Settings => text::SETTINGS,
            BarTool::Scenes => "Escenas",
            BarTool::Karaoke => "Karaoke",
            BarTool::Expand => "Ampliar visor",
        }
    }

    pub(crate) fn icon(self) -> Icon {
        match self {
            BarTool::Like => Icon::Heart,
            BarTool::Sidebar => Icon::Sidebar,
            BarTool::Lyrics => Icon::Lyrics,
            BarTool::Queue => Icon::Queue,
            BarTool::Devices => Icon::Devices,
            BarTool::Volume => Icon::Volume,
            BarTool::Fullscreen => Icon::Fullscreen,
            BarTool::Equalizer => Icon::Equalizer,
            BarTool::Themes => Icon::Palette,
            BarTool::Settings => Icon::Settings,
            BarTool::Scenes => Icon::Scenes,
            BarTool::Karaoke => Icon::Lyrics,
            BarTool::Expand => Icon::Expand,
        }
    }

    fn from_key(key: &str) -> Option<BarTool> {
        BarTool::ALL.into_iter().find(|tool| tool.key() == key)
    }

    /// Lo que ocupa en la barra, con su separación.
    pub(crate) fn width(self) -> f32 {
        match self {
            BarTool::Volume => BUTTON + VOLUME_WIDTH + 2.0 * GAP,
            _ => BUTTON + GAP,
        }
    }

    fn page(self) -> Option<Page> {
        match self {
            BarTool::Equalizer => Some(Page::Equalizer),
            BarTool::Themes => Some(Page::Themes),
            BarTool::Settings => Some(Page::Settings),
            _ => None,
        }
    }
}

const DEFAULT_OUTPUT: &str =
    if cfg!(windows) { "Predeterminada de Windows" } else { "Predeterminada del sistema" };

impl RnrApp {
    fn strip_keys(&self, strip: Strip) -> &Vec<String> {
        match strip {
            Strip::Bar => &self.prefs.bar_tools,
            Strip::Scene => &self.prefs.scene_tools,
        }
    }

    pub(crate) fn strip_keys_mut(&mut self, strip: Strip) -> &mut Vec<String> {
        match strip {
            Strip::Bar => &mut self.prefs.bar_tools,
            Strip::Scene => &mut self.prefs.scene_tools,
        }
    }

    /// Los botones elegidos para la barra o el visor, en su orden.
    pub(crate) fn tools_of(&self, strip: Strip) -> Vec<BarTool> {
        self.strip_keys(strip).iter().filter_map(|key| BarTool::from_key(key)).collect()
    }

    pub(crate) fn strip_has(&self, strip: Strip, tool: BarTool) -> bool {
        self.strip_keys(strip).iter().any(|key| key == tool.key())
    }

    /// El botón está en la barra o en el visor.
    pub(crate) fn tool_shown(&self, tool: BarTool) -> bool {
        self.strip_has(Strip::Bar, tool) || self.strip_has(Strip::Scene, tool)
    }

    /// Pone o quita un botón; uno nuevo va al final.
    pub(crate) fn toggle_tool(&mut self, strip: Strip, tool: BarTool) {
        if self.strip_has(strip, tool) {
            self.strip_keys_mut(strip).retain(|key| key != tool.key());
        } else {
            self.strip_keys_mut(strip).push(tool.key().to_owned());
        }
        self.save_config();
    }

    /// El botón tiene algo que hacer ahora.
    pub(crate) fn tool_available(&self, tool: BarTool) -> bool {
        match tool {
            BarTool::Like => self.likable().is_some(),
            _ => true,
        }
    }

    /// Barra clásica: a todo lo ancho, con las mismas piezas que la de cristal.
    pub(super) fn draw_transport(&mut self, ui: &mut Ui, compact: bool, p: &Palette) {
        let full = ui.available_rect_before_wrap();
        let center_width = if compact { 240.0 } else { (full.width() * 0.38).clamp(300.0, 560.0) };
        let center = Rect::from_center_size(full.center(), vec2(center_width, full.height()));
        let left = full.with_max_x(center.left() - 12.0);
        let right = full.with_min_x(center.right() + 12.0);

        self.draw_track(ui, left, p);
        ui.scope_builder(UiBuilder::new().max_rect(center), |ui| self.draw_player(ui, p));
        let row = UiBuilder::new().max_rect(right).layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(row, |ui| self.draw_bar_tools(ui, p, p));
    }

    pub(super) fn draw_progress(&mut self, ui: &Ui, rect: Rect, p: &Palette) {
        let duration = self.duration_secs();
        if duration <= 0.0 {
            return;
        }
        let mut value = self.seek_value.unwrap_or_else(|| self.position_secs()).min(duration);
        let line = rect.shrink2(vec2(44.0, 0.0));
        let response = bar(ui, line, "seek", &mut value, duration, "Posición", p);
        if response.clicked() || response.drag_stopped() {
            self.seek(value);
            self.seek_value = None;
        } else if response.dragged() {
            self.seek_value = Some(value);
        }
        let (start, end) = (rect.with_max_x(line.left()), rect.with_min_x(line.right()));
        text_in(ui, start, &fmt_time(value), body(12.0), p.muted, Align::Min);
        text_in(ui, end, &fmt_time(duration), body(12.0), p.muted, Align::Max);
    }

    /// Carátula, título y artista de la barra clásica.
    fn draw_track(&mut self, ui: &mut Ui, mut rect: Rect, p: &Palette) {
        let Some(song) = self.queue.current().cloned() else {
            return;
        };
        if rect.width() > 150.0 {
            let cover = Rect::from_center_size(rect.left_center() + vec2(28.0, 0.0), vec2(56.0, 56.0));
            paint_cover(ui, cover, song.art.as_deref(), &mut self.art, p);
            rect.min.x += 68.0;
        }
        let artist = song.artist_label();
        if artist.is_empty() {
            text_in(ui, rect, &song.title, display(14.5), p.mark, Align::Min);
        } else {
            let (above, below) = rect.split_top_bottom_at_y(rect.center().y);
            let above = above.with_min_y(above.bottom() - 22.0);
            let below = below.with_max_y(below.top() + 20.0);
            text_in(ui, above, &song.title, display(14.5), p.mark, Align::Min);
            text_in(ui, below, artist, body(12.5), p.muted, Align::Min);
        }
    }

    /// La canción que suena se puede guardar en las favoritas de Spotify.
    fn likable(&self) -> Option<crate::song::Song> {
        self.queue
            .current()
            .filter(|song| song.is_spotify() && self.spotify.library == LibraryStatus::Ready)
            .cloned()
    }

    /// El ♥ en el lugar que sigue de `ui`.
    fn heart(&mut self, ui: &mut Ui, song: crate::song::Song, p: &Palette) {
        let liked = self.spotify.is_liked(&song.id);
        let (icon, label) = if liked {
            (Icon::HeartFull, "Quitar de tus favoritas")
        } else {
            (Icon::Heart, "Guardar en tus favoritas")
        };
        if icon_button(ui, icon, label, liked, p).clicked() {
            self.toggle_like(song);
        }
    }

    fn toggle_like(&mut self, song: crate::song::Song) {
        self.spotify.toggle_like(song);
        self.library_dirty = true;
    }

    /// Reproducción: el progreso arriba y, debajo, los controles.
    pub(super) fn draw_player(&mut self, ui: &mut Ui, p: &Palette) {
        let full = ui.available_rect_before_wrap();
        let (progress, row) = full.split_top_bottom_at_y(full.top() + 22.0);
        let controls = Rect::from_center_size(row.center(), vec2(212.0, row.height()));
        let builder = UiBuilder::new().max_rect(controls).layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(builder, |ui| self.draw_controls(ui, p));
        self.draw_progress(ui, progress, p);
    }

    /// Esquina derecha, de derecha a izquierda: ⋯ y luego los botones elegidos.
    /// Los que no caben pasan al menú ⋯. `menus` pinta los menús que abren, que
    /// van sobre su propio fondo.
    pub(super) fn draw_bar_tools(&mut self, ui: &mut Ui, p: &Palette, menus: &Palette) {
        ui.spacing_mut().item_spacing.x = GAP;
        let more = icon_button(ui, Icon::More, "Más opciones", false, p);
        if more.clicked() {
            self.spotify.load_outputs();
        }
        let mut extra = Vec::new();
        for tool in self.tools_of(Strip::Bar).into_iter().rev() {
            if !self.tool_available(tool) {
                continue;
            }
            // El que no cabe pasa al menú; los que siguen pueden caber aún.
            if ui.available_width() >= tool.width() {
                self.draw_tool(ui, tool, p, menus);
            } else {
                extra.push(tool);
            }
        }
        extra.reverse();
        // Sin estos no hay cómo cambiar el volumen, el equipo ni la escena.
        for tool in [BarTool::Devices, BarTool::Volume, BarTool::Scenes] {
            if !self.tool_shown(tool) {
                extra.push(tool);
            }
        }
        let popup = Popup::menu(&more).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        menu(popup, MORE_WIDTH, menus, |ui| self.draw_more_menu(ui, &extra, menus));
    }

    pub(super) fn draw_tool(&mut self, ui: &mut Ui, tool: BarTool, p: &Palette, menus: &Palette) {
        match tool {
            BarTool::Scenes => self.draw_scenes_button(ui, p, menus),
            BarTool::Karaoke => {
                if icon_button(ui, Icon::Lyrics, "Karaoke (K)", self.karaoke, p).clicked() {
                    self.set_karaoke(ui.ctx(), true);
                }
            }
            BarTool::Expand => {
                // Ampliado, reducirlo devuelve las columnas pero deja la página oculta:
                // solo vuelve la barra. La página vuelve al elegir algo del menú.
                let (icon, label) =
                    if self.scene_big { (Icon::Shrink, "Reducir visor") } else { (Icon::Expand, "Ampliar visor") };
                if icon_button(ui, icon, label, false, p).clicked() {
                    self.toggle_scene_big();
                }
            }
            BarTool::Like => {
                if let Some(song) = self.likable() {
                    self.heart(ui, song, p);
                }
            }
            BarTool::Sidebar => {
                let label = if self.sidebar_open { "Ocultar biblioteca" } else { "Mostrar biblioteca" };
                if icon_button(ui, Icon::Sidebar, label, self.sidebar_open, p).clicked() {
                    self.toggle_sidebar();
                }
            }
            BarTool::Lyrics | BarTool::Queue => {
                let side = if tool == BarTool::Queue { Side::Queue } else { Side::Lyrics };
                let active = self.side_open && self.side == side;
                if icon_button(ui, tool.icon(), tool.label(), active, p).clicked() {
                    self.toggle_side(side);
                }
            }
            BarTool::Devices => self.draw_outputs_button(ui, p, menus),
            BarTool::Volume => {
                self.draw_volume(ui, VOLUME_WIDTH, p);
                let (icon, label) =
                    if self.muted { (Icon::Muted, "Activar sonido (M)") } else { (Icon::Volume, "Silenciar (M)") };
                if icon_button(ui, icon, label, self.muted, p).clicked() {
                    self.muted = !self.muted;
                }
            }
            BarTool::Fullscreen => {
                if icon_button(ui, Icon::Fullscreen, "Pantalla completa (F11)", self.fullscreen, p).clicked() {
                    self.set_fullscreen(ui.ctx(), !self.fullscreen);
                }
            }
            BarTool::Equalizer | BarTool::Themes | BarTool::Settings => {
                let page = tool.page().expect("página");
                if icon_button(ui, tool.icon(), tool.label(), self.page_shown(page), p).clicked() {
                    self.toggle_page(page);
                }
            }
        }
    }

    /// El mismo botón dentro del menú ⋯, cuando no cabe en la barra.
    fn draw_tool_item(&mut self, ui: &mut Ui, tool: BarTool, p: &Palette) {
        let lead = Lead::Icon(tool.icon());
        match tool {
            BarTool::Scenes => {
                let name = self.scene_name();
                menu_group_with(ui, lead, "Escena", &name, false, p, |ui| self.draw_scenes_menu(ui, p));
            }
            BarTool::Karaoke => {
                if menu_item_with(ui, lead, "Karaoke (K)", self.karaoke, p) {
                    self.set_karaoke(ui.ctx(), true);
                    ui.close();
                }
            }
            BarTool::Expand => {
                if menu_toggle(ui, Lead::Icon(Icon::Expand), "Visor ampliado", self.scene_big, p) {
                    self.toggle_scene_big();
                }
            }
            BarTool::Like => {
                if let Some(song) = self.likable() {
                    let liked = self.spotify.is_liked(&song.id);
                    if menu_toggle(ui, Lead::Icon(Icon::HeartFull), "En tus favoritas", liked, p) {
                        self.toggle_like(song);
                    }
                }
            }
            BarTool::Sidebar => {
                if menu_toggle(ui, lead, tool.label(), self.sidebar_open, p) {
                    self.toggle_sidebar();
                }
            }
            BarTool::Lyrics | BarTool::Queue => {
                let side = if tool == BarTool::Queue { Side::Queue } else { Side::Lyrics };
                if menu_toggle(ui, lead, tool.label(), self.side_open && self.side == side, p) {
                    self.toggle_side(side);
                }
            }
            BarTool::Devices => {
                let (elsewhere, value) = match self.playing_elsewhere() {
                    Some(name) => (true, name),
                    None => (false, String::new()),
                };
                menu_group_with(ui, lead, text::DEVICES, &value, elsewhere, p, |ui| self.draw_devices(ui, p));
            }
            BarTool::Volume => {
                menu_heading(ui, text::VOLUME, p);
                let width = ui.available_width();
                self.draw_volume(ui, width, p);
                ui.add_space(6.0);
            }
            BarTool::Fullscreen => {
                if menu_toggle(ui, lead, "Pantalla completa (F11)", self.fullscreen, p) {
                    self.set_fullscreen(ui.ctx(), !self.fullscreen);
                    ui.close();
                }
            }
            BarTool::Equalizer | BarTool::Themes | BarTool::Settings => {
                let page = tool.page().expect("página");
                if menu_item_with(ui, lead, tool.label(), self.page_shown(page), p) {
                    self.toggle_page(page);
                    ui.close();
                }
            }
        }
    }

    /// Menú ⋯: ajustes rápidos, los botones que no están en la barra y Ajustes.
    fn draw_more_menu(&mut self, ui: &mut Ui, extra: &[BarTool], p: &Palette) {
        self.draw_quick_settings(ui, p);
        if !extra.is_empty() {
            menu_line(ui, p);
            for &tool in extra {
                self.draw_tool_item(ui, tool, p);
            }
        }
        if !self.tool_shown(BarTool::Settings) {
            menu_line(ui, p);
            self.draw_tool_item(ui, BarTool::Settings, p);
        }
    }

    fn toggle_scene_big(&mut self) {
        if self.scene_big {
            self.shrink_scene();
            self.page_hidden = true;
        } else {
            self.enlarge_scene();
        }
    }

    fn toggle_sidebar(&mut self) {
        self.sidebar_open = !self.sidebar_open;
        self.save_config();
    }

    fn toggle_side(&mut self, side: Side) {
        let active = self.side_open && self.side == side;
        self.side = side;
        self.side_open = !active;
    }

    /// La página está a la vista.
    fn page_shown(&self, page: Page) -> bool {
        self.page == page && !self.scene_big && !self.page_hidden
    }

    /// Abre la página, o la esconde si ya se ve.
    pub(super) fn toggle_page(&mut self, page: Page) {
        if self.page_shown(page) {
            self.page_hidden = true;
        } else {
            self.page = page;
            self.show_page();
        }
    }

    pub(super) fn draw_controls(&mut self, ui: &mut Ui, p: &Palette) {
        ui.spacing_mut().item_spacing.x = 10.0;
        if icon_button(ui, Icon::Shuffle, text::SHUFFLE, self.queue.shuffle(), p).clicked() {
            self.toggle_shuffle();
        }
        if icon_button(ui, Icon::Previous, "Anterior (B)", false, p).clicked() {
            self.skip_prev();
        }
        let playing = self.is_playing();
        let label = if playing { "Pausar (espacio)" } else { "Reproducir (espacio)" };
        if play_button(ui, playing, self.spotify.loading, label, p).clicked() {
            self.toggle_play();
        }
        if icon_button(ui, Icon::Next, "Siguiente (N)", false, p).clicked() {
            self.skip_next();
        }
        let (icon, label) = match self.queue.repeat {
            Repeat::Off => (Icon::Repeat, "Repetir la lista"),
            Repeat::All => (Icon::Repeat, "Repetir esta canción"),
            Repeat::One => (Icon::RepeatOne, "No repetir"),
        };
        if icon_button(ui, icon, label, self.queue.repeat != Repeat::Off, p).clicked() {
            self.cycle_repeat();
        }
    }

    fn draw_volume(&mut self, ui: &mut Ui, width: f32, p: &Palette) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        let line = rect.shrink2(vec2(10.0, 0.0));
        let volume = bar(ui, line, "volume", &mut self.volume, 1.0, text::VOLUME, p);
        if volume.dragged() || volume.clicked() {
            self.muted = false;
        }
    }

    /// Nombre del equipo donde suena la música, si no es este.
    fn playing_elsewhere(&self) -> Option<String> {
        match &self.spotify.remote {
            Some(remote) => Some(remote.device_name.clone()),
            None => self
                .spotify
                .outputs
                .iter()
                .flatten()
                .find(|o| o.active && !o.is_this_app() && !self.is_playing())
                .map(|o| o.name.clone()),
        }
    }

    fn draw_outputs_button(&mut self, ui: &mut Ui, p: &Palette, menus: &Palette) {
        let elsewhere = self.playing_elsewhere().map(|name| format!("Sonando en {name}"));
        let label = elsewhere.as_deref().unwrap_or(text::DEVICES);
        let button = icon_button(ui, Icon::Devices, label, elsewhere.is_some(), p);
        if button.clicked() {
            self.spotify.load_outputs();
        }
        let popup = Popup::menu(&button).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        menu(popup, 240.0, menus, |ui| self.draw_devices(ui, menus));
    }

    /// Las salidas de este equipo y los equipos donde puede sonar Spotify;
    /// elegir uno manda la música ahí.
    fn draw_devices(&mut self, ui: &mut Ui, p: &Palette) {
        self.draw_audio_outputs(ui, p);
        menu_line(ui, p);
        menu_heading(ui, "Spotify Connect", p);
        match self.spotify.outputs.clone() {
            _ if self.spotify.library != LibraryStatus::Ready => {
                menu_note(ui, "Inicia sesión en Spotify para ver tus dispositivos.", p);
            }
            None => menu_note(ui, "Buscando dispositivos…", p),
            Some(outputs) if outputs.is_empty() => {
                menu_note(ui, "Abre Spotify en otro equipo para que aparezca.", p);
            }
            Some(mut outputs) => {
                // Mientras el menú está abierto, aparecen y desaparecen equipos.
                let (id, now) = (ui.scope_id().with("outputs-refresh"), ui.input(|i| i.time));
                if ui.data(|d| d.get_temp::<f64>(id)).is_none_or(|last| now - last > OUTPUTS_REFRESH) {
                    ui.data_mut(|d| d.insert_temp(id, now));
                    self.spotify.refresh_outputs();
                }
                ui.ctx().request_repaint_after(Duration::from_secs_f64(OUTPUTS_REFRESH));
                // Este equipo, el que suena, y luego el resto por nombre.
                outputs.sort_by_cached_key(|o| (!o.is_this_app(), !o.active, o.name.to_lowercase()));
                for output in outputs {
                    let name = if output.is_this_app() { "Este equipo" } else { &output.name };
                    if menu_item(ui, name, output.active, p) && !output.active {
                        self.spotify.send_to(output);
                        ui.close();
                    }
                }
            }
        }
        if self.queue.current().is_some_and(|s| !s.is_spotify()) {
            menu_line(ui, p);
            menu_note(ui, "Tus archivos solo suenan en este equipo.", p);
        }
    }

    /// Salidas de audio de este equipo: bocinas, audífonos, etc.
    fn draw_audio_outputs(&mut self, ui: &mut Ui, p: &Palette) {
        menu_heading(ui, "Salida de audio", p);
        let chosen = self.prefs.output_device.clone();
        let mut pick = None;
        if menu_item(ui, DEFAULT_OUTPUT, chosen.is_none(), p) && chosen.is_some() {
            pick = Some(None);
        }
        for name in self.audio_outputs().to_vec() {
            let active = chosen.as_deref() == Some(name.as_str());
            if menu_item(ui, &name, active, p) && !active {
                pick = Some(Some(name));
            }
        }
        if let Some(name) = pick {
            self.set_audio_output(name);
            ui.close();
        }
    }
}
