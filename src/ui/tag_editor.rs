//! Formulario para cambiar las etiquetas de uno o varios archivos locales:
//! título, artista, álbum, año, género, número de pista y portada.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, vec2, Id, Key, Ui};

use super::theme::{body, display, visuals, Palette};
use crate::app::{song_count, RnrApp};
use crate::art;
use crate::online::{self, Hit};
use crate::song::Song;
use crate::tags::{self, CoverEdit, TagEdit, TagFields};
use crate::text;

/// Lado de la portada en el formulario.
const COVER: f32 = 132.0;
/// Fila de un resultado y su miniatura.
const HIT_ROW: f32 = 52.0;
const HIT_THUMB: f32 = 44.0;
/// Alto máximo de la lista de resultados: el modal no crece más.
const HITS_HEIGHT: f32 = 240.0;

#[derive(Clone, Copy, PartialEq)]
enum Which {
    Title,
    Artist,
    AlbumArtist,
    Album,
    Year,
    Genre,
    Track,
}

struct Field {
    key: Which,
    label: &'static str,
    text: String,
    original: String,
    /// Los archivos traen valores distintos: se deja vacío y solo se escribe
    /// si se cambia.
    mixed: bool,
}

impl Field {
    fn changed(&self) -> Option<String> {
        (self.text.trim() != self.original.trim()).then(|| self.text.trim().to_owned())
    }
}

enum Cover {
    Keep,
    Replace(Vec<u8>, egui::TextureHandle),
    Remove,
}

pub struct TagForm {
    paths: Vec<String>,
    /// Portada actual, como la conoce la caché.
    art: Option<String>,
    fields: Vec<Field>,
    cover: Cover,
    error: Option<String>,
    search: Option<Search>,
}

/// Búsqueda en internet abierta dentro del formulario.
struct Search {
    query: String,
    /// Álbumes si se editan varias canciones; si no, canciones.
    albums: bool,
    pending: Option<Receiver<Result<Vec<Hit>, String>>>,
    hits: Option<Vec<Hit>>,
    error: Option<String>,
    cover: Option<Receiver<Result<Vec<u8>, String>>>,
}

impl Search {
    fn start(&mut self) {
        let (tx, rx) = mpsc::channel();
        let (query, albums) = (self.query.clone(), self.albums);
        std::thread::spawn(move || {
            let _ = tx.send(online::search(&query, albums).map_err(|e| format!("No se pudo buscar: {e}")));
        });
        self.pending = Some(rx);
        self.error = None;
    }
}

impl TagForm {
    fn text(&self, key: Which) -> &str {
        self.fields.iter().find(|f| f.key == key).map_or("", |f| f.text.trim())
    }

    fn open_search(&mut self) {
        let albums = self.paths.len() > 1;
        let query = if albums {
            let artist = match self.text(Which::AlbumArtist) {
                "" => self.text(Which::Artist),
                a => a,
            };
            format!("{artist} {}", self.text(Which::Album))
        } else {
            format!("{} {}", self.text(Which::Artist), self.text(Which::Title))
        };
        let mut search =
            Search { query: query.trim().to_owned(), albums, pending: None, hits: None, error: None, cover: None };
        if !search.query.is_empty() {
            search.start();
        }
        self.search = Some(search);
    }

    /// Llena los campos con el resultado; lo vacío no borra lo que había.
    fn apply(&mut self, hit: &Hit) {
        let year = hit.year.map(|y| y.to_string()).unwrap_or_default();
        let track = hit.track.map(|t| t.to_string()).unwrap_or_default();
        for field in &mut self.fields {
            let value = match field.key {
                Which::Title => &hit.title,
                Which::Artist => &hit.artist,
                Which::AlbumArtist => &hit.album_artist,
                Which::Album => &hit.album,
                Which::Year => &year,
                Which::Genre => &hit.genre,
                Which::Track => &track,
            };
            if !value.is_empty() {
                field.text = value.clone();
            }
        }
        if let Some(search) = &mut self.search
            && !hit.art.is_empty()
        {
            let (tx, rx) = mpsc::channel();
            let url = hit.art.clone();
            std::thread::spawn(move || {
                let _ = tx.send(online::download_cover(&url).map_err(|e| format!("No se pudo bajar la portada: {e}")));
            });
            search.cover = Some(rx);
        }
    }

