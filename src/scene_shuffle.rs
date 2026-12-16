//! Escenas aleatorias: el visor cambia de escena solo, con un fundido a
//! negro. Es el modo aleatorio de Veeet (`shuffle.rs`), con una duración
//! propia por escena.
//!
//! Al cumplirse el tiempo espera al próximo golpe (como mucho [`BEAT_WAIT`]),
//! apaga la escena, cambia a mitad del fundido y la vuelve a encender.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Espera máxima a un golpe antes de cambiar igual.
const BEAT_WAIT: f32 = 4.0;

/// Rangos de los ajustes.
pub const INTERVAL: std::ops::RangeInclusive<f32> = 5.0..=600.0;
pub const FADE: std::ops::RangeInclusive<f32> = 0.0..=3.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneShuffleCfg {
    pub enabled: bool,
    /// Segundos en cada escena, salvo las que tienen los suyos.
    pub interval_secs: f32,
    /// Al cumplirse el tiempo, esperar al próximo golpe.
    pub wait_for_beat: bool,
    /// Duración del fundido a negro (salida + entrada).
    pub fade_secs: f32,
    /// Entran todas las escenas, también las que se agreguen después.
    pub all: bool,
    /// Ids que entran cuando `all` es falso.
    pub scenes: Vec<String>,
    /// Segundos propios de algunas escenas, por id.
    pub durations: BTreeMap<String, f32>,
}

impl Default for SceneShuffleCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_secs: 45.0,
            wait_for_beat: true,
            fade_secs: 0.5,
            all: true,
            scenes: Vec::new(),
            durations: BTreeMap::new(),
        }
    }
}

impl SceneShuffleCfg {
    /// Cuánto dura la escena `id`.
    pub fn duration_for(&self, id: &str) -> f32 {
        self.durations.get(id).copied().unwrap_or(self.interval_secs)
    }

    pub fn includes(&self, id: &str) -> bool {
        self.all || self.scenes.iter().any(|s| s == id)
    }

    /// Ids que entran, en el orden de `all_ids`.
    pub fn candidates<'a>(&self, all_ids: &[&'a str]) -> Vec<&'a str> {
        all_ids.iter().copied().filter(|id| self.includes(id)).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Playing,
    /// Se cumplió el tiempo: esperando el golpe.
    Waiting(f32),
    FadingOut(f32),
    FadingIn(f32),
}

pub struct SceneShuffle {
    phase: Phase,
    /// Segundos en la escena actual.
    elapsed: f32,
    rng: u32,
}

/// Resultado de un paso.
pub struct Step {
    /// Multiplicador de brillo (1 = normal, 0 = negro).
    pub fade: f32,
    /// Toca cambiar de escena ahora (la pantalla está en negro).
    pub switch: bool,
}

