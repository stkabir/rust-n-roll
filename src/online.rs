//! Portadas y etiquetas desde internet: iTunes Search, Deezer y MusicBrainz con
//! el Cover Art Archive, todas sin cuenta ni clave.
//!
//! Toda portada que se guarda en un archivo pasa por `normalize_cover`: queda
//! cuadrada, recortada al centro y de `COVER` píxeles por lado.

use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::Duration;

use image::codecs::jpeg::JpegEncoder;

use crate::art;
use crate::song::{fold, Group};
use crate::tags::{self, CoverEdit, TagEdit};

const SEARCH: &str = "https://itunes.apple.com/search";
const UA: &str = concat!("rust-n-roll/", env!("CARGO_PKG_VERSION"), " (+https://github.com/stkabir/rust-n-roll)");
/// Lado de la portada que se guarda en los archivos.
pub const COVER: u32 = 1000;
/// Una portada no debería pesar más que esto.
const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// iTunes acepta unas 20 búsquedas por minuto.
const PAUSE: Duration = Duration::from_secs(3);

/// Un resultado de la búsqueda.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hit {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: Option<u32>,
    pub track: Option<u32>,
    /// Miniatura de 100 px, para la lista.
    pub thumb: String,
    /// La misma portada en `COVER` px.
    pub art: String,
}

#[derive(serde::Deserialize)]
struct Reply {
    #[serde(default)]
    results: Vec<Raw>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    track_name: Option<String>,
    artist_name: Option<String>,
    collection_name: Option<String>,
    collection_artist_name: Option<String>,
    primary_genre_name: Option<String>,
    release_date: Option<String>,
    track_number: Option<u32>,
    artwork_url100: Option<String>,
}

impl From<Raw> for Hit {
    fn from(raw: Raw) -> Self {
        let artist = raw.artist_name.unwrap_or_default();
        let thumb = raw.artwork_url100.unwrap_or_default();
        Hit {
            title: raw.track_name.unwrap_or_default(),
            album_artist: raw.collection_artist_name.unwrap_or_else(|| artist.clone()),
            artist,
            album: raw.collection_name.unwrap_or_default(),
            genre: raw.primary_genre_name.unwrap_or_default(),
            year: raw.release_date.as_deref().and_then(|d| d.get(..4)).and_then(|y| y.parse().ok()),
            track: raw.track_number,
            art: thumb.replace("100x100bb", &format!("{COVER}x{COVER}bb")),
            thumb,
        }
    }
}

fn hits(reply: Reply) -> Vec<Hit> {
    reply.results.into_iter().map(Hit::from).collect()
}

/// Dónde se busca, en el orden en que se prefiere.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    ITunes,
    Deezer,
    MusicBrainz,
}

const SOURCES: [Source; 3] = [Source::ITunes, Source::Deezer, Source::MusicBrainz];

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::ITunes => "iTunes",
            Source::Deezer => "Deezer",
            Source::MusicBrainz => "MusicBrainz",
        }
    }

    fn search(self, term: &str, albums: bool) -> anyhow::Result<Vec<Hit>> {
        let result = match self {
            Source::ITunes => search_itunes(term, albums),
            Source::Deezer => search_deezer(term, albums),
            Source::MusicBrainz => search_musicbrainz(term, albums),
        };
        result.map_err(|err| err.context(self.name()))
    }
}

fn get(url: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    ureq::get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .header("User-Agent", UA)
}

/// Busca canciones o, con `albums`, álbumes, en todas las fuentes a la vez.
/// Junta los resultados sin repetir; solo falla si fallan todas.
pub fn search(term: &str, albums: bool) -> anyhow::Result<Vec<Hit>> {
    let term = term.trim();
    let replies: Vec<anyhow::Result<Vec<Hit>>> = std::thread::scope(|scope| {
        let jobs: Vec<_> =
            SOURCES.iter().map(|&source| scope.spawn(move || source.search(term, albums))).collect();
        jobs.into_iter()
            .map(|job| job.join().unwrap_or_else(|_| Err(anyhow::anyhow!("la búsqueda se detuvo"))))
            .collect()
    });
    let mut all = Vec::new();
    let mut last_error = None;
    let mut answered = false;
    for reply in replies {
        match reply {
            Ok(hits) => {
                answered = true;
                all.extend(hits);
            }
            Err(err) => {
                log::warn!("Búsqueda en línea: {err:#}");
                last_error = Some(err);
            }
        }
    }
    match last_error {
        Some(err) if !answered => Err(err),
        _ => Ok(dedup(all)),
    }
}

