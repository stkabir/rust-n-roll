//! Piezas compartidas por las vistas: iconos dibujados, botón de play y filas.

use eframe::egui::{
    self, pos2, vec2, Align, Color32, FontId, Id, Painter, Popup, Pos2, Rect, Response, Sense, Shape, Stroke,
    Ui, WidgetInfo, Role,
};
use eframe::egui::containers::menu::{MenuConfig, SubMenu, SubMenuButton};

use super::theme::{body, visuals, Palette};

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play,
    Pause,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Volume,
    Muted,
    More,
    Plus,
    Close,
    Back,
    Wave,
    Home,
    Search,
    Library,
    Person,
    Heart,
    HeartFull,
    RepeatOne,
    Queue,
    Lyrics,
    Devices,
    Expand,
    Shrink,
    Fullscreen,
    Scenes,
    Up,
    Down,
    Pin,
    Sidebar,
    Minimize,
    Maximize,
    Restore,
    Palette,
    Equalizer,
    Settings,
    Grid,
    Rows,
}

pub fn paint_icon(painter: &Painter, c: Pos2, icon: Icon, color: Color32) {
    paint_icon_scaled(painter, c, icon, color, 1.0);
}

pub fn paint_icon_scaled(painter: &Painter, c: Pos2, icon: Icon, color: Color32, scale: f32) {
    let stroke = Stroke::new(1.5 * scale, color);
    let at = |x: f32, y: f32| c + scale * vec2(x, y);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|(x, y)| at(*x, *y)).collect(),
            stroke,
        ));
    };
    let solid = |points: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(
            points.iter().map(|(x, y)| at(*x, *y)).collect(),
            color,
            Stroke::NONE,
        ));
    };
    // Arco centrado en (cx, cy), de `from` a `to` en grados.
    let arc = |cx: f32, cy: f32, r: f32, from: f32, to: f32| {
        let points = (0..=12)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 12.0).to_radians();
                at(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        painter.add(Shape::line(points, stroke));
    };
    match icon {
        Icon::Play => solid(&[(-5.0, -8.0), (9.0, 0.0), (-5.0, 8.0)]),
        Icon::Pause => {
            solid(&[(-7.0, -8.0), (-2.0, -8.0), (-2.0, 8.0), (-7.0, 8.0)]);
            solid(&[(2.0, -8.0), (7.0, -8.0), (7.0, 8.0), (2.0, 8.0)]);
        }
        Icon::Next => {
            solid(&[(-6.0, -6.5), (4.0, 0.0), (-6.0, 6.5)]);
            solid(&[(4.5, -6.5), (7.0, -6.5), (7.0, 6.5), (4.5, 6.5)]);
        }
        Icon::Previous => {
            solid(&[(6.0, -6.5), (6.0, 6.5), (-4.0, 0.0)]);
            solid(&[(-7.0, -6.5), (-4.5, -6.5), (-4.5, 6.5), (-7.0, 6.5)]);
        }
        Icon::Shuffle => {
            line(&[(-8.0, -4.5), (-4.0, -4.5), (3.0, 4.5), (7.5, 4.5)]);
            line(&[(-8.0, 4.5), (-4.0, 4.5), (-2.0, 2.0)]);
            line(&[(1.0, -2.0), (3.0, -4.5), (7.5, -4.5)]);
            line(&[(5.0, -7.0), (7.5, -4.5), (5.0, -2.0)]);
            line(&[(5.0, 2.0), (7.5, 4.5), (5.0, 7.0)]);
        }
        Icon::Repeat | Icon::RepeatOne => {
            line(&[(-7.5, 0.0), (-7.5, -4.5), (7.0, -4.5)]);
            line(&[(4.5, -7.0), (7.0, -4.5), (4.5, -2.0)]);
            line(&[(7.5, 0.0), (7.5, 4.5), (-7.0, 4.5)]);
            line(&[(-4.5, 2.0), (-7.0, 4.5), (-4.5, 7.0)]);
            if icon == Icon::RepeatOne {
                line(&[(-1.5, -1.0), (0.5, -2.2), (0.5, 2.6)]);
            }
        }
        Icon::Volume | Icon::Muted => {
            solid(&[(-8.0, -3.0), (-4.5, -3.0), (-4.5, 3.0), (-8.0, 3.0)]);
            solid(&[(-5.0, -3.0), (0.0, -7.0), (0.0, 7.0), (-5.0, 3.0)]);
            if icon == Icon::Volume {
                arc(0.0, 0.0, 4.0, -45.0, 45.0);
                arc(0.0, 0.0, 7.5, -45.0, 45.0);
            } else {
                line(&[(3.0, -3.0), (9.0, 3.0)]);
                line(&[(9.0, -3.0), (3.0, 3.0)]);
            }
        }
        Icon::More => {
            for x in [-6.0, 0.0, 6.0] {
                painter.circle_filled(at(x, 0.0), 1.8, color);
            }
        }
        Icon::Plus => {
            line(&[(-6.0, 0.0), (6.0, 0.0)]);
            line(&[(0.0, -6.0), (0.0, 6.0)]);
        }
        Icon::Close => {
            line(&[(-5.0, -5.0), (5.0, 5.0)]);
            line(&[(5.0, -5.0), (-5.0, 5.0)]);
        }
        Icon::Back => line(&[(3.0, -6.0), (-3.0, 0.0), (3.0, 6.0)]),
        Icon::Wave => {
            for (x, h) in [(-7.0, 3.0), (-3.5, 7.0), (0.0, 4.5), (3.5, 8.0), (7.0, 3.5)] {
                line(&[(x, -h), (x, h)]);
            }
        }
        Icon::Home => {
            line(&[(-8.0, -0.5), (0.0, -8.0), (8.0, -0.5)]);
            line(&[(-6.0, -2.0), (-6.0, 7.5), (6.0, 7.5), (6.0, -2.0)]);
            line(&[(-2.0, 7.5), (-2.0, 2.0), (2.0, 2.0), (2.0, 7.5)]);
        }
        Icon::Search => {
            painter.circle_stroke(at(-1.5, -1.5), 5.8, stroke);
            line(&[(2.8, 2.8), (7.5, 7.5)]);
        }
        Icon::Library => {
            line(&[(-7.0, -7.0), (-7.0, 7.0)]);
            line(&[(-2.5, -7.0), (-2.5, 7.0)]);
            line(&[(1.5, -6.5), (6.5, 7.0)]);
        }
        Icon::Person => {
            painter.circle_stroke(at(0.0, -3.5), 3.6, stroke);
            arc(0.0, 8.0, 6.8, 190.0, 350.0);
        }
        Icon::Heart | Icon::HeartFull => {
            let points: Vec<Pos2> = (0..48)
                .map(|i| {
                    let t = i as f32 / 48.0 * std::f32::consts::TAU;
                    let x = 16.0 * t.sin().powi(3);
                    let y = 13.0 * t.cos()
                        - 5.0 * (2.0 * t).cos()
                        - 2.0 * (3.0 * t).cos()
                        - (4.0 * t).cos();
                    at(x * 0.5, -y * 0.5)
                })
                .collect();
            if icon == Icon::HeartFull {
                // Abanico desde el centro: la figura no es convexa.
                let mut mesh = egui::Mesh::default();
                mesh.colored_vertex(c, color);
                for point in &points {
                    mesh.colored_vertex(*point, color);
                }
                for i in 0..48 {
                    mesh.add_triangle(0, i + 1, (i + 1) % 48 + 1);
                }
                painter.add(mesh);
            }
            painter.add(Shape::closed_line(points, stroke));
        }
        Icon::Queue => {
            line(&[(-8.0, -5.5), (8.0, -5.5)]);
            line(&[(-8.0, 0.0), (0.0, 0.0)]);
            line(&[(-8.0, 5.5), (0.0, 5.5)]);
            solid(&[(3.5, -1.0), (8.5, 2.75), (3.5, 6.5)]);
        }
        Icon::Lyrics => {
            let capsule = Rect::from_center_size(at(0.0, -3.0), vec2(6.0, 10.0));
            painter.rect_stroke(capsule, 3.0, stroke, egui::StrokeKind::Middle);
            arc(0.0, -1.5, 6.2, 0.0, 180.0);
            line(&[(0.0, 4.7), (0.0, 8.0)]);
            line(&[(-3.0, 8.0), (3.0, 8.0)]);
        }
        Icon::Devices => {
            let screen = Rect::from_center_size(at(-2.0, -1.5), vec2(13.0, 9.5));
            painter.rect_stroke(screen, 1.5, stroke, egui::StrokeKind::Middle);
            line(&[(-6.0, 6.5), (1.0, 6.5)]);
            let phone = Rect::from_center_size(at(6.5, 2.0), vec2(5.5, 10.0));
            painter.rect_filled(phone, 1.5, color);
        }
        Icon::Expand => {
            line(&[(1.5, -7.0), (7.0, -7.0), (7.0, -1.5)]);
            line(&[(7.0, -7.0), (1.5, -1.5)]);
            line(&[(-1.5, 7.0), (-7.0, 7.0), (-7.0, 1.5)]);
            line(&[(-7.0, 7.0), (-1.5, 1.5)]);
        }
        Icon::Shrink => {
            line(&[(1.5, -6.5), (1.5, -1.5), (6.5, -1.5)]);
            line(&[(1.5, -1.5), (7.0, -7.0)]);
            line(&[(-1.5, 6.5), (-1.5, 1.5), (-6.5, 1.5)]);
            line(&[(-1.5, 1.5), (-7.0, 7.0)]);
        }
        Icon::Scenes => {
            // Pantalla con una onda.
            let screen = Rect::from_center_size(c, scale * vec2(18.0, 14.0));
            painter.rect_stroke(screen, 2.0 * scale, stroke, egui::StrokeKind::Middle);
            line(&[(-6.0, 0.5), (-3.0, 0.5), (-1.0, -3.5), (1.5, 3.5), (3.5, 0.5), (6.0, 0.5)]);
        }
        Icon::Up => line(&[(-5.5, 2.5), (0.0, -3.0), (5.5, 2.5)]),
        Icon::Down => line(&[(-5.5, -2.5), (0.0, 3.0), (5.5, -2.5)]),
        Icon::Pin => {
            line(&[(-3.5, -7.0), (3.5, -7.0)]);
            line(&[(-2.5, -7.0), (-2.5, -1.5), (-5.0, 1.5), (5.0, 1.5), (2.5, -1.5), (2.5, -7.0)]);
            line(&[(0.0, 1.5), (0.0, 7.5)]);
        }
        Icon::Sidebar => {
            let window = Rect::from_center_size(c, scale * vec2(16.0, 13.0));
            painter.rect_stroke(window, 2.0 * scale, stroke, egui::StrokeKind::Middle);
            line(&[(-2.5, -6.5), (-2.5, 6.5)]);
        }
        Icon::Minimize => line(&[(-5.5, 0.0), (5.5, 0.0)]),
        Icon::Maximize => {
            let window = Rect::from_center_size(c, scale * vec2(10.5, 10.5));
            painter.rect_stroke(window, 2.0 * scale, stroke, egui::StrokeKind::Middle);
        }
        Icon::Restore => {
            let front = Rect::from_center_size(at(-1.5, 1.5), scale * vec2(8.5, 8.5));
            painter.rect_stroke(front, 2.0 * scale, stroke, egui::StrokeKind::Middle);
            line(&[(-2.5, -5.5), (4.5, -5.5), (5.5, -4.5), (5.5, 2.5)]);
        }
        Icon::Palette => {
            // Paleta de pintor: un círculo con una muesca abajo a la derecha.
            arc(0.0, 0.0, 8.0, 90.0, 235.0);
            arc(0.0, 0.0, 8.0, 235.0, 380.0);
            line(&[(7.5, 2.7), (6.0, 4.2), (2.4, 4.0), (1.2, 5.4), (1.4, 7.0), (0.0, 8.0)]);
            for (x, y) in [(-4.3, 0.8), (-2.4, -3.7), (2.4, -3.9)] {
                painter.circle_filled(at(x, y), 1.4 * scale, color);
            }
        }
        Icon::Equalizer => {
            for (x, y) in [(-6.0, 2.5), (0.0, -3.5), (6.0, 0.5)] {
                line(&[(x, -7.5), (x, 7.5)]);
                painter.circle_filled(at(x, y), 2.8 * scale, color);
            }
        }
        Icon::Settings => {
            // Engrane de ocho dientes.
            let tooth = std::f32::consts::TAU / 8.0;
            let points = (0..8).flat_map(|i| {
                [(-0.32, 6.0), (-0.2, 8.2), (0.2, 8.2), (0.32, 6.0)].map(|(turn, radius)| {
                    c + scale * radius * egui::Vec2::angled((i as f32 + turn) * tooth)
                })
            });
            painter.add(Shape::closed_line(points.collect(), stroke));
            painter.circle_stroke(c, 2.6 * scale, stroke);
        }
        Icon::Grid => {
            for (x, y) in [(-4.0, -4.0), (4.0, -4.0), (-4.0, 4.0), (4.0, 4.0)] {
                let cell = Rect::from_center_size(at(x, y), scale * vec2(5.5, 5.5));
                painter.rect_stroke(cell, scale, stroke, egui::StrokeKind::Middle);
            }
        }
        Icon::Rows => {
            for y in [-5.5, 0.0, 5.5] {
                painter.circle_filled(at(-6.5, y), 1.4 * scale, color);
                line(&[(-3.0, y), (7.5, y)]);
            }
        }
        Icon::Fullscreen => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                line(&[(2.5 * x, 7.0 * y), (7.0 * x, 7.0 * y), (7.0 * x, 2.5 * y)]);
            }
        }
    }
}

