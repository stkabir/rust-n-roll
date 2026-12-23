//! Motor de reproducción: archivos locales → PCM de alta calidad → salida.
//!
//! Pipeline: `archivo → rodio Decoder (symphonia, f32) → rubato Fft (si la tasa
//! del archivo ≠ la del dispositivo) → canales de la salida` es un `Track`. El
//! `Deck` une o mezcla los `Track` seguidos, aplica el ecualizador y copia el
//! resultado al tap (mezcla mono hacia el analizador de Veeet).
//!
//! Solo se remuestrea cuando la tasa del archivo difiere de la del
//! dispositivo; con FLAC a 48 kHz sobre un dispositivo de 48 kHz el audio
//! pasa bit a bit sin tocar nada.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rodio::decoder::Decoder;
use rodio::source::SeekError;
use rodio::stream::{DeviceSinkBuilder, MixerDeviceSink};
use rodio::{Player, Source};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};

use crate::eq::{EqShared, EqStage};
use crate::spotify::device::{SpotifyRing, SPOTIFY_CHANNELS, SPOTIFY_RATE};

/// Tamaño del anillo del tap: ~0.34 s de mono a 48 kHz.
const TAP_CAP: usize = 16_384;
/// Cuadros que se procesan juntos.
const BLOCK: usize = 512;

/// Anillo compartido entre el hilo de audio y el analizador de la UI.
pub struct TapRing {
    buf: Mutex<VecDeque<f32>>,
    cap: usize,
}

impl TapRing {
    fn new(cap: usize) -> Self {
        Self { buf: Mutex::new(VecDeque::with_capacity(cap + BLOCK)), cap }
    }

    /// Mezcla a mono los cuadros entrelazados y los empuja al anillo.
    fn push(&self, samples: &[f32], channels: usize) {
        let mut buf = self.buf.lock().unwrap_or_else(PoisonError::into_inner);
        buf.extend(samples.chunks_exact(channels).map(|f| f.iter().sum::<f32>() / channels as f32));
        let extra = buf.len().saturating_sub(self.cap);
        buf.drain(..extra);
    }

    /// Saca hasta `max` muestras mono (las más viejas primero).
    pub fn drain_upto(&self, max: usize) -> Vec<f32> {
        let mut buf = self.buf.lock().unwrap_or_else(PoisonError::into_inner);
        let n = buf.len().min(max);
        buf.drain(..n).collect()
    }