    /// Recibe lo que terminó en segundo plano. Devuelve si falta algo.
    fn poll(&mut self, ctx: &egui::Context) -> bool {
        let Some(search) = &mut self.search else {
            return false;
        };
        if let Some(result) = search.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            search.pending = None;
            match result {
                Ok(hits) => search.hits = Some(hits),
                Err(err) => search.error = Some(err),
            }
        }
        if let Some(result) = search.cover.as_ref().and_then(|rx| rx.try_recv().ok()) {
            search.cover = None;
            match result.and_then(|bytes| cover_from(ctx, bytes)) {
                Ok(cover) => self.cover = cover,
                Err(err) => search.error = Some(err),
            }
        }
        let search = self.search.as_ref().unwrap();
        search.pending.is_some() || search.cover.is_some()
    }
}

impl RnrApp {
    /// Abre el formulario para estos archivos; ignora los de Spotify.
    pub(crate) fn edit_tags(&mut self, songs: Vec<Song>) {
        let mut local: Vec<&Song> = songs.iter().filter(|s| !s.is_spotify()).collect();
        local.dedup_by(|a, b| a.id == b.id);
        let Some(first) = local.first() else {
            return;
        };
        let read: Vec<TagFields> = local.iter().map(|s| tags::read(Path::new(&s.id))).collect();
        let many = read.len() > 1;
        let pick = |get: fn(&TagFields) -> &String| {
            let value = get(&read[0]);
            let same = read.iter().all(|t| get(t) == value);
            (if same { value.clone() } else { String::new() }, !same)
        };
        let mut fields = Vec::new();
        let mut add = |key, label, get: fn(&TagFields) -> &String| {
            let (text, mixed) = pick(get);
            fields.push(Field { key, label, original: text.clone(), text, mixed });
        };
        // Un mismo título o número para todas no tiene sentido.
        if !many {
            add(Which::Title, "Título", |t| &t.title);
        }
        add(Which::Artist, "Artista", |t| &t.artist);
        add(Which::AlbumArtist, "Artista del álbum", |t| &t.album_artist);
        add(Which::Album, "Álbum", |t| &t.album);
        add(Which::Year, "Año", |t| &t.year);
        add(Which::Genre, "Género", |t| &t.genre);
        if !many {
            add(Which::Track, "Nº de pista", |t| &t.track);
        }
        self.editing = Some(TagForm {
            paths: local.iter().map(|s| s.id.clone()).collect(),
            art: first.art.clone(),
            fields,
            cover: Cover::Keep,
            error: None,
            search: None,
        });
    }

