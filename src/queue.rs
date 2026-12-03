//! Cola de reproducción: archivos locales, aleatorio y repetir.

use std::path::PathBuf;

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

pub struct Queue {
    items: Vec<PathBuf>,
    index: Option<usize>,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Generador para el aleatorio.
    rng: SmallRng,
}

impl Queue {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            index: None,
            shuffle: false,
            repeat: Repeat::Off,
            rng: SmallRng::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    pub fn current(&self) -> Option<&PathBuf> {
        self.index.and_then(|i| self.items.get(i))
    }

    pub fn current_index(&self) -> Option<usize> {
        self.index
    }

    /// Agrega archivos a la cola; devuelve el índice del primero agregado.
    pub fn add(&mut self, paths: Vec<PathBuf>) -> Option<usize> {
        let first = self.items.len();
        let mut added = 0;
        for path in paths {
            if path.is_file() && !self.items.contains(&path) {
                self.items.push(path);
                added += 1;
            }
        }
        if added == 0 {
            return None;
        }
        Some(first)
    }

    /// Reemplaza la cola con una lista y arranca en el índice dado.
    pub fn play_from(&mut self, paths: Vec<PathBuf>, start: Option<usize>) {
        self.items = paths;
        self.index = start.filter(|i| *i < self.items.len()).or(if self.items.is_empty() {
            None
        } else {
            Some(0)
        });
    }

    /// Siguiente pista. `auto` = terminó por sí sola (respeta repeat).
    /// Devuelve el path a reproducir, o `None` si la cola se terminó.
    pub fn next(&mut self, auto: bool) -> Option<PathBuf> {
        if self.items.is_empty() {
            return None;
        }
        let next_index = match self.shuffle {
            true => {
                if self.items.len() == 1 {
                    0
                } else {
                    let current = self.index.unwrap_or(0);
                    let candidates: Vec<usize> =
                        (0..self.items.len()).filter(|i| *i != current).collect();
                    candidates[self.rng.below(candidates.len())]
                }
            }
            false => match self.index {
                None => 0,
                Some(i) => {
                    if i + 1 < self.items.len() {
                        i + 1
                    } else if self.repeat == Repeat::All || !auto {
                        // El avance automático respeta repeat; el manual
                        // salta siempre.
                        0
                    } else {
                        return None;
                    }
                }
            },
        };
        self.index = Some(next_index);
        self.items.get(next_index).cloned()
    }

    pub fn prev(&mut self) -> Option<PathBuf> {
        if self.items.is_empty() {
            return None;
        }
        let i = self.index.unwrap_or(1);
        let prev_index = if i == 0 { self.items.len() - 1 } else { i - 1 };
        self.index = Some(prev_index);
        self.items.get(prev_index).cloned()
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.index = None;
    }
}