impl SceneShuffle {
    pub fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0x1234_5678);
        Self { phase: Phase::Playing, elapsed: 0.0, rng: seed | 1 }
    }

    /// Se eligió una escena a mano: el próximo cambio cuenta desde ya.
    pub fn restart(&mut self) {
        self.elapsed = 0.0;
        if matches!(self.phase, Phase::Waiting(_)) {
            self.phase = Phase::Playing;
        }
    }

    /// Pasar a la siguiente escena ya.
    pub fn skip(&mut self) {
        if matches!(self.phase, Phase::Playing | Phase::Waiting(_)) {
            self.phase = Phase::FadingOut(0.0);
        }
    }

    /// `duration`: los segundos de la escena que se ve.
    pub fn step(&mut self, dt: f32, cfg: &SceneShuffleCfg, duration: f32, beat: bool) -> Step {
        let half = (cfg.fade_secs * 0.5).max(0.0);
        let mut switch = false;
        if !cfg.enabled {
            // Apagado a mitad de un fundido: termina de encender.
            self.phase = match self.phase {
                Phase::FadingOut(t) => Phase::FadingIn((half - t).max(0.0)),
                Phase::Waiting(_) => Phase::Playing,
                other => other,
            };
            self.elapsed = 0.0;
        }
        self.phase = match self.phase {
            Phase::Playing => {
                self.elapsed += dt;
                if cfg.enabled && self.elapsed >= duration {
                    if cfg.wait_for_beat { Phase::Waiting(0.0) } else { Phase::FadingOut(0.0) }
                } else {
                    Phase::Playing
                }
            }
            Phase::Waiting(w) => {
                let w = w + dt;
                if beat || w >= BEAT_WAIT { Phase::FadingOut(0.0) } else { Phase::Waiting(w) }
            }
            Phase::FadingOut(t) => {
                let t = t + dt;
                if t >= half {
                    switch = true;
                    self.elapsed = 0.0;
                    Phase::FadingIn(0.0)
                } else {
                    Phase::FadingOut(t)
                }
            }
            Phase::FadingIn(t) => {
                let t = t + dt;
                if t >= half { Phase::Playing } else { Phase::FadingIn(t) }
            }
        };
        let fade = match self.phase {
            Phase::FadingOut(t) if half > 0.0 => 1.0 - t / half,
            Phase::FadingIn(t) if half > 0.0 => t / half,
            Phase::FadingIn(_) => 1.0,
            Phase::FadingOut(_) => 0.0,
            Phase::Playing | Phase::Waiting(_) => 1.0,
        };
        Step { fade: fade.clamp(0.0, 1.0), switch }
    }

    /// La próxima escena al azar entre `candidates`, sin repetir la actual.
    pub fn pick<'a>(&mut self, candidates: &[&'a str], current: &str) -> Option<&'a str> {
        let others: Vec<&'a str> = candidates.iter().copied().filter(|id| *id != current).collect();
        if others.is_empty() {
            return None;
        }
        Some(others[(self.random() * others.len() as f32) as usize % others.len()])
    }

    fn random(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> SceneShuffleCfg {
        SceneShuffleCfg {
            enabled: true,
            interval_secs: 1.0,
            wait_for_beat: false,
            fade_secs: 0.4,
            ..SceneShuffleCfg::default()
        }
    }

    /// Segundos hasta el primer cambio, en pasos de 0.05 s.
    fn time_to_switch(shuffle: &mut SceneShuffle, cfg: &SceneShuffleCfg, duration: f32) -> f32 {
        let mut t = 0.0;
        while t < 100.0 {
            t += 0.05;
            if shuffle.step(0.05, cfg, duration, false).switch {
                return t;
            }
        }
        f32::INFINITY
    }

    #[test]
    fn never_repeats_current() {
        let mut shuffle = SceneShuffle::new();
        for _ in 0..50 {
            assert_eq!(shuffle.pick(&["a", "b"], "a"), Some("b"));
        }
        assert_eq!(shuffle.pick(&["a"], "a"), None);
    }

    #[test]
    fn switches_at_the_middle_of_the_fade() {
        let cfg = cfg();
        let mut shuffle = SceneShuffle::new();
        let t = time_to_switch(&mut shuffle, &cfg, cfg.interval_secs);
        assert!((1.15..1.3).contains(&t), "{t}");
    }

    #[test]
    fn a_scene_with_its_own_time_lasts_longer() {
        let mut cfg = cfg();
        cfg.durations.insert("b".into(), 3.0);
        assert_eq!(cfg.duration_for("a"), 1.0);
        let t = time_to_switch(&mut SceneShuffle::new(), &cfg, cfg.duration_for("b"));
        assert!(t > 3.0, "{t}");
    }

    #[test]
    fn disabled_never_switches() {
        let cfg = SceneShuffleCfg { enabled: false, ..cfg() };
        assert_eq!(time_to_switch(&mut SceneShuffle::new(), &cfg, 1.0), f32::INFINITY);
    }

    #[test]
    fn only_chosen_scenes_enter() {
        let cfg = SceneShuffleCfg { all: false, scenes: vec!["b".into()], ..cfg() };
        assert_eq!(cfg.candidates(&["a", "b", "c"]), ["b"]);
    }
}
