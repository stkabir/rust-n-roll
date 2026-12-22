//! Biblioteca local: índice en SQLite y escaneo en hilo aparte.
//!
//! El índice vive en `%APPDATA%\rust-n-roll\library.db` (WAL) y se lee desde
//! la UI mientras el hilo de escaneo escribe con su propia conexión. El
//! escaneo es incremental: si mtime+size no cambiaron, no se leen tags.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::UNIX_EPOCH;

use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{Accessor, ItemKey};
use rusqlite::Connection;

use crate::song::{Song, UNKNOWN};

/// Extensiones de audio que indexa la biblioteca (los decodificadores que
/// trae rodio por defecto: symphonia MP3/FLAC/MP4/Vorbis/WAV).
pub const AUDIO_EXTS: [&str; 6] = ["mp3", "flac", "ogg", "oga", "m4a", "wav"];

pub fn is_audio_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|e| AUDIO_EXTS.iter().any(|ext| e.eq_ignore_ascii_case(ext)))
}

/// Canciones que se guardan juntas. Las etiquetas se leen antes, para no
/// bloquear el índice mientras tanto.
const BATCH: usize = 100;

/// Eventos del hilo de escaneo hacia la UI.
#[derive(Clone, Debug)]
pub enum ScanEvent {
    Progress(usize, usize),
    Done(usize, usize),
    Error(String),
}

pub struct Library {
    conn: Connection,
}

impl Library {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_millis(2000))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS tracks (
                id INTEGER PRIMARY KEY,
                path TEXT UNIQUE NOT NULL,
                mtime INTEGER NOT NULL,
                size INTEGER NOT NULL,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                album TEXT NOT NULL,
                track INTEGER,
                duration REAL NOT NULL DEFAULT 0,
                sample_rate INTEGER,
                bitrate INTEGER
            );
            DROP TABLE IF EXISTS genres;
            CREATE INDEX IF NOT EXISTS idx_tracks_album ON tracks(album, artist);
            ",
        )?;
        migrate(&conn)?;
        Ok(Self { conn })
    }

    /// Solo para leer, desde otro hilo. No toca el esquema: lo deja listo `open`.
    pub fn open_read(path: &Path) -> anyhow::Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(2000))?;
        Ok(Self { conn })
    }

    /// Entradas existentes: path → (mtime, size), para el escaneo incremental.
    pub fn existing_entries(&self) -> anyhow::Result<HashMap<String, (i64, i64)>> {
        let mut stmt = self.conn.prepare("SELECT path, mtime, size FROM tracks")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Guarda las canciones leídas y vacía la lista.
    fn save(&self, tracks: &mut Vec<ScannedTrack>) -> anyhow::Result<()> {
        let transaction = self.conn.unchecked_transaction()?;
        for track in tracks.drain(..) {
            self.upsert(&track)?;
        }
        Ok(transaction.commit()?)
    }

    fn upsert(&self, t: &ScannedTrack) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO tracks(path, mtime, size, title, artist, album, track, duration, sample_rate,
                                bitrate, year, genre, album_artist)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(path) DO UPDATE SET
                mtime=?2, size=?3, title=?4, artist=?5, album=?6, track=?7,
                duration=?8, sample_rate=?9, bitrate=?10, year=?11, genre=?12, album_artist=?13",
            rusqlite::params![
                t.path, t.mtime, t.size, t.title, t.artist, t.album, t.track, t.duration,
                t.sample_rate, t.bitrate, t.year, t.genre, t.album_artist
            ],
        )?;
        Ok(())
    }

    /// Quita del índice los archivos que ya no están. Conserva los de carpetas
    /// que no se pudieron leer, como las de un disco desconectado.
    fn prune(&self, keep: &HashSet<String>, unreadable: &[PathBuf]) -> anyhow::Result<usize> {
        let transaction = self.conn.unchecked_transaction()?;
        let mut removed = 0;
        for path in self.existing_entries()?.into_keys() {
            let unknown = unreadable.iter().any(|dir| Path::new(&path).starts_with(dir));
            if !keep.contains(&path) && !unknown {
                removed += self.conn.execute("DELETE FROM tracks WHERE path = ?1", [&path])?;
            }
        }
        transaction.commit()?;
        Ok(removed)
    }

    /// Todas las canciones indexadas.
    pub fn songs(&self) -> anyhow::Result<Vec<Song>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, title, artist, album, track, duration, sample_rate, bitrate,
                    year, genre, album_artist
             FROM tracks",
        )?;
        let rows = stmt.query_map([], |r| {
            let path: String = r.get(0)?;
            let artist: String = r.get(2)?;
            let quality = r
                .get::<_, Option<u32>>(7)?
                .zip(r.get::<_, Option<u32>>(6)?)
                .map(|(kbps, rate)| format!("{kbps} kbps, {:.1} kHz", rate as f32 / 1000.0));
            let album_artist: String = r.get(10)?;
            Ok(Song {
                art: Some(path.clone()),
                id: path,
                title: r.get(1)?,
                album_artist: if album_artist.is_empty() { artist.clone() } else { album_artist },
                year: r.get(8)?,
                // Un índice viejo la tiene sin valor por defecto.
                genre: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                artists: if artist == UNKNOWN { Vec::new() } else { vec![artist.clone()] },
                artist,
                album: r.get(3)?,
                track: r.get(4)?,
                duration: r.get(5)?,
                quality,
            })
        })?;
        // Una fila ilegible no tumba la biblioteca entera.
        Ok(rows
            .filter_map(|row| row.map_err(|err| log::warn!("Fila ilegible en la biblioteca: {err}")).ok())
            .collect())
    }
}

