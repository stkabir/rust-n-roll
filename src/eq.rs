//! Ecualizador de 10 bandas (biquads de pico, RBJ) aplicado en el hilo de
//! audio, después del resampler y antes del tap.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

pub const EQ_BANDS: [f32; 10] = [
    31.5, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

pub const EQ_LABELS: [&str; 10] =
    ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];

/// Rango de los sliders, en dB.
pub const EQ_RANGE: f32 = 12.0;

/// Parámetros compartidos entre UI y hilo de audio.
pub struct EqShared {
    pub enabled: AtomicBool,
    pub gains: Mutex<[f32; 10]>,
    /// Se incrementa en cada cambio: los biquads se recalculan solo entonces.
    pub version: AtomicU64,
}

impl EqShared {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            gains: Mutex::new([0.0; 10]),
            version: AtomicU64::new(0),
        }
    }

    pub fn set(&self, enabled: bool, gains: [f32; 10]) {
        self.enabled.store(enabled, Ordering::Relaxed);
        *self.gains.lock().unwrap() = gains;
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    pub fn gains(&self) -> [f32; 10] {
        *self.gains.lock().unwrap()
    }
}

/// Biquad de pico (RBJ Audio EQ Cookbook).
#[derive(Clone, Copy)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    pub fn peak(f0: f32, q: f32, gain_db: f32, sample_rate: u32) -> Self {
        // Sin ganancia: identidad (pasabanda perfecto).
        if gain_db.abs() < 0.05 || f0 >= sample_rate as f32 * 0.45 {
            return Self::identity();
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * f0 / sample_rate as f32;
        let alpha = w0.sin() / (2.0 * q);
        let cos_w0 = w0.cos();

        let a0 = 1.0 + alpha / a;
        let b0 = (1.0 + alpha * a) / a0;
        let b1 = (-2.0 * cos_w0) / a0;
        let b2 = (1.0 - alpha * a) / a0;
        let a1 = (-2.0 * cos_w0) / a0;
        let a2 = (1.0 - alpha / a) / a0;

        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x
            + self.b1 * self.x1
            + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }

    /// Ganancia del filtro a esa frecuencia, en dB.
    pub fn gain_at(&self, frequency: f32, sample_rate: u32) -> f32 {
        let w = 2.0 * std::f32::consts::PI * frequency / sample_rate as f32;
        let power = |c0: f32, c1: f32, c2: f32| {
            let re = c0 + c1 * w.cos() + c2 * (2.0 * w).cos();
            let im = c1 * w.sin() + c2 * (2.0 * w).sin();
            re * re + im * im
        };
        10.0 * (power(self.b0, self.b1, self.b2) / power(1.0, self.a1, self.a2)).log10()
    }

    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }
}

/// Un filtro por banda.
pub fn filters(gains: &[f32; 10], sample_rate: u32) -> [Biquad; 10] {
    std::array::from_fn(|i| Biquad::peak(EQ_BANDS[i], 1.1, gains[i], sample_rate))
}

/// Estado del EQ para una pista: filtros por canal, recalculados solo cuando
/// cambia la versión compartida.
pub struct EqStage {
    rate: u32,
    filters: Vec<[Biquad; 10]>,
    version: u64,
}

impl EqStage {
    pub fn new(rate: u32, channels: usize) -> Self {
        Self {
            rate,
            filters: vec![[Biquad::identity(); 10]; channels],
            version: 0,
        }
    }

    pub fn update(&mut self, shared: &EqShared) {
        let version = shared.version.load(Ordering::Relaxed);
        if version == self.version {
            return;
        }
        self.version = version;
        self.filters.fill(filters(&shared.gains(), self.rate));
    }

    pub fn apply(&mut self, frame: &mut [f32]) {
        for (ch, sample) in frame.iter_mut().enumerate() {
            if let Some(chain) = self.filters.get_mut(ch) {
                let mut x = *sample;
                for biquad in chain.iter_mut() {
                    x = biquad.process(x);
                }
                *sample = x;
            }
        }
    }

    pub fn reset(&mut self) {
        for chain in self.filters.iter_mut() {
            for biquad in chain.iter_mut() {
                biquad.reset();
            }
        }
    }
}

pub const PRESETS: [&str; 5] = ["Plano", "Bajos", "Agudos", "Rock", "Vocal"];

/// Presets rápidos del EQ.
pub fn preset_gains(name: &str) -> [f32; 10] {
    match name {
        "Bajos" => [8.0, 7.0, 5.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "Agudos" => [0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 5.0, 7.0, 8.0, 8.0],
        "Rock" => [6.0, 5.0, 3.0, 1.0, -1.0, -1.0, 1.0, 3.0, 5.0, 6.0],
        "Vocal" => [-3.0, -2.0, 0.0, 3.0, 5.0, 5.0, 3.0, 0.0, -2.0, -3.0],
        _ => [0.0; 10],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_matches_the_gain_of_its_band() {
        let mut gains = [0.0; 10];
        gains[5] = 6.0;
        let filters = filters(&gains, 48_000);
        let at = |frequency| filters.iter().map(|f| f.gain_at(frequency, 48_000)).sum::<f32>();
        assert!((at(1000.0) - 6.0).abs() < 0.1);
        assert!(at(31.5).abs() < 0.1);
    }
}