    pub fn clear(&self) {
        self.buf.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

/// Formato de la salida.
#[derive(Clone, Copy)]
pub struct Format {
    rate: u32,
    channels: usize,
}

/// Lo que comparten la app y el `Deck` que suena.
#[derive(Default)]
struct Link {
    /// Archivo que sigue, ya abierto.
    next: Mutex<Option<Track>>,
    /// Empezó a sonar el que seguía.
    switched: AtomicBool,
    /// Cuadros que lleva el archivo actual.
    played: AtomicU64,
}

/// Nombres de las salidas de audio conectadas.
pub fn output_devices() -> Vec<String> {
    use rodio::cpal::traits::HostTrait;
    let mut names: Vec<String> = rodio::cpal::default_host()
        .output_devices()
        .map(|devices| devices.filter_map(|d| device_name(&d)).collect())
        .unwrap_or_default();
    names.sort();
    names.dedup();
    names
}

fn find_output(name: &str) -> Option<rodio::cpal::Device> {
    use rodio::cpal::traits::HostTrait;
    rodio::cpal::default_host()
        .output_devices()
        .ok()?
        .find(|d| device_name(d).as_deref() == Some(name))
}

fn device_name(device: &rodio::cpal::Device) -> Option<String> {
    use rodio::cpal::traits::DeviceTrait;
    device.description().ok().map(|d| d.name().to_owned())
}

/// ¿Este aviso de cpal obliga a abrir la salida otra vez?
///
/// Si se sigue la predeterminada, `StreamInvalidated` suele avisar solo que
/// cambió: Windows mueve el audio a la nueva. Reabrir en ese momento, mientras
/// las salidas siguen cambiando, puede dejarlo en la equivocada.
fn stops_output(kind: rodio::cpal::ErrorKind, follows_default: bool) -> bool {
    use rodio::cpal::ErrorKind;
    match kind {
        ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => false,
        ErrorKind::StreamInvalidated => !follows_default,
        _ => true,
    }
}

/// Salida de audio + cola de pistas + tap hacia el analizador.
pub struct Engine {
    _sink: MixerDeviceSink,
    /// La salida dejó de funcionar (p. ej. se desconectaron los audífonos).
    failed: Arc<AtomicBool>,
    /// Nombre del dispositivo abierto.
    device: String,
    player: Player,
    tap: Arc<TapRing>,
    eq: Arc<EqShared>,
    /// Cuadros que se mezclan dos archivos seguidos.
    crossfade: Arc<AtomicU32>,
    /// Enlace con el `Deck` que suena.
    link: RefCell<Arc<Link>>,
    format: Format,
}

impl Engine {
    /// Abre `device` por su nombre, o el predeterminado si es `None` o ya no
    /// está conectado.
    pub fn new(device: Option<&str>) -> anyhow::Result<Self> {
        let failed = Arc::new(AtomicBool::new(false));
        let on_error = |follows_default: bool| {
            let failed = failed.clone();
            move |err: rodio::cpal::Error| {
                if stops_output(err.kind(), follows_default) {
                    log::error!("Falló la salida de audio: {err}");
                    failed.store(true, Ordering::Relaxed);
                } else {
                    log::warn!("Aviso de la salida de audio: {err}");
                }
            }
        };
        let open = |output: rodio::cpal::Device, follows_default: bool| {
            DeviceSinkBuilder::from_device(output).and_then(|builder| {
                builder.with_error_callback(on_error(follows_default)).open_sink_or_fallback()
            })
        };
        let chosen = device.and_then(|name| {
            let found = find_output(name);
            if found.is_none() {
                log::warn!("No está la salida \"{name}\"; se usa la predeterminada");
            }
            found
        });
        let follows_default = chosen.is_none();
        let chosen = chosen.or_else(|| {
            use rodio::cpal::traits::HostTrait;
            rodio::cpal::default_host().default_output_device()
        });
        let opened = chosen.map(|output| {
            let name = device_name(&output).unwrap_or_default();
            open(output, follows_default).map(|sink| (sink, name))
        });
        let (sink, device) = match opened {
            Some(Ok(opened)) => opened,
            failure => {
                if let Some(Err(err)) = failure {
                    log::warn!("No se pudo abrir la salida: {err}; se prueban las demás");
                }
                use rodio::cpal::traits::HostTrait;
                rodio::cpal::default_host()
                    .output_devices()?
                    .find_map(|output| {
                        let name = device_name(&output).unwrap_or_default();
                        open(output, false).ok().map(|sink| (sink, name))
                    })
                    .ok_or_else(|| anyhow::anyhow!("ninguna salida de audio se pudo abrir"))?
            }
        };
        let format = Format {
            rate: sink.config().sample_rate().get(),
            channels: sink.config().channel_count().get() as usize,
        };
        let player = Player::connect_new(sink.mixer());
        log::info!("Dispositivo: \"{device}\" · {} Hz · {} canales · f32", format.rate, format.channels);
        Ok(Self {
            _sink: sink,
            failed,
            device,
            player,
            tap: Arc::new(TapRing::new(TAP_CAP)),
            eq: Arc::new(EqShared::new()),
            crossfade: Arc::default(),
            link: RefCell::default(),
            format,
        })
    }

    /// ¿Dejó de funcionar la salida? Hay que abrir otro `Engine`.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Nombre del dispositivo que suena; vacío si no se supo.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// Tasa a la que el sink consume muestras (la del dispositivo).
    pub fn output_rate(&self) -> u32 {
        self.format.rate
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn tap(&self) -> &Arc<TapRing> {
        &self.tap
    }

    /// Parámetros compartidos del ecualizador (UI → hilo de audio).
    pub fn eq(&self) -> Arc<EqShared> {
        self.eq.clone()
    }

    /// Segundos que se mezclan dos archivos seguidos; 0 los une sin pausa.
    pub fn set_crossfade(&self, secs: f32) {
        self.crossfade.store((secs * self.format.rate as f32) as u32, Ordering::Relaxed);
    }

    /// Detiene lo que suena y reproduce un archivo. Devuelve su duración.
    pub fn play_file(&self, path: &Path) -> anyhow::Result<Option<Duration>> {
        let track = Track::open(path, self.format)?;
        let duration = track.duration();
        self.start(track);
        Ok(duration)
    }

    /// Conecta el anillo de Spotify como fuente (44.1 kHz estéreo).
    pub fn play_spotify(&self, ring: Arc<SpotifyRing>) {
        let input = Input::Spotify(ring);
        self.start(Track::new(input, SPOTIFY_RATE, SPOTIFY_CHANNELS as usize, self.format));
    }

    fn start(&self, track: Track) {
        let link = Arc::new(Link::default());
        let deck = Deck::new(
            track,
            link.clone(),
            self.crossfade.clone(),
            self.eq.clone(),
            self.tap.clone(),
            self.format,
        );
        self.link.replace(link);
        // `clear` saca la pista anterior sin bloquear por mucho (el skip
        // ocurre en ~5 ms) y pausa; `play` reanuda con la nueva.
        self.player.clear();
        self.player.append(deck);
        self.player.play();
    }

    /// Deja listo el archivo que sigue al actual.
    pub fn set_next(&self, track: Track) {
        *self.link.borrow().next.lock().unwrap_or_else(PoisonError::into_inner) = Some(track);
    }

    /// Descarta el archivo que seguía. `false` si ya empezó a sonar.
    pub fn clear_next(&self) -> bool {
        let next = self.link.borrow().next.lock().unwrap_or_else(PoisonError::into_inner).take();
        next.is_some()
    }

    /// Avisa una vez cuando empieza a sonar el archivo que seguía.
    pub fn switched(&self) -> bool {
        self.link.borrow().switched.swap(false, Ordering::AcqRel)
    }

    /// Saca la fuente actual y deja la salida en pausa.
    pub fn stop(&self) {
        self.player.clear();
    }

    pub fn play(&self) {
        self.player.play();
    }

    pub fn pause(&self) {
        self.player.pause();
    }

    pub fn is_paused(&self) -> bool {
        self.player.is_paused()
    }

    /// La cola se agotó: la pista terminó de sonar.
    pub fn ended(&self) -> bool {
        self.player.empty()
    }

    /// De 0 a 1. El oído no percibe el volumen en línea recta: la curva reparte
    /// el cambio a lo largo de toda la barra.
    pub fn set_volume(&self, v: f32) {
        self.player.set_volume(v.clamp(0.0, 1.0).powi(3));
    }

    pub fn position(&self) -> Duration {
        let played = self.link.borrow().played.load(Ordering::Relaxed);
        Duration::from_secs_f64(played as f64 / self.format.rate as f64)
    }

    pub fn seek(&self, pos: Duration) -> Result<(), SeekError> {
        self.player.try_seek(pos)
    }
}

/// Origen del audio: archivo local o anillo de Spotify.
enum Input {
    Decoder(Box<Decoder<BufReader<File>>>),
    Spotify(Arc<SpotifyRing>),
}

impl Input {
    /// Agrega hasta `count` muestras. Solo un archivo puede entregar menos: el
    /// anillo completa con silencio (carga o cambio de pista), para que la
    /// fuente siga viva.
    fn read(&mut self, out: &mut Vec<f32>, count: usize) {
        match self {
            Self::Decoder(decoder) => out.extend(decoder.by_ref().take(count)),
            Self::Spotify(ring) => {
                let end = out.len() + count;
                ring.drain(out, count);
                out.resize(end, 0.0);
            }
        }
    }
}

/// Remuestreo a la tasa de la salida.
struct Resample {
    fft: Fft<f32>,
    buf: Vec<f32>,
    /// Salida por cada cuadro de entrada.
    ratio: f64,
    /// Silencio inicial del filtro que falta por quitar.
    delay: usize,
    read: u64,
    written: u64,
}

/// Una canción en el formato de la salida.
pub struct Track {
    input: Input,
    channels: usize,
    format: Format,
    /// `None` cuando la tasa ya coincide y el audio pasa sin tocar.
    resample: Option<Resample>,
    in_buf: Vec<f32>,
    /// Muestras listas, entrelazadas en los canales de la salida.
    out: Vec<f32>,
    pos: usize,
    done: bool,
}

impl Track {
    /// Abre un archivo. Puede tardar: lee su encabezado del disco.
    pub fn open(path: &Path, format: Format) -> anyhow::Result<Self> {
        let decoder = Decoder::try_from(File::open(path)?)?;
        let (rate, channels) = (decoder.sample_rate().get(), decoder.channels().get() as usize);
        Ok(Self::new(Input::Decoder(Box::new(decoder)), rate, channels, format))
    }

    fn new(input: Input, rate: u32, channels: usize, format: Format) -> Self {
        let resample = if rate == format.rate {
            log::info!("Pista a {rate} Hz: pasa sin remuestrear");
            None
        } else {
            log::info!("Resampleando {rate} → {} Hz con rubato Fft", format.rate);
            let (from, to) = (rate as usize, format.rate as usize);
            Fft::<f32>::new(from, to, 1024, channels, FixedSync::Input)
                .inspect_err(|err| log::warn!("No se pudo crear el resampler: {err}"))
                .ok()
                .map(|fft| Resample {
                    // Con longitud real, no solo capacidad: se escribe por índice.
                    buf: vec![0.0; fft.output_frames_max() * channels],
                    ratio: to as f64 / from as f64,
                    delay: fft.output_delay(),
                    read: 0,
                    written: 0,
                    fft,
                })
        };
        Self {
            input,
            channels,
            format,
            resample,
            in_buf: Vec::new(),
            out: Vec::new(),
            pos: 0,
            done: false,
        }
    }

    pub fn duration(&self) -> Option<Duration> {
        match &self.input {
            Input::Decoder(decoder) => decoder.total_duration(),
            Input::Spotify(_) => None,
        }
    }

    /// Siguiente cuadro, o `None` al terminar.
    fn frame(&mut self) -> Option<&[f32]> {
        while self.pos >= self.out.len() {
            if self.done {
                return None;
            }
            self.out.clear();
            self.pos = 0;
            self.fill();
        }
        let start = self.pos;
        self.pos += self.format.channels;
        Some(&self.out[start..self.pos])
    }

    /// Prepara más cuadros, o marca `done`.
    fn fill(&mut self) {
        let need = self.resample.as_ref().map_or(BLOCK, |r| r.fft.input_frames_next());
        self.in_buf.clear();
        self.input.read(&mut self.in_buf, need * self.channels);
        let frames = self.in_buf.len() / self.channels;
        let ready = match &mut self.resample {
            None => {
                self.done = frames < need;
                &self.in_buf[..frames * self.channels]
            }
            Some(resample) => match resample.process(&self.in_buf, frames, self.channels) {
                Ok((range, done)) => {
                    self.done = done;
                    &resample.buf[range]
                }
                Err(err) => {
                    log::warn!("Falló el resampler: {err:#}");
                    self.done = true;
                    &[]
                }
            },
        };
        for frame in ready.chunks_exact(self.channels) {
            remix(frame, self.format.channels, &mut self.out);
        }
    }

    fn seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        if let Input::Decoder(decoder) = &mut self.input {
            decoder.try_seek(pos)?;
        }
        self.out.clear();
        self.pos = 0;
        self.done = false;
        if let Some(resample) = &mut self.resample {
            resample.fft.reset();
            resample.delay = resample.fft.output_delay();
            resample.read = 0;
            resample.written = 0;
        }
        Ok(())
    }
}

impl Resample {
    /// Convierte un bloque. Devuelve qué parte de `buf` sirve y si ya es el
    /// final: el filtro retiene un poco de audio, y al acabar el archivo hay
    /// que empujarlo con silencio para que no falte ni sobre nada.
    fn process(
        &mut self,
        input: &[f32],
        frames: usize,
        channels: usize,
    ) -> anyhow::Result<(std::ops::Range<usize>, bool)> {
        let ending = frames < self.fft.input_frames_next();
        let capacity = self.fft.output_frames_max();
        let source = InterleavedSlice::new(input, channels, frames)?;
        let mut target = InterleavedSlice::new_mut(&mut self.buf, channels, capacity)?;
        let indexing = Indexing::new().partial_len(frames);
        let (_, made) = self.fft.process_into_buffer(&source, &mut target, Some(&indexing))?;

        let skip = self.delay.min(made);
        self.delay -= skip;
        self.read += frames as u64;
        let mut useful = made - skip;
        let mut done = false;
        if ending {
            let left = ((self.read as f64 * self.ratio).round() as u64).saturating_sub(self.written);
            done = left <= useful as u64;
            useful = useful.min(left as usize);
        }
        self.written += useful as u64;
        Ok((skip * channels..(skip + useful) * channels, done))
    }
}

/// Pasa un cuadro a los canales de la salida. Si tiene menos, los demás quedan
/// en silencio y el mono va en los dos frontales; si tiene más, se promedian.
fn remix(frame: &[f32], channels: usize, out: &mut Vec<f32>) {
    match frame {
        [mono] => out.extend((0..channels).map(|ch| if ch < 2 { *mono } else { 0.0 })),
        _ if frame.len() <= channels => {
            out.extend_from_slice(frame);
            out.extend(std::iter::repeat_n(0.0, channels - frame.len()));
        }
        _ => out.extend((0..channels).map(|ch| {
            let picked = frame[ch..].iter().step_by(channels);
            let count = picked.len() as f32;
            picked.sum::<f32>() / count
        })),
    }
}

/// Canción que se apaga mientras entra la siguiente.
struct Fade {
    track: Track,
    at: u64,
    length: u64,
}

/// Fuente de rodio: la canción que suena y el paso a la que sigue.
struct Deck {
    track: Track,
    fade: Option<Fade>,
    link: Arc<Link>,
    crossfade: Arc<AtomicU32>,
    eq: Arc<EqShared>,
    eq_stage: EqStage,
    tap: Arc<TapRing>,
    format: Format,
    /// Cuadros que lleva `track`.
    played: u64,
    out: Vec<f32>,
    pos: usize,
}

impl Deck {
    fn new(
        track: Track,
        link: Arc<Link>,
        crossfade: Arc<AtomicU32>,
        eq: Arc<EqShared>,
        tap: Arc<TapRing>,
        format: Format,
    ) -> Self {
        Self {
            track,
            fade: None,
            link,
            crossfade,
            eq,
            eq_stage: EqStage::new(format.rate, format.channels),
            tap,
            format,
            played: 0,
            out: Vec::with_capacity(BLOCK * format.channels),
            pos: 0,
        }
    }

    /// Pasa a la canción que sigue, si está lista. Devuelve la anterior.
    fn switch(&mut self) -> Option<Track> {
        // Mientras la app la está cambiando, seguir sin esperar.
        let next = self.link.next.try_lock().ok()?.take()?;
        self.played = 0;
        self.link.switched.store(true, Ordering::Release);
        Some(std::mem::replace(&mut self.track, next))
    }

    /// Empieza la mezcla cuando falta lo que dura, sin pasar de media canción.
    fn start_fade(&mut self) {
        let crossfade = self.crossfade.load(Ordering::Relaxed) as u64;
        if crossfade == 0 || self.fade.is_some() {
            return;
        }
        let Some(duration) = self.track.duration() else {
            return;
        };
        let total = (duration.as_secs_f64() * self.format.rate as f64) as u64;
        let left = total.saturating_sub(self.played);
        if left > 0
            && left <= crossfade.min(total / 2)
            && let Some(track) = self.switch()
        {
            self.fade = Some(Fade { track, at: 0, length: left });
        }
    }

    fn fill(&mut self) {
        self.out.clear();
        self.pos = 0;
        self.start_fade();
        while self.out.len() < BLOCK * self.format.channels {
            let start = self.out.len();
            let Some(frame) = self.track.frame() else {
                // Sin pausa: el cuadro que sigue ya es de la otra canción.
                if self.switch().is_some() {
                    continue;
                }
                break;
            };
            self.out.extend_from_slice(frame);
            self.played += 1;
            if let Some(fade) = &mut self.fade {
                let (rising, falling) =
                    (fade.at as f32 / fade.length as f32 * FRAC_PI_2).sin_cos();
                let old = fade.track.frame().unwrap_or(&[]);
                for (i, sample) in self.out[start..].iter_mut().enumerate() {
                    *sample = *sample * rising + old.get(i).unwrap_or(&0.0) * falling;
                }
                fade.at += 1;
                if fade.at >= fade.length {
                    self.fade = None;
                }
            }
        }
        if self.eq.enabled.load(Ordering::Relaxed) {
            self.eq_stage.update(&self.eq);
            for frame in self.out.chunks_exact_mut(self.format.channels) {
                self.eq_stage.apply(frame);
            }
        }
        self.tap.push(&self.out, self.format.channels);
        self.link.played.store(self.played, Ordering::Relaxed);
    }
}

impl Iterator for Deck {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.pos >= self.out.len() {
            self.fill();
        }
        let sample = self.out.get(self.pos).copied();
        self.pos += 1;
        sample
    }
}

impl Source for Deck {
    fn current_span_len(&self) -> Option<usize> {
        // Tasa y canales fijos, aunque cambie la canción.
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        rodio::ChannelCount::new(self.format.channels as u16).expect("canales > 0")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        rodio::SampleRate::new(self.format.rate).expect("tasa > 0")
    }

