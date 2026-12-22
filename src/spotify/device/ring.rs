//! Anillo de audio entre librespot y rodio, el sink que lo llena y el
//! volumen compartido.

use super::*;

struct RingState {
    buf: VecDeque<f32>,
    closed: bool,
    /// Cambia con cada `reset`, para soltar a un escritor con audio viejo.
    generation: u64,
}

/// Anillo entre el hilo del player de librespot y el hilo de audio de rodio.
/// Cuando está lleno frena al decodificador: así librespot avanza a la
/// velocidad a la que suena la música, y pausar rodio pausa todo.
pub struct SpotifyRing {
    state: Mutex<RingState>,
    space: Condvar,
    cap: usize,
}

impl SpotifyRing {
    pub fn new(cap: usize) -> Self {
        Self {
            state: Mutex::new(RingState {
                buf: VecDeque::with_capacity(cap),
                closed: false,
                generation: 0,
            }),
            space: Condvar::new(),
            cap,
        }
    }

    /// Escribe todo, esperando espacio. Si el anillo se cierra o se vacía
    /// con `reset` mientras espera, descarta el resto.
    pub fn write(&self, mut samples: &[f32]) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let generation = state.generation;
        while !samples.is_empty() {
            if state.closed || state.generation != generation {
                return;
            }
            let n = samples.len().min(self.cap - state.buf.len());
            if n == 0 {
                state = self.space.wait(state).unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            state.buf.extend(&samples[..n]);
            samples = &samples[n..];
        }
    }

    /// Saca hasta `max` muestras (entrelazadas, 2 canales).
    pub fn drain(&self, out: &mut Vec<f32>, max: usize) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let n = state.buf.len().min(max);
        out.extend(state.buf.drain(..n));
        self.space.notify_all();
    }

    /// Vacía el anillo y vuelve a aceptar audio.
    pub(super) fn reset(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.buf.clear();
        state.closed = false;
        state.generation += 1;
        self.space.notify_all();
    }

    /// Vuelve a aceptar audio, sin tocar lo que falta por sonar.
    pub(super) fn open(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).closed = false;
    }

    /// Vacía el anillo y descarta todo lo que llegue hasta el próximo `reset`.
    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.buf.clear();
        state.closed = true;
        self.space.notify_all();
    }
}

/// Sink de librespot: convierte a f32 y empuja al anillo.
pub(super) struct RnrSink {
    pub(super) ring: Arc<SpotifyRing>,
}

impl Sink for RnrSink {
    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        if let AudioPacket::Samples(samples) = packet {
            self.ring.write(&converter.f64_to_f32(&samples));
        }
        Ok(())
    }
}

/// Volumen que comparten la app y los otros dispositivos. Lo aplica rodio.
pub(super) struct SharedVolume(pub(super) Arc<AtomicU16>);

impl Mixer for SharedVolume {
    fn open(_: MixerConfig) -> Result<Self, librespot_core::Error> {
        Ok(Self(Arc::default()))
    }

    fn volume(&self) -> u16 {
        self.0.load(Ordering::Relaxed)
    }

    fn set_volume(&self, volume: u16) {
        self.0.store(volume, Ordering::Relaxed);
    }
}
