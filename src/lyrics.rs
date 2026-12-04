//! Letra de la canción actual, desde LRCLIB. Solo se pide con la letra abierta.

use std::sync::mpsc;
use std::time::Duration;

use crate::song::{Song, UNKNOWN};

const URL: &str = "https://lrclib.net/api/get";

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Segundo en el que se canta; `None` si la letra no está sincronizada.
    pub at: Option<f32>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Loading,
    Ready(Vec<Line>),
    Instrumental,
    Missing,
    /// No hubo conexión.
    Failed,
}

pub struct Lyrics {
    /// Canción a la que pertenece `state`.
    song: String,
    state: State,
    tx: mpsc::Sender<(String, State)>,
    rx: mpsc::Receiver<(String, State)>,
}

impl Lyrics {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { song: String::new(), state: State::Missing, tx, rx }
    }

    /// Letra de esa canción; la pide si hace falta.
    pub fn get(&mut self, song: &Song) -> &State {
        if self.song != song.id {
            self.song = song.id.clone();
            self.state = State::Loading;
            let (tx, song) = (self.tx.clone(), song.clone());
            std::thread::spawn(move || {
                let state = fetch(&song);
                let _ = tx.send((song.id, state));
            });
        }
        for (id, state) in self.rx.try_iter() {
            if id == self.song {
                self.state = state;
            }
        }
        &self.state
    }

    /// Olvida el resultado, para volver a pedirlo.
    pub fn retry(&mut self) {
        self.song.clear();
    }
}

fn fetch(song: &Song) -> State {
    if song.artist == UNKNOWN || song.artist.is_empty() {
        return State::Missing;
    }
    // Spotify junta a los artistas con comas; LRCLIB guarda al principal.
    let first = song.artist.split(", ").next().unwrap_or_default();
    let mut result = request(song, &song.artist);
    if first != song.artist && matches!(result, Ok(State::Missing)) {
        result = request(song, first);
    }
    result.unwrap_or_else(|err| {
        log::warn!("Letra: {err}");
        State::Failed
    })
}

fn request(song: &Song, artist: &str) -> Result<State, ureq::Error> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Reply {
        instrumental: bool,
        synced_lyrics: Option<String>,
        plain_lyrics: Option<String>,
    }
    let mut request = ureq::get(URL)
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .query("track_name", &song.title)
        .query("artist_name", artist);
    if !song.album.is_empty() && song.album != UNKNOWN {
        request = request.query("album_name", &song.album);
    }
    if song.duration >= 1.0 {
        request = request.query("duration", (song.duration.round() as u32).to_string());
    }
    let reply: Reply = match request.call() {
        Ok(mut response) => response.body_mut().read_json()?,
        Err(ureq::Error::StatusCode(404)) => return Ok(State::Missing),
        Err(err) => return Err(err),
    };
    Ok(match (reply.synced_lyrics, reply.plain_lyrics) {
        (Some(text), _) if !text.trim().is_empty() => State::Ready(parse(&text)),
        (_, Some(text)) if !text.trim().is_empty() => State::Ready(
            text.lines().map(|l| Line { at: None, text: l.trim().to_owned() }).collect(),
        ),
        _ if reply.instrumental => State::Instrumental,
        _ => State::Missing,
    })
}

/// Líneas `[mm:ss.xx] texto`.
fn parse(text: &str) -> Vec<Line> {
    text.lines()
        .filter_map(|line| {
            let (time, text) = line.strip_prefix('[')?.split_once(']')?;
            let (minutes, seconds) = time.split_once(':')?;
            let at = minutes.parse::<f32>().ok()? * 60.0 + seconds.parse::<f32>().ok()?;
            Some(Line { at: Some(at), text: text.trim().to_owned() })
        })
        .collect()
}

/// Línea que se canta en ese segundo.
pub fn current(lines: &[Line], secs: f32) -> Option<usize> {
    lines.iter().rposition(|line| line.at.is_some_and(|at| at <= secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_line_being_sung() {
        let lines = parse("[ar:Alguien]\n[00:10.50] Uno\n[01:02.00] Dos\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1], Line { at: Some(62.0), text: "Dos".into() });
        assert_eq!(current(&lines, 5.0), None);
        assert_eq!(current(&lines, 11.0), Some(0));
        assert_eq!(current(&lines, 90.0), Some(1));
    }
}