/// Lo que la música le hace a la interfaz en este cuadro.
#[derive(Clone, Copy, Default)]
pub struct Live {
    /// Altura de las barras de la canción que suena, de 0 a 1.
    bars: Option<[f32; 5]>,
    /// Fuerza del último golpe, de 0 a 1.
    pub pulse: f32,
}

impl Live {
    pub fn new(bands: &[f32], beat: f32) -> Self {
        // Los agudos casi no se mueven: las barras usan los graves y medios.
        let width = (bands.len() / 6).max(1);
        let mut groups = bands.chunks(width).map(|g| g.iter().copied().fold(0.0, f32::max));
        let bars = std::array::from_fn(|_| groups.next().unwrap_or(0.0));
        Self { bars: Some(bars), pulse: beat.clamp(0.0, 1.0) }
    }

    pub fn set(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(Id::unique("live"), self));
    }

    pub fn get(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp(Id::unique("live"))).unwrap_or_default()
    }
}

/// Marca de la canción que suena: barras que siguen el sonido.
pub fn paint_playing(ui: &Ui, c: Pos2, color: Color32) {
    let Some(bars) = Live::get(ui.ctx()).bars else {
        return paint_icon(ui.painter(), c, Icon::Wave, color);
    };
    for (i, level) in bars.into_iter().enumerate() {
        let size = vec2(2.5, 4.0 + 18.0 * level);
        let bar = Rect::from_center_size(c + vec2((i as f32 - 2.0) * 4.5, 0.0), size);
        ui.painter().rect_filled(bar, 1.2, color);
    }
}

