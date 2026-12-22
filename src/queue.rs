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
    /// Repetir la canción actual.
    One,
}

impl Repeat {
    /// El modo que sigue al pulsar el botón.
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// Copia de la cola, para deshacer.
pub struct Snapshot(Vec<Song>, Vec<usize>, Option<usize>, bool);

pub struct Queue {
    items: Vec<Song>,
    /// Lugar de cada canción sin el aleatorio, en paralelo a `items`.
    order: Vec<usize>,
    index: Option<usize>,
    shuffle: bool,
    pub repeat: Repeat,
    /// Generador para el aleatorio.
    rng: SmallRng,
}

impl Queue {
    pub fn new(items: Vec<Song>, index: usize) -> Self {
        let index = (index < items.len()).then_some(index);
        Self {
            order: (0..items.len()).collect(),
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

    /// Cambia los datos de las canciones sin moverlas de lugar.
    pub fn patch(&mut self, f: impl FnMut(&mut Song)) {
        self.items.iter_mut().for_each(f);
    }

    pub fn index(&self) -> Option<usize> {
        self.index
    }

    /// Lo que sigue después de la actual, en el orden en que va a sonar.
    pub fn upcoming(&self) -> &[Song] {
        &self.items[self.index.map_or(0, |i| i + 1)..]
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// Revuelve toda la cola, también lo que ya sonó: la actual pasa al inicio y
    /// todas las demás quedan después, al azar. Apagado, devuelve la cola a su orden.
    pub fn set_shuffle(&mut self, on: bool) {
        if on == self.shuffle {
            return;
        }
        self.shuffle = on;
        if on {
            let Some(i) = self.index else {
                self.shuffle_from(0);
                return;
            };
            self.items.swap(0, i);
            self.order.swap(0, i);
            self.index = Some(0);
            self.shuffle_from(1);
            return;
        }
        let mut all: Vec<(usize, usize)> = self.order.iter().copied().zip(0..).collect();
        all.sort();
        self.index = self.index.and_then(|i| all.iter().position(|(_, at)| *at == i));
        self.items = all.iter().map(|(_, at)| self.items[*at].clone()).collect();
        self.renumber();
    }

    /// Enciende o apaga el aleatorio sin reordenar: el orden lo lleva otro equipo.
    pub fn mark_shuffle(&mut self, on: bool) {
        self.shuffle = on;
    }

    /// Posición al azar en una lista de ese tamaño, que no puede ser 0.
    pub fn random(&mut self, len: usize) -> usize {
        self.rng.below(len)
    }

    fn shuffle_from(&mut self, start: usize) {
        for i in (start + 1..self.items.len()).rev() {
            let j = start + self.rng.below(i + 1 - start);
            self.items.swap(i, j);
            self.order.swap(i, j);
        }
    }

    fn renumber(&mut self) {
        self.order = (0..self.items.len()).collect();
    }

    /// Agrega al final. La primera canción de una cola vacía queda como actual.
    pub fn add(&mut self, songs: Vec<Song>) {
        let last = self.order.iter().max().map_or(0, |n| n + 1);
        self.order.extend(last..last + songs.len());
        self.items.extend(songs);
        if self.index.is_none() && !self.items.is_empty() {
            self.index = Some(0);
        }
    }

    /// Inserta justo después de la actual.
    pub fn add_next(&mut self, song: Song) {
        let at = self.index.map_or(0, |i| i + 1);
        // En el orden original también queda justo después de la actual.
        let place = self.index.map_or(0, |i| self.order[i] + 1);
        for n in self.order.iter_mut().filter(|n| **n >= place) {
            *n += 1;
        }
        self.items.insert(at, song);
        self.order.insert(at, place);
        self.index.get_or_insert(0);
    }

    /// Reemplaza la cola y deja como actual la canción `start`. Con el
    /// aleatorio, esa va primero y las demás se revuelven.
    pub fn play_from(&mut self, songs: Vec<Song>, start: usize) {
        self.index = (start < songs.len()).then_some(start);
        self.items = songs;
        self.renumber();
        if self.shuffle && let Some(i) = self.index {
            self.items.swap(0, i);
            self.order.swap(0, i);
            self.index = Some(0);
            self.shuffle_from(1);
        }
    }

    /// Reemplaza lo que sigue, sin tocar la actual.
    pub fn set_upcoming(&mut self, songs: Vec<Song>) {
        self.items.truncate(self.index.map_or(0, |i| i + 1));
        self.items.extend(songs);
        self.renumber();
    }

    pub fn select(&mut self, i: usize) {
        if i < self.items.len() {
            self.index = Some(i);
        }
    }

    /// Pasa a esa canción si está en la cola, de preferencia a la más cercana.
    pub fn select_id(&mut self, id: &str) -> bool {
        let here = self.index.unwrap_or(0);
        let found = (0..self.items.len())
            .filter(|i| self.items[*i].id == id)
            .min_by_key(|i| (i.abs_diff(here), *i < here));
        self.index = found.or(self.index);
        found.is_some()
    }

    /// Canciones de Spotify seguidas alrededor de la actual, y cuál es esta.
    pub fn spotify_run(&self) -> (Vec<String>, usize) {
        let Some(current) = self.index else {
            return (Vec::new(), 0);
        };
        let before = self.items[..current].iter().rev().take_while(|s| s.is_spotify()).count();
        let uris = self.items[current - before..]
            .iter()
            .take_while(|s| s.is_spotify())
            .map(|s| s.id.clone())
            .collect();
        (uris, before)
    }

    /// Mueve una canción sin cambiar cuál es la actual.
    pub fn move_to(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || to >= self.items.len() {
            return;
        }
        let song = self.items.remove(from);
        self.items.insert(to, song);
        if self.shuffle {
            let place = self.order.remove(from);
            self.order.insert(to, place);
        }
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
        self.order.remove(i);
        self.index = self.index.map(|current| current - usize::from(i < current));
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot(self.items.clone(), self.order.clone(), self.index, self.shuffle)
    }

    /// Recupera una copia. Si mientras tanto cambió la canción, la conserva.
    pub fn restore(&mut self, Snapshot(items, order, index, shuffle): Snapshot) {
        let current = self.current().cloned();
        self.items = items;
        self.order = order;
        self.index = index;
        self.shuffle = shuffle;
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

    /// La que sigue, sin cambiar de canción.
    pub fn peek(&self, auto: bool) -> Option<&Song> {
        self.items.get(self.next_index(auto)?)
    }

    fn next_index(&self, auto: bool) -> Option<usize> {
        let len = self.items.len();
        if len == 0 {
            return None;
        }
        let i = self.index.unwrap_or(0);
        if auto && self.repeat == Repeat::One {
            return Some(i);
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
        queue.set_upcoming(Vec::new());
        assert_eq!(queue.items().len(), 2);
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

    #[test]
    fn shuffle_keeps_the_current_song_and_can_be_undone() {
        let songs: Vec<Song> = (0..40).map(|i| song(&format!("{i}"), &format!("{i}"), i)).collect();
        let titles = |q: &Queue| q.items().iter().map(|s| s.title.clone()).collect::<Vec<_>>();
        let mut queue = Queue::new(songs, 5);
        let before = titles(&queue);
        queue.set_shuffle(true);
        assert_eq!(queue.current().unwrap().title, "5");
        assert_ne!(titles(&queue), before);
        // Revuelve todas, también las que estaban antes de la actual.
        assert_eq!(queue.index(), Some(0));
        assert_eq!(queue.upcoming().len(), 39);

        // Los cambios hechos con el aleatorio se conservan al apagarlo.
        queue.add_next(song("x", "x", 1));
        queue.add(vec![song("y", "y", 1)]);
        let gone = queue.items()[20].title.clone();
        queue.remove(20);
        queue.set_shuffle(false);
        let mut expected = before;
        expected.insert(6, "x".into());
        expected.push("y".into());
        expected.retain(|t| *t != gone);
        assert_eq!(titles(&queue), expected);
        assert_eq!(queue.current().unwrap().title, "5");
    }

    #[test]
    fn shuffled_list_starts_with_the_chosen_song() {
        let mut queue = mixed();
        queue.set_shuffle(true);
        queue.play_from(mixed().items().to_vec(), 2);
        assert_eq!(queue.index(), Some(0));
        assert_eq!(queue.current().unwrap().title, "c");
        assert_eq!(queue.upcoming().len(), 2);
    }
}