    fn total_duration(&self) -> Option<Duration> {
        // La de la canción actual no sirve: puede haber otra después.
        None
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.track.seek(pos)?;
        self.fade = None;
        self.played = (pos.as_secs_f64() * self.format.rate as f64) as u64;
        self.link.played.store(self.played, Ordering::Relaxed);
        self.out.clear();
        self.pos = 0;
        self.eq_stage.reset();
        self.tap.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: Format = Format { rate: 48_000, channels: 2 };

    fn deck(track: Track, crossfade: u32) -> Deck {
        Deck::new(
            track,
            Arc::default(),
            Arc::new(AtomicU32::new(crossfade)),
            Arc::new(EqShared::new()),
            Arc::new(TapRing::new(TAP_CAP)),
            OUTPUT,
        )
    }

    /// WAV mono de 16 bits con un valor constante.
    fn wav(name: &str, rate: u32, frames: u32, value: i16) -> Track {
        let path = std::env::temp_dir().join(format!("rnr-{}-{name}.wav", std::process::id()));
        let size = frames * 2;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + size).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend([1, 0, 1, 0]);
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * 2).to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend(size.to_le_bytes());
        bytes.extend((0..frames).flat_map(|_| value.to_le_bytes()));
        std::fs::write(&path, bytes).unwrap();
        let track = Track::open(&path, OUTPUT).unwrap();
        std::fs::remove_file(path).unwrap();
        track
    }

