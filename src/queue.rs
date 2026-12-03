//! Cola de reproducción única: mezcla archivos y canciones de Spotify.

use crate::song::Song;

/// Xorshift64* mínimo: suficiente para elegir una pista al azar.
struct SmallRng(u64);

impl SmallRng {
    fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15);
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    /// Repetir la lista completa.
    All,
}

/// Copia de la cola, para deshacer.
pub struct Snapshot(Vec<Song>, Option<usize>);

pub struct Queue {
    items: Vec<Song>,
    index: Option<usize>,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Generador para el aleatorio.
    rng: SmallRng,
}

impl Queue {
    pub fn new(items: Vec<Song>, index: usize) -> Self {
        let index = (index < items.len()).then_some(index);
        Self {
            items,
            index,
            shuffle: false,
            repeat: Repeat::Off,
            rng: SmallRng::new(),
        }
    }

    pub fn items(&self) -> &[Song] {
        &self.items
    }

    pub fn current(&self) -> Option<&Song> {
        self.items.get(self.index?)
    }

    pub fn index(&self) -> Option<usize> {
        self.index
    }

    /// Agrega al final. La primera canción de una cola vacía queda como actual.
    pub fn add(&mut self, songs: Vec<Song>) {
        self.items.extend(songs);
        if self.index.is_none() && !self.items.is_empty() {
            self.index = Some(0);
        }
    }

    /// Inserta justo después de la actual.
    pub fn add_next(&mut self, song: Song) {
        let at = self.index.map_or(0, |i| i + 1);
        self.items.insert(at, song);
        self.index.get_or_insert(0);
    }

    /// Reemplaza la cola y deja como actual la canción `start`.
    pub fn play_from(&mut self, songs: Vec<Song>, start: usize) {
        self.index = (start < songs.len()).then_some(start);
        self.items = songs;
    }

    pub fn select(&mut self, i: usize) {
        if i < self.items.len() {
            self.index = Some(i);
        }
    }

    /// Mueve una canción sin cambiar cuál es la actual.
    pub fn move_to(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || to >= self.items.len() {
            return;
        }
        let song = self.items.remove(from);
        self.items.insert(to, song);
        self.index = self.index.map(|i| {
            if i == from {
                to
            } else if from < i && i <= to {
                i - 1
            } else if to <= i && i < from {
                i + 1
            } else {
                i
            }
        });
    }

    /// Quita una canción; la actual no se puede quitar.
    pub fn remove(&mut self, i: usize) {
        if i >= self.items.len() || self.index == Some(i) {
            return;
        }
        self.items.remove(i);
        self.index = self.index.map(|current| current - usize::from(i < current));
    }

    /// Deja solo la canción actual.
    pub fn clear(&mut self) {
        self.items = self.current().cloned().into_iter().collect();
        self.index = (!self.items.is_empty()).then_some(0);
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot(self.items.clone(), self.index)
    }

    /// Recupera una copia. Si mientras tanto cambió la canción, la conserva.
    pub fn restore(&mut self, Snapshot(items, index): Snapshot) {
        let current = self.current().cloned();
        self.items = items;
        self.index = index;
        if let Some(song) = current
            && self.current() != Some(&song)
        {
            match self.items.iter().position(|s| *s == song) {
                Some(i) => self.index = Some(i),
                None => {
                    self.add_next(song);
                    self.index = self.index.map(|i| (i + 1).min(self.items.len() - 1));
                }
            }
        }
    }

    /// Pasa a la siguiente. `auto` = la actual terminó por sí sola (respeta
    /// repetir). Devuelve `None` si la cola se terminó.
    pub fn next(&mut self, auto: bool) -> Option<&Song> {
        self.index = Some(self.next_index(auto)?);
        self.current()
    }

    fn next_index(&mut self, auto: bool) -> Option<usize> {
        let len = self.items.len();
        if len == 0 {
            return None;
        }
        let i = self.index.unwrap_or(0);
        if self.shuffle && len > 1 {
            // Cualquiera menos la actual.
            return Some((i + 1 + self.rng.below(len - 1)) % len);
        }
        if i + 1 < len {
            Some(i + 1)
        } else if self.repeat == Repeat::All || !auto {
            // El avance automático respeta repetir; el manual salta siempre.
            Some(0)
        } else {
            None
        }
    }

    pub fn prev(&mut self) {
        if let Some(i) = self.index {
            self.index = Some(i.checked_sub(1).unwrap_or(self.items.len() - 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::tests::song;

    fn mixed() -> Queue {
        let songs = vec![
            song("C:/a.mp3", "a", 1),
            song("spotify:track:b", "b", 2),
            song("C:/c.mp3", "c", 3),
        ];
        Queue::new(songs, 0)
    }

    #[test]
    fn advances_across_sources_and_respects_repeat() {
        let mut queue = mixed();
        assert_eq!(queue.next(true).unwrap().title, "b");
        assert_eq!(queue.next(true).unwrap().title, "c");
        assert!(queue.next(true).is_none());
        queue.repeat = Repeat::All;
        assert_eq!(queue.next(true).unwrap().title, "a");
    }

    #[test]
    fn editing_keeps_the_current_song() {
        for (from, to) in [(0, 2), (2, 0), (1, 2), (1, 0), (0, 1)] {
            let mut queue = mixed();
            queue.select(1);
            queue.move_to(from, to);
            assert_eq!(queue.current().unwrap().title, "b", "mover {from} a {to}");
        }
        let mut queue = mixed();
        queue.select(1);
        queue.remove(0);
        assert_eq!(queue.current().unwrap().title, "b");
    }

    #[test]
    fn undo_clear_brings_the_queue_back() {
        let mut queue = mixed();
        queue.select(1);
        let before = queue.snapshot();
        queue.clear();
        assert_eq!(queue.items().len(), 1);
        queue.restore(before);
        assert_eq!(queue.items().len(), 3);
        assert_eq!(queue.current().unwrap().title, "b");
    }

    #[test]
    fn undo_keeps_a_song_started_meanwhile() {
        let mut queue = mixed();
        let before = queue.snapshot();
        queue.play_from(vec![song("spotify:track:z", "z", 1)], 0);
        queue.restore(before);
        assert_eq!(queue.items().len(), 4);
        assert_eq!(queue.current().unwrap().title, "z");
    }
}