struct ScannedTrack {
    path: String,
    mtime: i64,
    size: i64,
    title: String,
    artist: String,
    album: String,
    track: Option<u32>,
    duration: f32,
    sample_rate: Option<u32>,
    bitrate: Option<u32>,
    year: Option<u32>,
    genre: String,
    /// Vacío si el archivo no lo trae: se usa el artista.
    album_artist: String,
}

/// Agrega las columnas de año, género y artista del álbum a un índice viejo, y
/// marca todo para que el siguiente escaneo vuelva a leer las etiquetas.
fn migrate(conn: &Connection) -> anyhow::Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(tracks)")?;
    let columns: Vec<String> = stmt.query_map([], |r| r.get(1))?.flatten().collect();
    // Una versión anterior pudo dejar alguna; solo se agregan las que faltan.
    let wanted = [
        ("year", "INTEGER"),
        ("genre", "TEXT NOT NULL DEFAULT ''"),
        ("album_artist", "TEXT NOT NULL DEFAULT ''"),
    ];
    let missing: Vec<_> = wanted.iter().filter(|(name, _)| !columns.iter().any(|c| c == name)).collect();
    if missing.is_empty() {
        return Ok(());
    }
    let transaction = conn.unchecked_transaction()?;
    for (name, kind) in missing {
        transaction.execute_batch(&format!("ALTER TABLE tracks ADD COLUMN {name} {kind};"))?;
    }
    transaction.execute_batch("UPDATE tracks SET mtime = 0;")?;
    transaction.commit()?;
    Ok(())
}

fn read_tags(path: &Path) -> anyhow::Result<ScannedTrack> {
    let meta = fs::metadata(path)?;
    let mtime = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let size = meta.len() as i64;

    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Sin título".to_string());

    let mut row = ScannedTrack {
        path: path.to_string_lossy().into_owned(),
        mtime,
        size,
        title: stem,
        artist: UNKNOWN.to_string(),
        album: UNKNOWN.to_string(),
        track: None,
        duration: 0.0,
        sample_rate: None,
        bitrate: None,
        year: None,
        genre: String::new(),
        album_artist: String::new(),
    };

    let Ok(tagged) = lofty::read_from_path(path) else {
        return Ok(row);
    };

    if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
        if let Some(t) = tag.title().filter(|s| !s.trim().is_empty()) {
            row.title = t.trim().to_string();
        }
        if let Some(a) = tag.artist().filter(|s| !s.trim().is_empty()) {
            row.artist = a.trim().to_string();
        }
        if let Some(a) = tag.album().filter(|s| !s.trim().is_empty()) {
            row.album = a.trim().to_string();
        }
        row.track = tag.track();
        row.year = tag.date().map(|d| u32::from(d.year));
        row.genre = tag.genre().map(|g| g.trim().to_string()).unwrap_or_default();
        row.album_artist =
            tag.get_string(ItemKey::AlbumArtist).map(|a| a.trim().to_string()).unwrap_or_default();
    }

    let props = tagged.properties();
    row.duration = props.duration().as_secs_f32();
    row.sample_rate = props.sample_rate();
    row.bitrate = props.overall_bitrate();

    Ok(row)
}