    pub(super) fn draw_tag_editor(&mut self, ui: &Ui, p: &Palette) {
        let Some(mut form) = self.editing.take() else {
            return;
        };
        let frame = egui::Frame::new()
            .fill(p.menu)
            .stroke(egui::Stroke::new(1.0, p.line))
            .corner_radius(12)
            .inner_margin(16);
        if form.poll(ui.ctx()) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        let mut save = false;
        let mut cancel = false;
        let mut chosen: Option<Hit> = None;
        let current = match &form.cover {
            Cover::Keep => form.art.as_deref().and_then(|key| self.art.get_large(key)),
            Cover::Replace(_, texture) => Some(texture.clone()),
            Cover::Remove => None,
        };
        egui::Modal::new(Id::unique("tag-editor")).frame(frame).show(ui.ctx(), |ui| {
            ui.set_width(500.0);
            *ui.visuals_mut() = visuals(p);
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let title = match form.paths.len() {
                1 => "Editar información".to_owned(),
                n => format!("Editar {}", song_count(n)),
            };
            ui.label(egui::RichText::new(title).font(display(17.0)).color(p.mark));
            if form.paths.len() == 1 {
                let name = Path::new(&form.paths[0]).file_name().unwrap_or_default().to_string_lossy();
                ui.label(egui::RichText::new(name).font(body(12.0)).color(p.muted));
            } else {
                let note = "Los campos con \"Varios\" se dejan como están si no los cambias.";
                ui.label(egui::RichText::new(note).font(body(12.0)).color(p.muted));
            }
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(COVER);
                    cover_box(ui, current.as_ref(), p);
                    ui.horizontal(|ui| {
                        if ui.button("Cambiar…").clicked() {
                            match choose_cover(ui.ctx()) {
                                Some(Ok(cover)) => form.cover = cover,
                                Some(Err(err)) => form.error = Some(err),
                                None => {}
                            }
                        }
                        if !matches!(form.cover, Cover::Remove) && ui.button("Quitar").clicked() {
                            form.cover = Cover::Remove;
                        }
                    });
                    if !matches!(form.cover, Cover::Keep) && ui.small_button("Deshacer").clicked() {
                        form.cover = Cover::Keep;
                    }
                    if form.search.is_none() && ui.button("Buscar en internet").clicked() {
                        form.open_search();
                    }
                });
                ui.add_space(6.0);
                egui::Grid::new("tag-fields").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                    for field in &mut form.fields {
                        ui.label(egui::RichText::new(field.label).color(p.muted));
                        let hint = if field.mixed { "Varios" } else { "" };
                        let edit = egui::TextEdit::singleline(&mut field.text)
                            .hint_text(hint)
                            .margin(egui::Margin::symmetric(10, 6))
                            .desired_width(ui.available_width());
                        let response = ui.add(edit);
                        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            save = true;
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some(search) = &mut form.search {
                ui.add_space(8.0);
                chosen = draw_search(ui, search, &mut self.art, p);
            }
            if let Some(error) = &form.error {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(error).color(p.danger));
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let text = egui::RichText::new("Guardar").color(p.on_accent);
                if ui.add(egui::Button::new(text).fill(p.accent).min_size(vec2(90.0, 30.0))).clicked() {
                    save = true;
                }
                if ui.add(egui::Button::new(text::CANCEL).min_size(vec2(90.0, 30.0))).clicked() {
                    cancel = true;
                }
            });
            // Un clic afuera no debe perder lo escrito: solo Esc o Cancelar.
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                cancel = true;
            }
        });
        if let Some(hit) = chosen {
            form.apply(&hit);
        }
        if cancel {
            return;
        }
        if save {
            match build_edit(&form) {
                Err(err) => form.error = Some(err),
                Ok(edit) if edit.is_empty() => return,
                Ok(edit) => {
                    let failed = self.save_tags(&form.paths, &edit);
                    let total = form.paths.len();
                    if failed.is_empty() {
                        let text = if total == 1 {
                            "Información guardada.".to_owned()
                        } else {
                            format!("{} actualizadas.", song_count(total))
                        };
                        self.notify(text);
                        return;
                    }
                    let reason = &failed[0].1;
                    if failed.len() == total {
                        form.error = Some(format!("No se pudo guardar: {reason}"));
                    } else {
                        self.notify(format!(
                            "Se guardaron {} de {total}. Las demás no se pudieron escribir: {reason}",
                            total - failed.len()
                        ));
                        return;
                    }
                }
            }
        }
        self.editing = Some(form);
    }
}

fn cover_box(ui: &mut Ui, texture: Option<&egui::TextureHandle>, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(COVER, COVER), egui::Sense::hover());
    match texture {
        Some(texture) => egui::Image::new(texture).corner_radius(8).paint_at(ui, rect),
        None => {
            ui.painter().rect_filled(rect, 8, p.raised);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Sin portada",
                body(12.0),
                p.muted,
            );
        }
    }
}

/// Pide una imagen. `None` si se canceló.
fn choose_cover(ctx: &egui::Context) -> Option<Result<Cover, String>> {
    let path = rfd::FileDialog::new()
        .set_title("Elegir portada")
        .add_filter("Imagen", &["png", "jpg", "jpeg"])
        .pick_file()?;
    let result = std::fs::read(&path).map_err(|e| format!("No se pudo leer la imagen: {e}")).and_then(|bytes| {
        let bytes = online::normalize_cover(&bytes).ok_or("El archivo no es una imagen válida.")?;
        cover_from(ctx, bytes)
    });
    Some(result)
}

/// Portada ya normalizada, con su vista previa.
fn cover_from(ctx: &egui::Context, bytes: Vec<u8>) -> Result<Cover, String> {
    let image = art::scale(&bytes, COVER as u32 * 2).ok_or("La portada no es una imagen válida.")?;
    let texture = ctx.load_texture("tag-editor-cover", image, egui::TextureOptions::LINEAR);
    Ok(Cover::Replace(bytes, texture))
}

