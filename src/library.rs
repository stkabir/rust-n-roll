//! Biblioteca local: índice en SQLite y escaneo en hilo aparte.
//!
//! El índice vive en `%APPDATA%\rust-n-roll\library.db` (WAL) y se lee desde
//! la UI mientras el hilo de escaneo escribe con su propia conexión. El
//! escaneo es incremental: si mtime+size no cambiaron, no se leen tags.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::UNIX_EPOCH;

use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::MimeType;
use lofty::tag::Accessor;
use rusqlite::Connection;

/// Extensiones de audio que indexa la biblioteca (los decodificadores que
/// trae rodio por defecto: symphonia MP3/FLAC/MP4/Vorbis/WAV).
pub const AUDIO_EXTS: [&str; 6] = ["mp3", "flac", "ogg", "oga", "m4a", "wav"];

pub fn is_audio_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|e| AUDIO_EXTS.iter().any(|ext| e.eq_ignore_ascii_case(ext)))
}

#[derive(Clone, Debug)]
pub struct Track {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub track: Option<u32>,
    pub duration: f32,
    pub sample_rate: Option<u32>,
    pub bitrate: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Album {
    pub album: String,
    pub artist: String,
    pub cover: Option<String>,
    pub tracks: u32,
    pub duration: f32,
}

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
            CREATE INDEX IF NOT EXISTS idx_tracks_album ON tracks(album, artist);
            CREATE TABLE IF NOT EXISTS album_covers (
                album TEXT NOT NULL,
                artist TEXT NOT NULL,
                cover TEXT,
                PRIMARY KEY (album, artist)
            );
            ",
        )?;
        Ok(Self { conn })
    }

    pub fn track_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize
    }

    /// Entradas existentes: path → (mtime, size), para el escaneo incremental.
    pub fn existing_entries(&self) -> HashMap<String, (i64, i64)> {
        let mut out = HashMap::new();
        if let Ok(mut stmt) = self.conn.prepare("SELECT path, mtime, size FROM tracks") {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
            }) {
                for row in rows.flatten() {
                    out.insert(row.0, (row.1, row.2));
                }
            }
        }
        out
    }

    fn upsert(
        &self,
        path: &str,
        mtime: i64,
        size: i64,
        title: &str,
        artist: &str,
        album: &str,
        track: Option<u32>,
        duration: f32,
        sample_rate: Option<u32>,
        bitrate: Option<u32>,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO tracks(path, mtime, size, title, artist, album, track, duration, sample_rate, bitrate)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(path) DO UPDATE SET
                mtime=?2, size=?3, title=?4, artist=?5, album=?6, track=?7,
                duration=?8, sample_rate=?9, bitrate=?10",
            rusqlite::params![path, mtime, size, title, artist, album, track, duration, sample_rate, bitrate],
        )?;
        Ok(())
    }

    /// Quita del índice todo lo que no esté en la lista de archivos vivos.
    fn prune_not_in(&self, keep: &std::collections::HashSet<String>) -> usize {
        let mut removed = 0;
        if let Ok(mut stmt) = self.conn.prepare("SELECT path FROM tracks") {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for path in rows.flatten().collect::<Vec<_>>() {
                    if !keep.contains(&path) {
                        removed += self
                            .conn
                            .execute("DELETE FROM tracks WHERE path = ?1", [&path])
                            .unwrap_or(0);
                    }
                }
            }
        }
        removed
    }

    pub fn set_cover(&self, album: &str, artist: &str, cover: &str) {
        let _ = self.conn.execute(
            "INSERT INTO album_covers(album, artist, cover) VALUES(?1,?2,?3)
             ON CONFLICT(album, artist) DO UPDATE SET cover=?3",
            rusqlite::params![album, artist, cover],
        );
    }

    /// Pistas filtradas por texto (título, artista o álbum).
    pub fn tracks(&self, filter: &str, limit: usize) -> Vec<Track> {
        let like = format!("%{}%", filter.replace('%', ""));
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT path, title, artist, album, track, duration, sample_rate, bitrate
             FROM tracks
             WHERE title LIKE ?1 OR artist LIKE ?1 OR album LIKE ?1
             ORDER BY artist COLLATE NOCASE, album COLLATE NOCASE,
                      COALESCE(track, 9999), title COLLATE NOCASE
             LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(rusqlite::params![like, limit as i64], |r| {
            Ok(Track {
                path: r.get(0)?,
                title: r.get(1)?,
                artist: r.get(2)?,
                album: r.get(3)?,
                track: r.get(4)?,
                duration: r.get(5)?,
                sample_rate: r.get(6)?,
                bitrate: r.get(7)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn album_tracks(&self, album: &str, artist: &str) -> Vec<Track> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT path, title, artist, album, track, duration, sample_rate, bitrate
             FROM tracks WHERE album = ?1 AND artist = ?2
             ORDER BY COALESCE(track, 9999), title COLLATE NOCASE",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(rusqlite::params![album, artist], |r| {
            Ok(Track {
                path: r.get(0)?,
                title: r.get(1)?,
                artist: r.get(2)?,
                album: r.get(3)?,
                track: r.get(4)?,
                duration: r.get(5)?,
                sample_rate: r.get(6)?,
                bitrate: r.get(7)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    /// Entrada por ruta exacta, para los metadatos de la pista actual.
    pub fn track_by_path(&self, path: &str) -> Option<Track> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT path, title, artist, album, track, duration, sample_rate, bitrate
             FROM tracks WHERE path = ?1",
        ) else {
            return None;
        };
        stmt.query_row(rusqlite::params![path], |r| {
            Ok(Track {
                path: r.get(0)?,
                title: r.get(1)?,
                artist: r.get(2)?,
                album: r.get(3)?,
                track: r.get(4)?,
                duration: r.get(5)?,
                sample_rate: r.get(6)?,
                bitrate: r.get(7)?,
            })
        })
        .ok()
    }

    /// Álbumes agrupados, con su portada si la tienen.
    pub fn albums(&self, filter: &str, limit: usize) -> Vec<Album> {
        let like = format!("%{}%", filter.replace('%', ""));
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT t.album, t.artist, MAX(c.cover), COUNT(*), SUM(t.duration)
             FROM tracks t
             LEFT JOIN album_covers c ON c.album = t.album AND c.artist = t.artist
             WHERE t.album LIKE ?1 OR t.artist LIKE ?1
             GROUP BY t.album, t.artist
             ORDER BY t.artist COLLATE NOCASE, t.album COLLATE NOCASE
             LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(rusqlite::params![like, limit as i64], |r| {
            Ok(Album {
                album: r.get(0)?,
                artist: r.get(1)?,
                cover: r.get(2)?,
                tracks: r.get::<_, i64>(3)? as u32,
                duration: r.get::<_, f64>(4).unwrap_or(0.0) as f32,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }
}

/// Hash FNV-1a 64-bit: nombre de archivo de portada por (álbum, artista).
fn album_hash(album: &str, artist: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in format!("{album}|{artist}").as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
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
    cover: Option<(Vec<u8>, &'static str)>,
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
        artist: "Desconocido".to_string(),
        album: "Desconocido".to_string(),
        track: None,
        duration: 0.0,
        sample_rate: None,
        bitrate: None,
        cover: None,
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
        if let Some(pic) = tag.pictures().first() {
            let ext = match pic.mime_type() {
                Some(MimeType::Png) => "png",
                _ => "jpg",
            };
            row.cover = Some((pic.data().to_vec(), ext));
        }
    }

    let props = tagged.properties();
    row.duration = props.duration().as_secs_f32();
    row.sample_rate = props.sample_rate();
    row.bitrate = props.overall_bitrate();

    Ok(row)
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>, depth: u32) {
    if depth > 8 {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_dir() {
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            walk(&path, files, depth + 1);
        } else if is_audio_file(&path) {
            files.push(path);
        }
    }
}

/// Lanza el escaneo en un hilo aparte.
pub fn spawn_scan(
    folders: Vec<PathBuf>,
    db_path: PathBuf,
    covers_dir: PathBuf,
    tx: Sender<ScanEvent>,
) {
    let _ = std::thread::Builder::new()
        .name("rnr-scan".into())
        .spawn(move || {
            let result = run_scan(&folders, &db_path, &covers_dir, &tx);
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
    covers_dir: &Path,
    tx: &Sender<ScanEvent>,
) -> anyhow::Result<(usize, usize)> {
    let lib = Library::open(db_path)?;
    let _ = fs::create_dir_all(covers_dir);

    let mut files = Vec::new();
    for folder in folders {
        walk(Path::new(folder), &mut files, 0);
    }
    let total = files.len();
    log::info!("Escaneo: {total} archivos de audio en {} carpetas", folders.len());

    let existing = lib.existing_entries();
    let mut keep = std::collections::HashSet::with_capacity(total);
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
                if let Some((data, ext)) = row.cover {
                    let file_name = format!(
                        "{}.{ext}",
                        album_hash(&row.album, &row.artist)
                    );
                    let cover_path = covers_dir.join(&file_name);
                    if !cover_path.is_file() {
                        let _ = fs::write(&cover_path, &data);
                    }
                    lib.set_cover(
                        &row.album,
                        &row.artist,
                        &cover_path.to_string_lossy(),
                    );
                }
                lib.upsert(
                    &row.path,
                    row.mtime,
                    row.size,
                    &row.title,
                    &row.artist,
                    &row.album,
                    row.track,
                    row.duration,
                    row.sample_rate,
                    row.bitrate,
                )?;
                added += 1;
            }
            Err(err) => log::warn!("Tags de {}: {err:#}", path.display()),
        }

        if i % 25 == 0 {
            let _ = tx.send(ScanEvent::Progress(i, total));
        }
    }

    let removed = lib.prune_not_in(&keep);
    Ok((added, removed))
}