/// Junta los archivos de audio, y las carpetas que no pudo leer.
fn walk(dir: &Path, files: &mut Vec<PathBuf>, unreadable: &mut Vec<PathBuf>, depth: u32) {
    if depth > 8 {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else {
        unreadable.push(dir.to_path_buf());
        return;
    };
    for entry in read {
        let Ok(entry) = entry else {
            unreadable.push(dir.to_path_buf());
            return;
        };
        let path = entry.path();
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_dir() {
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            walk(&path, files, unreadable, depth + 1);
        } else if is_audio_file(&path) {
            files.push(path);
        }
    }
}

/// Lanza el escaneo en un hilo aparte.
pub fn spawn_scan(
    folders: Vec<PathBuf>,
    db_path: PathBuf,
    tx: Sender<ScanEvent>,
) {
    let _ = std::thread::Builder::new()
        .name("rnr-scan".into())
        .spawn(move || {
            let result = run_scan(&folders, &db_path, &tx);
            match result {
                Ok((added, removed)) => {
                    let _ = tx.send(ScanEvent::Done(added, removed));
                }
                Err(err) => {
                    let _ = tx.send(ScanEvent::Error(format!("{err:#}")));
                }
            }
        });
}

fn run_scan(
    folders: &[PathBuf],
    db_path: &Path,
    tx: &Sender<ScanEvent>,
) -> anyhow::Result<(usize, usize)> {
    let lib = Library::open(db_path)?;

    let (mut files, mut unreadable) = (Vec::new(), Vec::new());
    for folder in folders {
        walk(folder, &mut files, &mut unreadable, 0);
    }
    let total = files.len();
    log::info!("Escaneo: {total} archivos de audio en {} carpetas", folders.len());

    let existing = lib.existing_entries()?;
    let mut keep = HashSet::with_capacity(total);
    let mut batch = Vec::new();
    let mut added = 0usize;

    for (i, path) in files.iter().enumerate() {
        let path_str = path.to_string_lossy().into_owned();
        keep.insert(path_str.clone());

        // Salto rápido si mtime+size coinciden con el índice.
        let unchanged = fs::metadata(path).ok().is_some_and(|m| {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let size = m.len() as i64;
            existing.get(&path_str) == Some(&(mtime, size))
        });
        if unchanged {
            continue;
        }

        match read_tags(path) {
            Ok(row) => {
                batch.push(row);
                added += 1;
                if batch.len() >= BATCH {
                    lib.save(&mut batch)?;
                }
            }
            Err(err) => log::warn!("Tags de {}: {err:#}", path.display()),
        }

        // Nadie escucha: se canceló o empezó otro escaneo. Lo leído ya quedó
        // guardado; sin la lista completa no se quita nada del índice.
        if i % 25 == 0 && tx.send(ScanEvent::Progress(i, total)).is_err() {
            lib.save(&mut batch)?;
            anyhow::bail!("escaneo cancelado");
        }
    }

    lib.save(&mut batch)?;
    // Si ya empezó otro escaneo, este no conoce las carpetas nuevas.
    if tx.send(ScanEvent::Progress(total, total)).is_err() {
        return Ok((added, 0));
    }
    let removed = lib.prune(&keep, &unreadable)?;
    Ok((added, removed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_index_with_a_genre_column_opens() {
        let db = std::env::temp_dir().join(format!("rnr-old-{}.db", std::process::id()));
        let _ = fs::remove_file(&db);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE tracks (
                    id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL, mtime INTEGER NOT NULL,
                    size INTEGER NOT NULL, title TEXT NOT NULL, artist TEXT NOT NULL,
                    album TEXT NOT NULL, track INTEGER, duration REAL NOT NULL DEFAULT 0,
                    sample_rate INTEGER, bitrate INTEGER, genre TEXT);
                 INSERT INTO tracks(path, mtime, size, title, artist, album)
                 VALUES('C:/m/a.mp3', 5, 1, 'A', 'B', 'C');",
            )
            .unwrap();
        }
        let library = Library::open(&db).unwrap();
        let songs = library.songs().unwrap();
        assert_eq!(songs.len(), 1);
        assert_eq!((songs[0].genre.as_str(), songs[0].album_artist.as_str()), ("", "B"));
        // Se marca para volver a leer sus etiquetas.
        assert_eq!(library.existing_entries().unwrap()["C:/m/a.mp3"].0, 0);
        drop(library);
        // Abrirla otra vez no intenta migrar de nuevo.
        Library::open(&db).unwrap();
        let _ = fs::remove_file(&db);
    }

    #[test]
    fn disconnected_folders_keep_their_songs() {
        let dir = std::env::temp_dir().join(format!("rnr-scan-{}", std::process::id()));
        let (music, usb) = (dir.join("musica"), dir.join("usb"));
        for folder in [&music, &usb] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("a.mp3"), b"").unwrap();
        }
        let db = dir.join("library.db");
        let (tx, _rx) = std::sync::mpsc::channel();
        let folders = [music.clone(), usb.clone()];
        assert_eq!(run_scan(&folders, &db, &tx).unwrap(), (2, 0));

        // Uno se borró de verdad; el otro está en un disco que ya no responde.
        fs::remove_file(music.join("a.mp3")).unwrap();
        fs::remove_dir_all(&usb).unwrap();
        assert_eq!(run_scan(&folders, &db, &tx).unwrap(), (0, 1));
        let library = Library::open(&db).unwrap();
        let songs = library.songs().unwrap();
        assert_eq!(songs.len(), 1);
        assert!(Path::new(&songs[0].id).starts_with(&usb));

        drop(library);
        fs::remove_dir_all(dir).unwrap();
    }
}
