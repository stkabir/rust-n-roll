//! Listas M3U: guardan archivos y canciones de Spotify por igual.

use std::fmt::Write;
use std::io;
use std::path::Path;

use crate::config::write_file;
use crate::song::Song;

/// Guarda una lista UTF-8 en M3U extendido. Los datos de cada canción van en
/// directivas que otros reproductores ignoran o también entienden.
pub fn save(path: &Path, songs: &[Song]) -> io::Result<()> {
    write_file(path, to_text(songs).as_bytes())
}

/// Carga una lista. Conserva los archivos que no encuentra: su disco puede estar
/// desconectado, y al guardarla de nuevo se perderían.
pub fn load(path: &Path) -> io::Result<Vec<Song>> {
    let text = std::fs::read_to_string(path)?;
    Ok(from_text(&text, path.parent().unwrap_or(Path::new("."))))
}

fn to_text(songs: &[Song]) -> String {
    let mut out = String::from("#EXTM3U\n");
    for song in songs {
        let seconds = if song.duration > 0.0 { song.duration.round() as i64 } else { -1 };
        let _ = writeln!(out, "#EXTINF:{seconds},{} - {}", song.artist, song.title);
        let _ = writeln!(out, "#EXTART:{}", song.artist);
        if !song.album.is_empty() {
            let _ = writeln!(out, "#EXTALB:{}", song.album);
        }
        if let Some(art) = song.art.as_ref().filter(|a| a.starts_with("http")) {
            let _ = writeln!(out, "#EXTIMG:{art}");
        }
        let _ = writeln!(out, "{}", song.id);
    }
    out
}

fn from_text(text: &str, base: &Path) -> Vec<Song> {
    let mut songs = Vec::new();
    let mut info = Song::default();
    for line in text.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("#EXTINF:") {
            let (seconds, title) = value.split_once(',').unwrap_or((value, ""));
            info.duration = seconds.trim().parse::<f32>().unwrap_or(0.0).max(0.0);
            info.title = title.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("#EXTART:") {
            info.artist = value.to_owned();
        } else if let Some(value) = line.strip_prefix("#EXTALB:") {
            info.album = value.to_owned();
        } else if let Some(value) = line.strip_prefix("#EXTIMG:") {
            info.art = Some(value.to_owned());
        } else if !line.is_empty() && !line.starts_with('#') {
            let info = std::mem::take(&mut info);
            let mut song = if line.starts_with("spotify:") {
                Song { id: line.to_owned(), ..Default::default() }
            } else {
                // `join` respeta las rutas absolutas.
                Song::from_path(&base.join(line))
            };
            if !info.title.is_empty() {
                let prefix = format!("{} - ", info.artist);
                song.title = info.title.strip_prefix(&prefix).unwrap_or(&info.title).to_owned();
            }
            if !info.artist.is_empty() {
                song.artist = info.artist;
            }
            song.album = info.album;
            song.duration = info.duration;
            song.art = info.art.or(song.art);
            songs.push(song);
        }
    }
    songs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::tests::song;

    #[test]
    fn mixed_list_survives_a_round_trip() {
        let mut remote = song("spotify:track:b", "El aparato - En vivo", 1);
        remote.art = Some("https://i.scdn.co/image/x".into());
        let local = song("C:/musica/ingrata.mp3", "La ingrata", 2);
        let loaded = from_text(&to_text(&[remote.clone(), local.clone()]), Path::new("C:/listas"));

        assert_eq!(loaded.len(), 2);
        for (a, b) in loaded.iter().zip([&remote, &local]) {
            assert_eq!((&a.title, &a.artist, &a.album), (&b.title, &b.artist, &b.album));
            assert_eq!(a.duration, b.duration);
        }
        assert_eq!(loaded[0].id, remote.id);
        assert_eq!(loaded[0].art, remote.art);
    }

    #[test]
    fn missing_files_stay_in_the_list() {
        let path = std::env::temp_dir().join(format!("rnr-list-{}.m3u8", std::process::id()));
        save(&path, &[song("C:/no-existe/uno.mp3", "Uno", 1)]).unwrap();
        let songs = load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(songs.len(), 1);
    }

    #[test]
    fn plain_list_uses_file_names() {
        let songs = from_text("uno.mp3\n\n# nota\ndos.flac\n", Path::new("C:/listas"));
        let titles: Vec<&str> = songs.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["uno", "dos"]);
    }
}