/// Quita los repetidos: misma canción, mismo álbum y mismo artista.
fn dedup(hits: Vec<Hit>) -> Vec<Hit> {
    let mut seen = std::collections::HashSet::new();
    hits.into_iter()
        .filter(|h| seen.insert((fold(h.title.trim()), fold(h.album.trim()), fold(h.artist.trim()))))
        .collect()
}

fn search_itunes(term: &str, albums: bool) -> anyhow::Result<Vec<Hit>> {
    let entity = if albums { "album" } else { "song" };
    let mut response = get(SEARCH)
        .query("term", term)
        .query("media", "music")
        .query("entity", entity)
        .query("limit", "12")
        .call()?;
    Ok(hits(response.body_mut().read_json()?))
}

#[derive(serde::Deserialize)]
struct DeezerReply {
    #[serde(default)]
    data: Vec<DeezerItem>,
}

#[derive(serde::Deserialize, Default)]
struct DeezerItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    artist: DeezerName,
    /// Solo en canciones.
    album: Option<DeezerAlbum>,
    /// Solo en álbumes.
    #[serde(default)]
    cover_medium: String,
    #[serde(default)]
    cover_xl: String,
}

#[derive(serde::Deserialize, Default)]
struct DeezerName {
    #[serde(default)]
    name: String,
}

#[derive(serde::Deserialize, Default)]
struct DeezerAlbum {
    #[serde(default)]
    title: String,
    #[serde(default)]
    cover_medium: String,
    #[serde(default)]
    cover_xl: String,
}

fn deezer_hits(reply: DeezerReply, albums: bool) -> Vec<Hit> {
    reply
        .data
        .into_iter()
        .map(|item| {
            let artist = item.artist.name;
            let base = Hit { album_artist: artist.clone(), artist, ..Default::default() };
            match item.album {
                Some(album) if !albums => Hit {
                    title: item.title,
                    album: album.title,
                    thumb: album.cover_medium,
                    art: album.cover_xl,
                    ..base
                },
                _ => Hit { album: item.title, thumb: item.cover_medium, art: item.cover_xl, ..base },
            }
        })
        .collect()
}

fn search_deezer(term: &str, albums: bool) -> anyhow::Result<Vec<Hit>> {
    let url = if albums { "https://api.deezer.com/search/album" } else { "https://api.deezer.com/search" };
    let mut response = get(url).query("q", term).query("limit", "12").call()?;
    Ok(deezer_hits(response.body_mut().read_json()?, albums))
}

#[derive(serde::Deserialize)]
struct MbReply {
    #[serde(default, rename = "release-groups")]
    groups: Vec<MbGroup>,
    #[serde(default)]
    recordings: Vec<MbRecording>,
}

#[derive(serde::Deserialize)]
struct MbGroup {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default, rename = "first-release-date")]
    date: String,
    #[serde(default, rename = "artist-credit")]
    credit: Vec<MbCredit>,
}

#[derive(serde::Deserialize)]
struct MbRecording {
    #[serde(default)]
    title: String,
    #[serde(default, rename = "artist-credit")]
    credit: Vec<MbCredit>,
    #[serde(default)]
    releases: Vec<MbRelease>,
}

#[derive(serde::Deserialize)]
struct MbRelease {
    #[serde(default)]
    title: String,
    #[serde(default)]
    date: String,
    #[serde(rename = "release-group")]
    group: Option<MbGroupId>,
}

#[derive(serde::Deserialize)]
struct MbGroupId {
    id: String,
}

#[derive(serde::Deserialize)]
struct MbCredit {
    #[serde(default)]
    name: String,
    #[serde(default)]
    joinphrase: String,
}