pub fn describe(response: &Response, label: &str) {
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
}

fn paint_icon_button(ui: &Ui, response: &Response, icon: Icon, active: bool, p: &Palette) {
    if response.has_focus() {
        let stroke = Stroke::new(1.5, p.accent);
        ui.painter().circle_stroke(response.rect.center(), 15.0, stroke);
    }
    let color = if active {
        p.mark
    } else if response.hovered() {
        p.ink
    } else {
        p.muted
    };
    paint_icon(ui.painter(), response.rect.center(), icon, color);
}

/// Botón de icono con tooltip. `active` lo pinta con el acento.
pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str, active: bool, p: &Palette) -> Response {
    let (_, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    paint_icon_button(ui, &response, icon, active, p);
    describe(&response, label);
    response.on_hover_text(label)
}

/// Botón de play, liso y con el acento.
pub fn play_button(ui: &mut Ui, playing: bool, loading: bool, label: &str, p: &Palette) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
    let painter = ui.painter();
    let c = rect.center();
    let grow = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.12);
    if playing {
        // Halo que late con la música.
        let pulse = Live::get(ui.ctx()).pulse;
        painter.circle_filled(c, 21.0 + 8.0 * pulse, p.accent.gamma_multiply(0.4 * pulse));
    }
    painter.circle_filled(c, 20.0 + grow, p.accent);
    if loading {
        // Arco que gira mientras carga la canción.
        let start = ui.input(|i| i.time) as f32 * 5.0;
        let arc = (0..=14)
            .map(|i| c + 16.0 * egui::Vec2::angled(start + i as f32 * 0.12))
            .collect();
        painter.add(Shape::line(arc, Stroke::new(2.5, p.on_accent)));
    } else {
        paint_icon(painter, c, if playing { Icon::Pause } else { Icon::Play }, p.on_accent);
    }
    if response.has_focus() {
        painter.circle_stroke(c, 21.5, Stroke::new(1.5, p.ink));
    }
    describe(&response, label);
    response.on_hover_text(label)
}

