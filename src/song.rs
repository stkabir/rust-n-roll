//! Canción de la biblioteca, venga de un archivo o de Spotify.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Valor que guarda el índice cuando el archivo no trae etiquetas.
pub const UNKNOWN: &str = "Desconocido";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    /// Ruta del archivo o URI `spotify:track:…`.
    pub id: String,
    pub title: String,
    pub artist: String,
    /// Cada artista por separado: un nombre puede llevar comas.
    pub artists: Vec<String>,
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

    /// Página de la canción en Spotify.
    pub fn web_url(&self) -> Option<String> {
        let (kind, id) = self.id.strip_prefix("spotify:")?.split_once(':')?;
        matches!(kind, "track" | "episode").then(|| format!("https://open.spotify.com/{kind}/{id}"))
    }

    /// Todas las palabras aparecen en el título, el artista o el álbum.
    pub fn matches(&self, words: &[String]) -> bool {
        let text = fold(&format!("{} {} {}", self.title, self.artist, self.album));
        words.iter().all(|w| text.contains(w))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SortKey {
    #[default]
    Original,
    Title,
    Artist,
    Album,
    Duration,
}

/// Orden elegido para ver las listas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sort {
    pub key: SortKey,
    pub reversed: bool,
}

impl Sort {
    /// Las canciones que coinciden con el filtro, en este orden.
    pub fn arrange(self, songs: &[Song], filter: &str) -> Vec<Song> {
        let words: Vec<String> = fold(filter).split_whitespace().map(str::to_owned).collect();
        let mut songs: Vec<Song> = songs.iter().filter(|s| s.matches(&words)).cloned().collect();
        match self.key {
            SortKey::Original => {}
            SortKey::Title => songs.sort_by_cached_key(|s| fold(&s.title)),
            SortKey::Artist => {
                songs.sort_by_cached_key(|s| (fold(&s.artist), fold(&s.album), s.track));
            }
            SortKey::Album => songs.sort_by_cached_key(|s| (fold(&s.album), s.track)),
            SortKey::Duration => songs.sort_by(|a, b| a.duration.total_cmp(&b.duration)),
        }
        if self.reversed {
            songs.reverse();
        }
        songs
    }
}

/// Canciones de un álbum, un artista o una carpeta.
#[derive(Clone, Debug)]
pub struct Group {
    pub title: String,
    /// Artista, si es un álbum; la que la contiene, si es una carpeta.
    pub detail: String,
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
pub fn albums(songs: &[Song]) -> Vec<Group> {
    let mut groups: HashMap<(String, String), Group> = HashMap::new();
    for song in songs {
        if song.album.is_empty() || song.album == UNKNOWN {
            continue;
        }
        groups
            .entry((fold(&song.album), fold(&song.album_artist)))
            .or_insert_with(|| Group {
                title: song.album.clone(),
                detail: song.album_artist.clone(),
                songs: Vec::new(),
            })
            .songs
            .push(song.clone());
    }
    let mut albums: Vec<Group> = groups.into_values().collect();
    for album in &mut albums {
        album.songs.sort_by_key(|s| s.track.unwrap_or(u32::MAX));
    }
    albums.sort_by_cached_key(|a| (fold(&a.title), fold(&a.detail)));
    albums
}

/// Agrupa por artista; un dueto va en los dos.
pub fn artists(songs: &[Song]) -> Vec<Group> {
    let mut groups: HashMap<String, Group> = HashMap::new();
    for song in songs {
        let names = match &song.artists[..] {
            [] if song.artist_label().is_empty() => continue,
            [] => std::slice::from_ref(&song.artist),
            artists => artists,
        };
        for name in names {
            groups
                .entry(fold(name))
                .or_insert_with(|| Group {
                    title: name.clone(),
                    detail: String::new(),
                    songs: Vec::new(),
                })
                .songs
                .push(song.clone());
        }
    }
    let mut groups: Vec<Group> = groups.into_values().collect();
    groups.sort_by_cached_key(|g| fold(&g.title));
    groups
}

/// Agrupa los archivos según la carpeta donde están.
pub fn folders(songs: &[Song]) -> Vec<Group> {
    let mut groups: BTreeMap<&Path, Vec<Song>> = BTreeMap::new();
    for song in songs.iter().filter(|s| !s.is_spotify()) {
        if let Some(folder) = Path::new(&song.id).parent() {
            groups.entry(folder).or_default().push(song.clone());
        }
    }
    let name = |path: &Path| {
        path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
    };
    let mut folders: Vec<Group> = groups
        .into_iter()
        .map(|(path, mut songs)| {
            songs.sort_by_cached_key(|s| fold(&s.id));
            Group { title: name(path), detail: path.parent().map(name).unwrap_or_default(), songs }
        })
        .collect();
    folders.sort_by_cached_key(|f| (fold(&f.title), fold(&f.detail)));
    folders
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
    fn artists_keep_the_commas_in_their_names() {
        let mut duet = song("1", "Big Persona", 1);
        duet.artists = vec!["Maxo Kream".into(), "Tyler, The Creator".into()];
        let groups = artists(&[duet, song("2", "La ingrata", 1)]);
        let names: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(names, ["Café Tacvba", "Maxo Kream", "Tyler, The Creator"]);
    }

    #[test]
    fn folders_with_the_same_name_stay_apart() {
        let groups = folders(&[
            song("C:/musica/Re/CD1/b.mp3", "B", 2),
            song("C:/musica/Re/CD1/a.mp3", "A", 1),
            song("C:/musica/Otro/CD1/c.mp3", "C", 1),
            song("spotify:track:1", "D", 1),
        ]);
        let found: Vec<_> =
            groups.iter().map(|g| (g.title.as_str(), g.detail.as_str(), g.songs.len())).collect();
        assert_eq!(found, [("CD1", "Otro", 1), ("CD1", "Re", 2)]);
        assert_eq!(groups[1].songs[0].title, "A");
    }

    #[test]
    fn lists_can_be_sorted_and_filtered() {
        let songs = [song("1", "Ázul", 1), song("2", "Beso", 2), song("3", "abeja", 3)];
        let titles = |key, reversed, filter: &str| {
            let sorted = Sort { key, reversed }.arrange(&songs, filter);
            sorted.into_iter().map(|s| s.title).collect::<Vec<_>>()
        };
        assert_eq!(titles(SortKey::Title, false, ""), ["abeja", "Ázul", "Beso"]);
        assert_eq!(titles(SortKey::Original, true, ""), ["abeja", "Beso", "Ázul"]);
        assert_eq!(titles(SortKey::Title, false, "azul"), ["Ázul"]);
    }

    #[test]
    fn search_ignores_accents_and_word_order() {
        let song = song("x", "La ingrata", 1);
        assert!(song.matches(&["ingrata".into(), "cafe".into()]));
        assert!(!song.matches(&["otra".into()]));
    }
}
