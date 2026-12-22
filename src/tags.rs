//! Escribir las etiquetas de un archivo de audio: título, artista, álbum, año,
//! género, número de pista y portada.

use std::path::Path;

use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::items::Timestamp;
use lofty::tag::{Accessor, ItemKey, Tag};

use crate::song::{Song, UNKNOWN};

/// Valores de texto que se pueden editar, en el orden del formulario.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagFields {
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub year: String,
    pub genre: String,
    pub track: String,
}

/// Lo que se cambia en un archivo. `None` deja el valor como estaba.
#[derive(Clone, Debug, Default)]
pub struct TagEdit {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    /// `Some(None)` borra el valor.
    pub year: Option<Option<u32>>,
    pub track: Option<Option<u32>>,
    pub cover: Option<CoverEdit>,
}

#[derive(Clone, Debug)]
pub enum CoverEdit {
    Replace(Vec<u8>),
    Remove,
}

impl TagEdit {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.artist.is_none()
            && self.album_artist.is_none()
            && self.album.is_none()
            && self.genre.is_none()
            && self.year.is_none()
            && self.track.is_none()
            && self.cover.is_none()
    }
}

/// Valores actuales del archivo, vacíos si no los trae.
pub fn read(path: &Path) -> TagFields {
    let Ok(tagged) = lofty::read_from_path(path) else {
        return TagFields::default();
    };
    let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) else {
        return TagFields::default();
    };
    let text = |v: Option<std::borrow::Cow<'_, str>>| v.map(|s| s.trim().to_owned()).unwrap_or_default();
    TagFields {
        title: text(tag.title()),
        artist: text(tag.artist()),
        album_artist: tag.get_string(ItemKey::AlbumArtist).map(|s| s.trim().to_owned()).unwrap_or_default(),
        album: text(tag.album()),
        year: tag.date().map(|d| d.year.to_string()).unwrap_or_default(),
        genre: text(tag.genre()),
        track: tag.track().map(|t| t.to_string()).unwrap_or_default(),
    }
}

/// Aplica los cambios y guarda el archivo.
pub fn write(path: &Path, edit: &TagEdit) -> anyhow::Result<()> {
    let mut tagged = lofty::read_from_path(path)?;
    if tagged.primary_tag().is_none() && tagged.first_tag().is_none() {
        let kind = tagged.primary_tag_type();
        tagged.insert_tag(Tag::new(kind));
    }
    let tag = match tagged.primary_tag().is_some() {
        true => tagged.primary_tag_mut(),
        false => tagged.first_tag_mut(),
    }
    .ok_or_else(|| anyhow::anyhow!("el archivo no acepta etiquetas"))?;

    let text = |tag: &mut Tag, value: &Option<String>, set: fn(&mut Tag, String), remove: fn(&mut Tag)| {
        match value.as_deref().map(str::trim) {
            Some("") => remove(tag),
            Some(v) => set(tag, v.to_owned()),
            None => {}
        }
    };
    text(tag, &edit.title, Tag::set_title, Tag::remove_title);
    text(tag, &edit.artist, Tag::set_artist, Tag::remove_artist);
    text(tag, &edit.album, Tag::set_album, Tag::remove_album);
    text(tag, &edit.genre, Tag::set_genre, Tag::remove_genre);
    match edit.album_artist.as_deref().map(str::trim) {
        Some("") => tag.remove_key(ItemKey::AlbumArtist),
        Some(v) => {
            tag.insert_text(ItemKey::AlbumArtist, v.to_owned());
        }
        None => {}
    }
    match edit.year {
        Some(Some(year)) => {
            let year = u16::try_from(year)?;
            tag.set_date(Timestamp { year, ..Default::default() });
        }
        Some(None) => tag.remove_date(),
        None => {}
    }
    match edit.track {
        Some(Some(track)) => tag.set_track(track),
        Some(None) => tag.remove_track(),
        None => {}
    }
    match &edit.cover {
        Some(CoverEdit::Replace(bytes)) => {
            tag.remove_picture_type(PictureType::CoverFront);
            let picture = Picture::unchecked(bytes.clone())
                .pic_type(PictureType::CoverFront)
                .mime_type(mime(bytes))
                .build();
            tag.push_picture(picture);
        }
        Some(CoverEdit::Remove) => {
            while !tag.pictures().is_empty() {
                tag.remove_picture(0);
            }
        }
        None => {}
    }
    tagged.save_to_path(path, WriteOptions::default())?;
    Ok(())
}