/// Barra fina para posición y volumen. El control aparece al señalarla.
pub fn bar(
    ui: &Ui,
    rect: Rect,
    id: &str,
    value: &mut f32,
    max: f32,
    label: &str,
    p: &Palette,
) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    if let Some(pointer) = response.interact_pointer_pos() {
        *value = (pointer.x - rect.left()) / rect.width() * max;
        *value = value.clamp(0.0, max);
    }
    let active = response.hovered() || response.dragged();
    let t = ui.ctx().animate_bool_with_time(response.id, active, 0.12);
    let x = rect.left() + rect.width() * (*value / max);
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0 + t));
    ui.painter().rect_filled(track, 2.0, p.track);
    ui.painter().rect_filled(track.with_max_x(x), 2.0, p.accent);
    if t > 0.0 {
        ui.painter().circle_filled(pos2(x, rect.center().y), 6.0 * t, p.ink);
    }
    let shown = *value as f64;
    response.widget_info(|| WidgetInfo::slider(true, shown, label));
    response
}

/// Filtro en forma de píldora; la elegida va en amarillo.
pub fn chip(ui: &mut Ui, label: &str, selected: bool, p: &Palette) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_owned(), body(13.0), p.ink);
    let size = vec2(galley.size().x + 24.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let (fill, color) = match (selected, response.hovered()) {
        (true, _) => (p.accent, p.on_accent),
        (false, true) => (p.line, p.ink),
        (false, false) => (p.raised, p.ink),
    };
    ui.painter().rect_filled(rect, 15.0, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 15.0, Stroke::new(1.5, p.ink), egui::StrokeKind::Inside);
    }
    text_in(ui, rect, label, body(13.0), color, Align::Center);
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
    response.clicked()
}

