//! Canción de la biblioteca, venga de un archivo o de Spotify.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::library::is_audio_file;

/// Valor que guarda el índice cuando el archivo no trae etiquetas.
pub const UNKNOWN: &str = "Desconocido";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    /// Ruta del archivo o URI `spotify:track:…`.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub track: Option<u32>,
    /// Segundos; 0 si no se conoce.
    pub duration: f32,
    /// URL o archivo del que sale la portada.
    pub art: Option<String>,
    /// Calidad del archivo, para mostrar.
    pub quality: Option<String>,
}

impl Song {
    /// Archivo que no está en la biblioteca: solo se conoce su nombre.
    pub fn from_path(path: &Path) -> Self {
        let id = path.to_string_lossy().into_owned();
        Self {
            title: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            artist: UNKNOWN.into(),
            art: Some(id.clone()),
            id,
            ..Default::default()
        }
    }

    /// Artista para mostrar; vacío si no se conoce.
    pub fn artist_label(&self) -> &str {
        if self.artist == UNKNOWN { "" } else { &self.artist }
    }

    pub fn is_spotify(&self) -> bool {
        self.id.starts_with("spotify:")
    }

    pub fn exists(&self) -> bool {
        self.is_spotify() || is_audio_file(Path::new(&self.id))
    }

    /// Página de la canción en Spotify.
    pub fn web_url(&self) -> Option<String> {
        let id = self.id.strip_prefix("spotify:track:")?;
        Some(format!("https://open.spotify.com/track/{id}"))
    }

    /// Todas las palabras aparecen en el título, el artista o el álbum.
    pub fn matches(&self, words: &[String]) -> bool {
        let text = fold(&format!("{} {} {}", self.title, self.artist, self.album));
        words.iter().all(|w| text.contains(w))
    }
}

#[derive(Clone, Debug)]
pub struct Album {
    pub title: String,
    pub artist: String,
    pub songs: Vec<Song>,
}

/// Minúsculas y sin acentos, para comparar y ordenar.
pub fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Junta las canciones de todos los orígenes en orden alfabético. Si una está
/// repetida gana la primera, así que los archivos deben ir antes.
pub fn merge(sources: impl IntoIterator<Item = Song>) -> Vec<Song> {
    let mut seen = HashSet::new();
    let mut songs: Vec<Song> = sources
        .into_iter()
        .filter(|s| {
            let untagged = s.artist == UNKNOWN;
            let key = if untagged {
                s.id.clone()
            } else {
                fold(&format!("{}\n{}\n{}", s.title, s.artist, s.album))
            };
            seen.insert(key)
        })
        .collect();
    songs.sort_by_cached_key(|s| (fold(&s.title), fold(&s.artist)));
    songs
}

/// Agrupa por álbum y artista, sin importar de dónde vino cada canción.
pub fn albums(songs: &[Song]) -> Vec<Album> {
    let mut groups: HashMap<(String, String), Album> = HashMap::new();
    for song in songs {
        if song.album.is_empty() || song.album == UNKNOWN {
            continue;
        }
        groups
            .entry((fold(&song.album), fold(&song.album_artist)))
            .or_insert_with(|| Album {
                title: song.album.clone(),
                artist: song.album_artist.clone(),
                songs: Vec::new(),
            })
            .songs
            .push(song.clone());
    }
    let mut albums: Vec<Album> = groups.into_values().collect();
    for album in &mut albums {
        album.songs.sort_by_key(|s| s.track.unwrap_or(u32::MAX));
    }
    albums.sort_by_cached_key(|a| (fold(&a.title), fold(&a.artist)));
    albums
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn song(id: &str, title: &str, track: u32) -> Song {
        Song {
            id: id.into(),
            title: title.into(),
            artist: "Café Tacvba".into(),
            album: "Re".into(),
            album_artist: "Café Tacvba".into(),
            track: Some(track),
            duration: 180.0,
            ..Default::default()
        }
    }

    #[test]
    fn album_in_both_sources_appears_once() {
        let songs = merge([
            song("C:/musica/ingrata.mp3", "La ingrata", 2),
            song("spotify:track:1", "El aparato", 1),
            // La misma canción en Spotify: se conserva el archivo.
            song("spotify:track:2", "La Ingrata", 2),
        ]);
        assert_eq!(songs.len(), 2);
        let albums = albums(&songs);
        assert_eq!(albums.len(), 1);
        let ids: Vec<&str> = albums[0].songs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["spotify:track:1", "C:/musica/ingrata.mp3"]);
    }

    #[test]
    fn search_ignores_accents_and_word_order() {
        let song = song("x", "La ingrata", 1);
        assert!(song.matches(&["ingrata".into(), "cafe".into()]));
        assert!(!song.matches(&["otra".into()]));
    }
}