fn mb_artist(credit: &[MbCredit]) -> String {
    credit.iter().map(|c| format!("{}{}", c.name, c.joinphrase)).collect::<String>().trim().to_owned()
}

fn mb_year(date: &str) -> Option<u32> {
    date.get(..4).and_then(|y| y.parse().ok())
}

/// Portada de un álbum de MusicBrainz, en el Cover Art Archive.
fn caa(group: &str, size: u32) -> String {
    format!("https://coverartarchive.org/release-group/{group}/front-{size}")
}

fn mb_hits(reply: MbReply) -> Vec<Hit> {
    let groups = reply.groups.into_iter().map(|g| {
        let artist = mb_artist(&g.credit);
        Hit {
            album: g.title,
            album_artist: artist.clone(),
            artist,
            year: mb_year(&g.date),
            thumb: caa(&g.id, 250),
            art: caa(&g.id, 1200),
            ..Default::default()
        }
    });
    let recordings = reply.recordings.into_iter().filter_map(|r| {
        let release = r.releases.into_iter().find(|rel| rel.group.is_some())?;
        let group = release.group?.id;
        let artist = mb_artist(&r.credit);
        Some(Hit {
            title: r.title,
            album: release.title,
            album_artist: artist.clone(),
            artist,
            year: mb_year(&release.date),
            thumb: caa(&group, 250),
            art: caa(&group, 1200),
            ..Default::default()
        })
    });
    groups.chain(recordings).collect()
}

/// Los signos de la sintaxis de búsqueda de MusicBrainz, fuera.
fn plain(term: &str) -> String {
    let clean: String =
        term.chars().map(|c| if "+-&|!(){}[]^\"~*?:\\/".contains(c) { ' ' } else { c }).collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// MusicBrainz acepta una consulta por segundo; más rápido responde 503.
fn search_musicbrainz(term: &str, albums: bool) -> anyhow::Result<Vec<Hit>> {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    const GAP: Duration = Duration::from_millis(1100);
    let kind = if albums { "release-group" } else { "recording" };
    let url = format!("https://musicbrainz.org/ws/2/{kind}");
    let term = plain(term);
    let mut tries = 0;
    loop {
        {
            // Una a la vez, separadas por `GAP`.
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(wait) = last.map(|at| GAP.saturating_sub(at.elapsed())) {
                std::thread::sleep(wait);
            }
            *last = Some(std::time::Instant::now());
        }
        tries += 1;
        match get(&url).query("query", &term).query("fmt", "json").query("limit", "10").call() {
            Ok(mut response) => return Ok(mb_hits(response.body_mut().read_json()?)),
            Err(ureq::Error::StatusCode(503)) if tries < 3 => continue,
            Err(err) => return Err(err.into()),
        }
    }
}

/// El álbum sin agregados como "(Deluxe Edition)" o "[Remastered]".
fn bare_album(album: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in album.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// La portada de ese álbum: prueba cada fuente, en orden, hasta bajar una.
pub fn find_cover(artist: &str, album: &str) -> Option<Vec<u8>> {
    let bare = bare_album(album);
    let mut titles = vec![album.trim().to_owned()];
    if !bare.is_empty() && fold(&bare) != fold(album.trim()) {
        titles.push(bare);
    }
    for source in SOURCES {
        for title in &titles {
            let hits = match source.search(&format!("{artist} {title}"), true) {
                Ok(hits) => hits,
                Err(err) => {
                    log::warn!("Portada de {album}: {err:#}");
                    break;
                }
            };
            for hit in matching_albums(&hits, artist, title) {
                match download_cover(&hit.art) {
                    Ok(bytes) => return Some(bytes),
                    Err(err) => log::debug!("Portada de {album} ({source:?}): {err:#}"),
                }
            }
        }
    }
    None
}

/// Cuadrada, recortada al centro, de `COVER` px y en JPEG.
pub fn normalize_cover(bytes: &[u8]) -> Option<Vec<u8>> {
    let image = image::load_from_memory(bytes).ok()?;
    let square = image.resize_to_fill(COVER, COVER, image::imageops::FilterType::Lanczos3).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 90).encode_image(&square).ok()?;
    Some(out)
}

/// Descarga una portada y la deja lista para guardar.
pub fn download_cover(url: &str) -> anyhow::Result<Vec<u8>> {
    let mut response = ureq::get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .header("User-Agent", UA)
        .call()?;
    let bytes = response.body_mut().with_config().limit(MAX_BYTES).read_to_vec()?;
    normalize_cover(&bytes).ok_or_else(|| anyhow::anyhow!("la portada descargada no es una imagen"))
}

/// El resultado que corresponde a ese álbum, si hay uno claro.
#[cfg(test)]
fn best_album<'a>(hits: &'a [Hit], artist: &str, album: &str) -> Option<&'a Hit> {
    matching_albums(hits, artist, album).into_iter().next()
}