    #[test]
    fn only_real_failures_reopen_the_output() {
        use rodio::cpal::ErrorKind;
        assert!(!stops_output(ErrorKind::StreamInvalidated, true));
        assert!(stops_output(ErrorKind::StreamInvalidated, false));
        for follows_default in [true, false] {
            assert!(stops_output(ErrorKind::DeviceNotAvailable, follows_default));
            assert!(!stops_output(ErrorKind::Xrun, follows_default));
        }
    }

    /// Una fuente de 44.1 kHz debe seguir viva en un dispositivo de 48 kHz.
    #[test]
    fn resampled_source_keeps_producing_audio() {
        let ring = Arc::new(SpotifyRing::new(100_000));
        ring.write(&[0.5; 20_000]);
        let track = Track::new(Input::Spotify(ring), SPOTIFY_RATE, 2, OUTPUT);
        let samples: Vec<f32> = deck(track, 0).take(30_000).collect();
        assert_eq!(samples.len(), 30_000);
        assert!(samples.iter().any(|s| (s - 0.5).abs() < 0.05));
    }

    #[test]
    fn any_source_fits_any_output() {
        for source in 1..=8 {
            for channels in 1..=8 {
                let mut out = Vec::new();
                remix(&vec![0.5; source], channels, &mut out);
                assert_eq!(out.len(), channels);
                assert!(out.iter().all(|s| *s == 0.5 || *s == 0.0));
                assert_eq!(out[0], 0.5);
            }
        }
    }