/// Texto de una línea dentro de `rect`, recortado con puntos suspensivos.
pub fn text_in(ui: &Ui, rect: Rect, text: &str, font: FontId, color: Color32, align: Align) {
    if rect.width() < 8.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.painter().layout_job(job);
    let x = match align {
        Align::Min => rect.left(),
        Align::Center => rect.center().x - galley.size().x / 2.0,
        Align::Max => rect.right() - galley.size().x,
    };
    let y = rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(pos2(x, y), galley, color);
}

/// Botón que cambia entre filas y cuadrícula. Devuelve si se usó.
pub fn grid_toggle(ui: &mut Ui, grid: &mut bool, p: &Palette) -> bool {
    let (icon, label) =
        if *grid { (Icon::Rows, "Ver en filas") } else { (Icon::Grid, "Ver en cuadrícula") };
    let clicked = icon_button(ui, icon, label, false, p).clicked();
    *grid ^= clicked;
    clicked
}

/// Acción secundaria de una fila, visible al señalarla, a `inset` de su borde.
pub fn row_action(
    ui: &Ui,
    row: &Response,
    inset: f32,
    icon: Icon,
    label: &str,
    p: &Palette,
) -> bool {
    action_at(ui, row, row.rect.right_center() - vec2(inset, 0.0), icon, label, p)
}

