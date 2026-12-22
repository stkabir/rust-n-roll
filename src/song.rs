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
    pub year: Option<u32>,
    /// Vacío si no se conoce.
    pub genre: String,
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
        self.search_key().score(words).is_some()
    }

    /// Textos plegados en los que se busca. Se calculan una vez por canción.
    pub fn search_key(&self) -> SearchKey {
        SearchKey { title: fold(&self.title), artist: fold(&self.artist), album: fold(&self.album) }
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
/// Título, artista y álbum plegados, para buscar sin recalcularlos.
#[derive(Clone, Debug, Default)]
pub struct SearchKey {
    title: String,
    artist: String,
    album: String,
}

impl SearchKey {
    /// Qué tan bien coincide con todas las palabras (ya plegadas); `None` si
    /// alguna no aparece. Pesa más el título, luego el artista y el álbum, y
    /// el inicio de una palabra más que el medio. Una palabra de 4 letras o
    /// más admite un error de tipeo.
    pub fn score(&self, words: &[String]) -> Option<u32> {
        words.iter().map(|word| self.word_score(word)).sum()
    }

    fn word_score(&self, word: &str) -> Option<u32> {
        let fields = [(&self.title, 3), (&self.artist, 2), (&self.album, 1)];
        let mut best = 0;
        for (text, weight) in fields {
            let found = if text.split_whitespace().any(|token| token == word) {
                12
            } else if text.split_whitespace().any(|token| token.starts_with(word)) {
                8
            } else if text.contains(word) {
                4
            } else {
                0
            };
            best = best.max(found * weight);
        }
        if best > 0 {
            return Some(best);
        }
        // Sin coincidencia exacta: un error de tipeo, con poco peso.
        let typo = word.chars().count() >= 4
            && fields.iter().any(|(text, _)| text.split_whitespace().any(|token| one_typo_prefix(word, token)));
        typo.then_some(1)
    }
}

/// ¿`word` es el inicio de `token` con a lo más un error (letra de más, de
/// menos, cambiada o dos letras al revés)?
fn one_typo_prefix(word: &str, token: &str) -> bool {
    let word: Vec<char> = word.chars().collect();
    let token: Vec<char> = token.chars().collect();
    // Se compara contra los inicios de `token` de largo parecido.
    (word.len().saturating_sub(1)..=word.len() + 1)
        .filter(|&len| len > 0 && len <= token.len())
        .any(|len| within_one_edit(&word, &token[..len]))
}

fn within_one_edit(a: &[char], b: &[char]) -> bool {
    match a.len() as isize - b.len() as isize {
        0 => {
            let diff: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
            match diff[..] {
                [] | [_] => true,
                // Dos letras al revés.
                [i, j] => j == i + 1 && a[i] == b[j] && a[j] == b[i],
                _ => false,
            }
        }
        1 => one_deletion(a, b),
        -1 => one_deletion(b, a),
        _ => false,
    }
}

/// ¿Quitando una letra de `long` queda `short`?
fn one_deletion(long: &[char], short: &[char]) -> bool {
    let start = long.iter().zip(short).take_while(|(a, b)| a == b).count();
    long[start + 1..] == short[start..]
}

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

/// Agrupa por género. Una canción con varios ("Rock; Pop") va en cada uno.
pub fn genres(songs: &[Song]) -> Vec<Group> {
    let mut groups: HashMap<String, Group> = HashMap::new();
    for song in songs {
        for name in song.genre.split([';', '/', ',']).map(str::trim).filter(|g| !g.is_empty()) {
            groups
                .entry(fold(name))
                .or_insert_with(|| Group { title: name.to_owned(), detail: String::new(), songs: Vec::new() })
                .songs
                .push(song.clone());
        }
    }
    let mut genres: Vec<Group> = groups.into_values().collect();
    genres.sort_by_cached_key(|g| fold(&g.title));
    genres
}

/// Agrupa por año, del más nuevo al más viejo.
pub fn years(songs: &[Song]) -> Vec<Group> {
    let mut groups: BTreeMap<u32, Vec<Song>> = BTreeMap::new();
    for song in songs {
        if let Some(year) = song.year.filter(|&y| y > 0) {
            groups.entry(year).or_default().push(song.clone());
        }
    }
    groups
        .into_iter()
        .rev()
        .map(|(year, songs)| Group { title: year.to_string(), detail: String::new(), songs })
        .collect()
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

    #[test]
    fn title_matches_rank_above_album_matches() {
        let words = |text: &str| -> Vec<String> { fold(text).split_whitespace().map(str::to_owned).collect() };
        let in_title = song("a", "Eres", 1).search_key();
        let mut in_album = song("b", "Otra", 1);
        in_album.album = "Eres".into();
        let in_album = in_album.search_key();
        assert!(in_title.score(&words("eres")) > in_album.score(&words("eres")));
        // El inicio de una palabra pesa más que el medio.
        let start = song("c", "Ingrata", 1).search_key();
        let middle = song("d", "Pingrata", 1).search_key();
        assert!(start.score(&words("ingr")) > middle.score(&words("ingr")));
    }

    #[test]
    fn songs_group_by_genre_and_year() {
        let mut a = song("a", "Uno", 1);
        (a.genre, a.year) = ("Rock; Pop".into(), Some(1994));
        let mut b = song("b", "Dos", 2);
        (b.genre, b.year) = ("rock".into(), Some(2003));
        let c = song("c", "Tres", 3);
        let genres = genres(&[a.clone(), b.clone(), c.clone()]);
        let names: Vec<(&str, usize)> = genres.iter().map(|g| (g.title.as_str(), g.songs.len())).collect();
        assert_eq!(names, [("Pop", 1), ("Rock", 2)]);
        let years = years(&[a, b, c]);
        let names: Vec<&str> = years.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(names, ["2003", "1994"]);
    }

    #[test]
    fn one_typo_is_forgiven_in_longer_words() {
        let key = song("x", "La ingrata", 1).search_key();
        let words = |text: &str| -> Vec<String> { vec![text.to_owned()] };
        assert!(key.score(&words("ingarta")).is_some(), "letras al revés");
        assert!(key.score(&words("ingrta")).is_some(), "falta una letra");
        assert!(key.score(&words("inngrata")).is_some(), "sobra una letra");
        assert!(key.score(&words("tacvva")).is_some(), "una letra cambiada, en el artista");
        assert!(key.score(&words("inxyata")).is_none(), "dos errores");
        assert!(key.score(&words("lx")).is_none(), "palabras cortas, exactas");
    }
}