    #[test]
    fn songs_follow_each_other_without_a_gap() {
        // También con remuestreo, que retrasa el audio.
        for rate in [48_000, 44_100] {
            let mut deck = deck(wav(&format!("a{rate}"), rate, rate / 2, 16_384), 0);
            *deck.link.next.lock().unwrap() = Some(wav(&format!("b{rate}"), rate, rate / 2, 16_384));
            let samples: Vec<f32> = deck.by_ref().collect();
            assert_eq!(samples.len(), 96_000);
            assert!(deck.link.switched.load(Ordering::Relaxed));
            assert_eq!(deck.link.played.load(Ordering::Relaxed), 24_000);
            let around = &samples[47_000..49_000];
            assert!(around.iter().all(|s| *s > 0.2), "hay silencio a {rate} Hz");
        }
    }

    #[test]
    fn crossfade_overlaps_both_songs() {
        let mut deck = deck(wav("c", 48_000, 48_000, 16_384), 12_000);
        *deck.link.next.lock().unwrap() = Some(wav("d", 48_000, 48_000, 0));
        let samples: Vec<f32> = deck.by_ref().collect();
        let frames = samples.len() / 2;
        // Empieza en el límite de un bloque.
        assert!((84_000..84_000 + BLOCK).contains(&frames), "{frames}");
        assert_eq!(samples[35_000 * 2], 0.5);
        let middle = samples[42_000 * 2];
        assert!((0.3..0.4).contains(&middle), "{middle}");
        assert_eq!(samples[49_000 * 2], 0.0);
    }

    #[test]
    fn seeking_moves_the_position() {
        let mut deck = deck(wav("e", 44_100, 44_100, 16_384), 0);
        deck.try_seek(Duration::from_millis(500)).unwrap();
        assert_eq!(deck.link.played.load(Ordering::Relaxed), 24_000);
        let frames = deck.count() / 2;
        assert!(frames.abs_diff(24_000) < 1200, "{frames}");
    }
}