/// Lo mismo, en cualquier punto de una fila o tarjeta.
pub fn action_at(
    ui: &Ui,
    row: &Response,
    center: Pos2,
    icon: Icon,
    label: &str,
    p: &Palette,
) -> bool {
    if !row.contains_pointer() {
        return false;
    }
    let rect = Rect::from_center_size(center, vec2(30.0, 30.0));
    let response = ui.interact(rect, row.id.with(label), Sense::click());
    // Tapa el texto que quede debajo.
    ui.painter().rect_filled(rect, 6.0, p.raised);
    paint_icon_button(ui, &response, icon, response.hovered(), p);
    describe(&response, label);
    response.on_hover_text(label).clicked()
}

/// Lista larga de filas de la misma altura: solo dibuja las visibles.
pub fn scroll_rows(
    ui: &mut Ui,
    id: &str,
    height: f32,
    count: usize,
    mut add_row: impl FnMut(&mut Ui, usize),
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink(false)
            .show_rows(ui, height, count, |ui, range| {
                for i in range {
                    add_row(ui, i);
                }
            });
    });
}

/// Separación entre tarjetas, y alto de sus dos líneas de texto.
pub const CARD_GAP: f32 = 12.0;
pub const CAPTION: f32 = 42.0;

/// Columnas que caben en ese ancho, de `min` o más, y lo que mide cada una.
pub fn grid_cells(width: f32, min: f32) -> (usize, f32) {
    let columns = ((width + CARD_GAP) / (min + CARD_GAP)).floor().max(2.0);
    (columns as usize, (width - CARD_GAP * (columns - 1.0)) / columns)
}

/// Cuadrícula larga de tarjetas: solo dibuja las visibles. `add_card` recibe el
/// índice y el ancho de la tarjeta.
pub fn scroll_grid(
    ui: &mut Ui,
    id: &str,
    min: f32,
    count: usize,
    mut add_card: impl FnMut(&mut Ui, usize, f32),
) {
    // Lugar para la barra de desplazamiento.
    let (columns, cell) = grid_cells(ui.available_width() - 12.0, min);
    let height = cell + CAPTION + CARD_GAP;
    scroll_rows(ui, &format!("{id}-grid"), height, count.div_ceil(columns), |ui, row| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = CARD_GAP;
            ui.set_height(height);
            for i in (row * columns..count).take(columns) {
                add_card(ui, i, cell);
            }
        });
    });
}

/// Aire entre el borde de un menú y sus opciones. El redondeo de las opciones
/// es el del menú menos este margen, para que las curvas sean paralelas.
const MENU_MARGIN: u8 = 6;
const MENU_RADIUS: u8 = 12;
const ITEM_RADIUS: u8 = MENU_RADIUS - MENU_MARGIN;
/// Sangría del texto de las opciones.
const ITEM_INDENT: f32 = 10.0;

/// Muestra un menú con el estilo de la app. `width` es el ancho de las opciones.
pub fn menu(popup: Popup, width: f32, p: &Palette, add: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::new()
        .fill(p.menu)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(MENU_RADIUS)
        .inner_margin(MENU_MARGIN as i8)
        .shadow(menu_shadow(p));
    popup.frame(frame).show(|ui| {
        ui.set_width(width);
        // El menú usa los colores de la zona que lo abrió.
        *ui.visuals_mut() = visuals(p);
        ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
            state.corner_radius = ITEM_RADIUS.into();
        }
        add(ui);
    });
}