/// Campo de búsqueda y resultados. Devuelve el que se eligió.
fn draw_search(ui: &mut Ui, search: &mut Search, art: &mut art::ArtCache, p: &Palette) -> Option<Hit> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        let field = egui::TextEdit::singleline(&mut search.query)
            .hint_text(if search.albums { "Artista y álbum" } else { "Artista y canción" })
            .margin(egui::Margin::symmetric(10, 6))
            .desired_width(ui.available_width() - 90.0 - 8.0);
        let field = ui.add(field);
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let busy = search.pending.is_some();
        let button = ui.add_enabled(!busy, egui::Button::new("Buscar").min_size(vec2(90.0, field.rect.height())));
        if (enter || button.clicked()) && !busy && !search.query.trim().is_empty() {
            search.start();
        }
    });
    let note = |ui: &mut Ui, text: &str, color| {
        ui.label(egui::RichText::new(text).font(body(12.0)).color(color));
    };
    if search.pending.is_some() {
        note(ui, "Buscando…", p.muted);
    } else if search.cover.is_some() {
        note(ui, "Descargando portada…", p.muted);
    }
    if let Some(error) = &search.error {
        note(ui, error, p.danger);
    }
    let Some(hits) = &search.hits else {
        return None;
    };
    if hits.is_empty() {
        note(ui, "Sin resultados.", p.muted);
        return None;
    }
    egui::ScrollArea::vertical().max_height(HITS_HEIGHT).show(ui, |ui| {
        for hit in hits {
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), HIT_ROW), egui::Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, 6, p.raised);
            }
            let thumb = egui::Rect::from_min_size(
                rect.left_top() + vec2(4.0, (HIT_ROW - HIT_THUMB) / 2.0),
                vec2(HIT_THUMB, HIT_THUMB),
            );
            match art.get(&hit.thumb) {
                Some(texture) => egui::Image::new(&texture).corner_radius(6).paint_at(ui, thumb),
                None => {
                    ui.painter().rect_filled(thumb, 6, p.raised);
                }
            }
            let left = thumb.right() + 10.0;
            let width = rect.right() - left - 6.0;
            let line = |ui: &Ui, text: &str, y: f32, size: f32, color| {
                let galley = ui.painter().layout(text.to_owned(), body(size), color, width);
                ui.painter().galley(egui::pos2(left, y), galley, color);
            };
            let title = if search.albums || hit.title.is_empty() { &hit.album } else { &hit.title };
            let mut detail = vec![hit.artist.clone()];
            if !search.albums && !hit.album.is_empty() {
                detail.push(hit.album.clone());
            }
            if let Some(year) = hit.year {
                detail.push(year.to_string());
            }
            line(ui, title, rect.top() + 8.0, 14.0, p.ink);
            line(ui, &detail.join(" · "), rect.top() + 28.0, 12.0, p.muted);
            if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                chosen = Some(hit.clone());
            }
        }
    });
    chosen
}

/// Solo lo que cambió. Año y pista deben ser números.
fn build_edit(form: &TagForm) -> Result<TagEdit, String> {
    let mut edit = TagEdit::default();
    for field in &form.fields {
        let Some(value) = field.changed() else {
            continue;
        };
        let number = |name: &str| -> Result<Option<u32>, String> {
            if value.is_empty() {
                return Ok(None);
            }
            value.parse::<u32>().map(Some).map_err(|_| format!("{name} debe ser un número."))
        };
        match field.key {
            Which::Title => edit.title = Some(value.clone()),
            Which::Artist => edit.artist = Some(value.clone()),
            Which::AlbumArtist => edit.album_artist = Some(value.clone()),
            Which::Album => edit.album = Some(value.clone()),
            Which::Genre => edit.genre = Some(value.clone()),
            Which::Year => {
                let year = number("El año")?;
                if year.is_some_and(|y| y > 9999) {
                    return Err("El año no es válido.".into());
                }
                edit.year = Some(year);
            }
            Which::Track => edit.track = Some(number("El número de pista")?),
        }
    }
    edit.cover = match &form.cover {
        Cover::Keep => None,
        Cover::Replace(bytes, _) => Some(CoverEdit::Replace(bytes.clone())),
        Cover::Remove => Some(CoverEdit::Remove),
    };
    Ok(edit)
}