/// Tipo de imagen según sus primeros bytes.
fn mime(bytes: &[u8]) -> MimeType {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) { MimeType::Png } else { MimeType::Jpeg }
}

/// Pasa los cambios a una canción ya cargada, como los leería el escaneo.
pub fn apply(song: &mut Song, edit: &TagEdit) {
    let or_unknown = |v: &str| if v.trim().is_empty() { UNKNOWN.to_owned() } else { v.trim().to_owned() };
    if let Some(title) = &edit.title {
        song.title = match title.trim() {
            "" => Path::new(&song.id).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            t => t.to_owned(),
        };
    }
    if let Some(artist) = &edit.artist {
        let old = std::mem::replace(&mut song.artist, or_unknown(artist));
        song.artists = if song.artist == UNKNOWN { Vec::new() } else { vec![song.artist.clone()] };
        // Sin artista del álbum propio, sigue al artista.
        if song.album_artist == old && edit.album_artist.is_none() {
            song.album_artist = song.artist.clone();
        }
    }
    if let Some(album_artist) = &edit.album_artist {
        song.album_artist =
            if album_artist.trim().is_empty() { song.artist.clone() } else { album_artist.trim().to_owned() };
    }
    if let Some(album) = &edit.album {
        song.album = or_unknown(album);
    }
    if let Some(genre) = &edit.genre {
        song.genre = genre.trim().to_owned();
    }
    if let Some(year) = edit.year {
        song.year = year;
    }
    if let Some(track) = edit.track {
        song.track = track;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WAV mínimo: 0.1 s de silencio, 8 kHz mono de 16 bits.
    fn silent_wav(path: &Path) {
        let samples = 800u32;
        let data = samples * 2;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + data).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(8000u32.to_le_bytes());
        bytes.extend(16000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(data.to_le_bytes());
        bytes.resize(bytes.len() + data as usize, 0);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn edits_are_written_and_read_back() {
        let path = std::env::temp_dir().join(format!("rnr-tags-{}.wav", std::process::id()));
        silent_wav(&path);
        let edit = TagEdit {
            title: Some("La ingrata".into()),
            artist: Some("Café Tacvba".into()),
            album: Some("Re".into()),
            genre: Some("Rock".into()),
            year: Some(Some(1994)),
            track: Some(Some(2)),
            ..Default::default()
        };
        write(&path, &edit).unwrap();
        let fields = read(&path);
        assert_eq!(fields.title, "La ingrata");
        assert_eq!(fields.artist, "Café Tacvba");
        assert_eq!(fields.album, "Re");
        assert_eq!(fields.genre, "Rock");
        assert_eq!(fields.year, "1994");
        assert_eq!(fields.track, "2");

        // Lo que no se toca se queda; lo vacío se borra.
        write(&path, &TagEdit { genre: Some(String::new()), ..Default::default() }).unwrap();
        let fields = read(&path);
        assert_eq!(fields.title, "La ingrata");
        assert_eq!(fields.genre, "");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn apply_keeps_album_artist_in_step_with_artist() {
        let mut song = Song {
            id: "C:/m/a.mp3".into(),
            artist: "A".into(),
            album_artist: "A".into(),
            ..Default::default()
        };
        apply(&mut song, &TagEdit { artist: Some("B".into()), year: Some(Some(2001)), ..Default::default() });
        assert_eq!((song.artist.as_str(), song.album_artist.as_str()), ("B", "B"));
        assert_eq!(song.year, Some(2001));
        apply(&mut song, &TagEdit { title: Some(String::new()), ..Default::default() });
        assert_eq!(song.title, "a");
    }
}