fn menu_shadow(p: &Palette) -> egui::Shadow {
    egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: p.track.gamma_multiply(0.35) }
}

/// Alto de una opción de menú.
const ITEM_HEIGHT: f32 = 34.0;
/// Ancho de los submenús.
const SUBMENU_WIDTH: f32 = 190.0;

/// Lo que va antes del texto de una opción.
#[derive(Clone, Copy)]
pub enum Lead {
    None,
    Icon(Icon),
    /// Muestra de un tema: fondo y acento.
    Swatch(Color32, Color32),
}

/// Fondo de la opción y su marca a la izquierda. Devuelve dónde va el texto.
fn menu_row(ui: &Ui, rect: Rect, lit: bool, lead: Lead, color: Color32, p: &Palette) -> Rect {
    if lit {
        ui.painter().rect_filled(rect, ITEM_RADIUS, p.raised);
    }
    let mut text = rect.shrink2(vec2(ITEM_INDENT, 0.0));
    let spot = pos2(text.left() + 9.0, text.center().y);
    match lead {
        Lead::None => {}
        Lead::Icon(icon) => paint_icon_scaled(ui.painter(), spot, icon, color, 0.85),
        Lead::Swatch(fill, accent) => {
            ui.painter().circle_filled(spot, 8.0, fill);
            ui.painter().circle_stroke(spot, 8.0, Stroke::new(1.0, p.line));
            ui.painter().circle_filled(spot + vec2(3.0, 3.0), 3.5, accent);
        }
    }
    if !matches!(lead, Lead::None) {
        text.min.x += 28.0;
    }
    text
}

/// Opción de un menú. La elegida lleva el color de lo activo y una marca.
pub fn menu_item(ui: &mut Ui, label: &str, selected: bool, p: &Palette) -> bool {
    menu_item_with(ui, Lead::None, label, selected, p)
}

/// Opción con icono o muestra de color a la izquierda.
pub fn menu_item_with(ui: &mut Ui, lead: Lead, label: &str, selected: bool, p: &Palette) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ITEM_HEIGHT), Sense::click());
    let color = if selected { p.mark } else { p.ink };
    let lit = response.hovered() || response.has_focus();
    let mut text = menu_row(ui, rect, lit, lead, color, p);
    if selected {
        let c = text.right_center() - vec2(6.0, 0.0);
        let check = vec![c + vec2(-5.0, 0.0), c + vec2(-1.5, 3.5), c + vec2(5.0, -4.0)];
        ui.painter().add(Shape::line(check, Stroke::new(1.8, color)));
        text.max.x -= 20.0;
    }
    text_in(ui, text, label, body(13.5), color, Align::Min);
    response.widget_info(|| WidgetInfo::selected(Role::MenuItemRadio, true, selected, label));
    response.clicked()
}

/// Opción que se prende y se apaga, con un interruptor a la derecha: no se
/// confunde con elegir una de varias.
pub fn menu_toggle(ui: &mut Ui, lead: Lead, label: &str, on: bool, p: &Palette) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ITEM_HEIGHT), Sense::click());
    let lit = response.hovered() || response.has_focus();
    let mut text = menu_row(ui, rect, lit, lead, p.ink, p);
    let t = ui.ctx().animate_bool_with_time(response.id, on, 0.12);
    let track = Rect::from_center_size(text.right_center() - vec2(14.0, 0.0), vec2(28.0, 16.0));
    let fill = if on { p.accent } else { p.line };
    ui.painter().rect_filled(track, 8.0, fill);
    let knob = pos2(egui::lerp(track.left() + 8.0..=track.right() - 8.0, t), track.center().y);
    ui.painter().circle_filled(knob, 6.0, if on { p.on_accent } else { p.muted });
    text.max.x = track.left() - 8.0;
    text_in(ui, text, label, body(13.5), p.ink, Align::Min);
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, label));
    response.clicked()
}