/// Los resultados que corresponden a ese álbum, del más exacto al menos.
fn matching_albums<'a>(hits: &'a [Hit], artist: &str, album: &str) -> Vec<&'a Hit> {
    let close = |a: &str, b: &str| {
        let (a, b) = (fold(a.trim()), fold(b.trim()));
        !a.is_empty() && !b.is_empty() && (a == b || a.contains(&b) || b.contains(&a))
    };
    let same_artist = |hit: &&Hit| {
        artist.is_empty() || close(&hit.album_artist, artist) || close(&hit.artist, artist)
    };
    let candidates = || hits.iter().filter(|h| !h.art.is_empty()).filter(same_artist);
    let exact = candidates().filter(|h| fold(h.album.trim()) == fold(album.trim()));
    let near = candidates().filter(|h| fold(h.album.trim()) != fold(album.trim()) && close(&h.album, album));
    exact.chain(near).collect()
}

/// Avisos del trabajo que busca portadas faltantes.
pub enum CoverEvent {
    Progress(usize, usize),
    /// Ya tienen portada nueva.
    Saved(Vec<String>),
    /// Está sonando: lo guarda la UI, que sabe soltarlo y seguir.
    Deferred(String, Vec<u8>),
    Done { found: usize, missing: usize },
}

/// Busca y guarda la portada de los álbumes que no tienen.
pub fn spawn_cover_job(albums: Vec<Group>, busy: Option<String>, tx: Sender<CoverEvent>) {
    let spawned = std::thread::Builder::new().name("rnr-covers".into()).spawn(move || {
        let total = albums.len();
        let (mut found, mut missing) = (0, 0);
        let mut searched = false;
        for (i, album) in albums.iter().enumerate() {
            // Nadie escucha: se canceló.
            if tx.send(CoverEvent::Progress(i, total)).is_err() {
                return;
            }
            let paths: Vec<&String> =
                album.songs.iter().filter(|s| !s.is_spotify()).map(|s| &s.id).collect();
            let Some(first) = paths.first() else {
                continue;
            };
            if art::load(first).is_some() {
                continue;
            }
            if searched {
                std::thread::sleep(PAUSE);
            }
            searched = true;
            let Some(bytes) = find_cover(&album.detail, &album.title) else {
                missing += 1;
                continue;
            };
            found += 1;
            let edit = TagEdit { cover: Some(CoverEdit::Replace(bytes.clone())), ..Default::default() };
            let mut saved = Vec::new();
            for path in paths {
                if busy.as_ref() == Some(path) {
                    let _ = tx.send(CoverEvent::Deferred(path.clone(), bytes.clone()));
                } else if let Err(err) = tags::write(Path::new(path), &edit) {
                    log::warn!("No se pudo guardar la portada en {path}: {err:#}");
                } else {
                    saved.push(path.clone());
                }
            }
            let _ = tx.send(CoverEvent::Saved(saved));
        }
        let _ = tx.send(CoverEvent::Done { found, missing });
    });
    if let Err(err) = spawned {
        log::error!("No se pudo iniciar la búsqueda de portadas: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_are_square_and_exact() {
        let png = {
            let image = image::RgbImage::from_pixel(300, 200, image::Rgb([200, 30, 30]));
            let mut out = std::io::Cursor::new(Vec::new());
            image.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        let jpeg = normalize_cover(&png).unwrap();
        assert_eq!(image::guess_format(&jpeg).unwrap(), image::ImageFormat::Jpeg);
        let back = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((back.width(), back.height()), (COVER, COVER));
    }

    #[test]
    fn itunes_results_become_hits() {
        let json = r#"{"resultCount":1,"results":[{"trackName":"La ingrata","artistName":"Café Tacvba",
            "collectionName":"Re","primaryGenreName":"Rock","releaseDate":"1994-06-21T07:00:00Z",
            "trackNumber":2,"artworkUrl100":"https://x.mzstatic.com/a/100x100bb.jpg"}]}"#;
        let hits = hits(serde_json::from_str(json).unwrap());
        assert_eq!(hits[0].year, Some(1994));
        assert_eq!(hits[0].album_artist, "Café Tacvba");
        assert_eq!(hits[0].art, "https://x.mzstatic.com/a/1000x1000bb.jpg");
    }

    #[test]
    fn only_the_right_album_is_chosen() {
        let hit = |album: &str| Hit {
            album: album.into(),
            artist: "Café Tacvba".into(),
            album_artist: "Café Tacvba".into(),
            art: "u".into(),
            ..Default::default()
        };
        let hits = [hit("Avalancha de éxitos"), hit("Re (Remastered)")];
        assert_eq!(best_album(&hits, "Cafe Tacvba", "Re").unwrap().album, "Re (Remastered)");
        assert!(best_album(&hits, "Café Tacvba", "Cuatro caminos").is_none());
        assert!(best_album(&hits, "Otro", "Re").is_none());
    }

    #[test]
    fn deezer_results_become_hits() {
        let albums = r#"{"data":[{"title":"Re","cover_medium":"m","cover_xl":"xl","artist":{"name":"Café Tacvba"}}]}"#;
        let hit = &deezer_hits(serde_json::from_str(albums).unwrap(), true)[0];
        assert_eq!((hit.album.as_str(), hit.art.as_str(), hit.artist.as_str()), ("Re", "xl", "Café Tacvba"));
        let songs = r#"{"data":[{"title":"La ingrata","artist":{"name":"Café Tacvba"},
            "album":{"title":"Re","cover_medium":"m","cover_xl":"xl"}}]}"#;
        let hit = &deezer_hits(serde_json::from_str(songs).unwrap(), false)[0];
        assert_eq!((hit.title.as_str(), hit.album.as_str(), hit.art.as_str()), ("La ingrata", "Re", "xl"));
    }

    #[test]
    fn musicbrainz_results_become_hits() {
        let json = r#"{"release-groups":[{"id":"abc","title":"Re","first-release-date":"1994-06-21",
            "artist-credit":[{"name":"Café Tacvba","joinphrase":""}]}]}"#;
        let hit = &mb_hits(serde_json::from_str(json).unwrap())[0];
        assert_eq!(hit.year, Some(1994));
        assert_eq!(hit.art, "https://coverartarchive.org/release-group/abc/front-1200");
    }

    #[test]
    fn extras_leave_the_album_name() {
        assert_eq!(bare_album("Re (Remastered) [Deluxe Edition]"), "Re");
        assert_eq!(plain("AC/DC: Back in Black"), "AC DC Back in Black");
    }
}

#[cfg(test)]
mod network {
    use super::*;

    /// Usa la red: `cargo test online::network -- --ignored`.
    #[test]
    #[ignore]
    fn finds_and_downloads_a_real_cover() {
        let hits = search("Café Tacvba Re", true).unwrap();
        let hit = best_album(&hits, "Café Tacvba", "Re").expect("sin coincidencia");
        let jpeg = download_cover(&hit.art).unwrap();
        let image = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((image.width(), image.height()), (COVER, COVER));
    }

    #[test]
    #[ignore]
    fn every_source_answers() {
        for source in SOURCES {
            let hits = source.search("Café Tacvba Re", true).unwrap();
            assert!(best_album(&hits, "Café Tacvba", "Re").is_some(), "{source:?} sin coincidencia");
        }
    }

    #[test]
    #[ignore]
    fn finds_a_cover_with_extras_in_the_name() {
        let jpeg = find_cover("Café Tacvba", "Re (Edición especial)").expect("sin portada");
        let image = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((image.width(), image.height()), (COVER, COVER));
    }
}