/// Opción que abre otro menú a un lado. Va marcada si algo de dentro está
/// activo.
pub fn menu_group(
    ui: &mut Ui,
    label: &str,
    has_active: bool,
    p: &Palette,
    add: impl FnOnce(&mut Ui),
) {
    menu_group_with(ui, Lead::None, label, "", has_active, p, add);
}

/// Submenú con icono y, a la derecha, lo elegido dentro: se lee sin abrirlo.
pub fn menu_group_with(
    ui: &mut Ui,
    lead: Lead,
    label: &str,
    value: &str,
    has_active: bool,
    p: &Palette,
    add: impl FnOnce(&mut Ui),
) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ITEM_HEIGHT), Sense::click());
    // El submenú se pinta aparte y no hereda el estilo del menú.
    let mut menu_visuals = visuals(p);
    menu_visuals.popup_shadow = menu_shadow(p);
    let widgets = &mut menu_visuals.widgets;
    for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
        state.corner_radius = ITEM_RADIUS.into();
    }
    let style = move |style: &mut egui::Style| {
        style.visuals = menu_visuals.clone();
        style.spacing.menu_margin = egui::Margin::same(MENU_MARGIN as i8);
        style.spacing.item_spacing = vec2(6.0, 2.0);
    };
    // Sigue abierto al elegir, igual que el menú del que sale.
    let config = MenuConfig::new()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .style(egui::style::StyleModifier::new(style));
    let open = SubMenu::new()
        .config(config)
        .show(ui, &response, |ui| {
            ui.set_width(SUBMENU_WIDTH);
            add(ui);
        })
        .is_some();
    let color = if has_active { p.mark } else { p.ink };
    let lit = open || response.hovered() || response.has_focus();
    let mut text = menu_row(ui, rect, lit, lead, color, p);
    let arrow = Rect::from_center_size(text.right_center() - vec2(6.0, 0.0), vec2(14.0, 14.0));
    ui.painter().add(SubMenuButton::arrow_shape(arrow, p.muted));
    text.max.x = arrow.left() - 6.0;
    if !value.is_empty() {
        // El valor cede espacio al nombre, que es lo que se busca.
        let galley = ui.painter().layout_no_wrap(label.to_owned(), body(13.5), color);
        let room = (text.width() - galley.size().x - 12.0).max(0.0);
        let place = text.with_min_x(text.right() - room);
        text_in(ui, place, value, body(12.5), p.muted, Align::Max);
        text.max.x = place.left();
    }
    text_in(ui, text, label, body(13.5), color, Align::Min);
    describe(&response, label);
}

pub fn menu_line(ui: &mut Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    let line = rect.shrink2(vec2(ITEM_INDENT, 0.0));
    ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, p.line));
}

/// Texto informativo de un menú, alineado con las opciones.
pub fn menu_note(ui: &mut Ui, text: &str, p: &Palette) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(ITEM_INDENT as i8, 6))
        .show(ui, |ui| ui.add(egui::Label::new(egui::RichText::new(text).color(p.muted)).wrap()));
}

/// Título de una parte de un menú: chico y en mayúsculas, para que no se
/// confunda con una opción.
pub fn menu_heading(ui: &mut Ui, text: &str, p: &Palette) {
    egui::Frame::new().inner_margin(egui::Margin { left: ITEM_INDENT as i8, right: 0, top: 6, bottom: 2 }).show(ui, |ui| {
        ui.label(egui::RichText::new(text.to_uppercase()).font(body(11.0)).color(p.muted));
    });
}

/// Mensaje centrado para vistas vacías.
pub fn empty(ui: &mut Ui, text: &str, p: &Palette) {
    ui.add_space(32.0);
    ui.vertical_centered(|ui| ui.colored_label(p.muted, text));
}

pub fn fmt_time(secs: f32) -> String {
    let total = secs.max(0.0) as u32;
    format!("{}:{:02}", total / 60, total % 60)
}
