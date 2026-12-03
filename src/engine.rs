//! Motor de reproducción: archivos locales → PCM de alta calidad → salida.
//!
//! Pipeline por pista:
//! `archivo → rodio Decoder (symphonia, f32) → rubato Fft (si la tasa del
//! archivo ≠ la del dispositivo) → re-canalización al formato del sink →
//! tap (mezcla mono hacia el analizador de Veeet) → Player de rodio`.
//!
//! Solo se remuestrea cuando la tasa del archivo difiere de la del
//! dispositivo; con FLAC a 48 kHz sobre un dispositivo de 48 kHz el audio
//! pasa bit a bit sin tocar nada.

use std::collections::VecDeque;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::{Arc, Mutex};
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

/// Anillo compartido entre el hilo de audio y el analizador de la UI.
pub struct TapRing {
    buf: Mutex<VecDeque<f32>>,
    cap: usize,
}

impl TapRing {
    fn new(cap: usize) -> Self {
        Self {
            buf: Mutex::new(VecDeque::with_capacity(cap.min(4096))),
            cap,
        }
    }

    /// Mezcla un cuadro entrelazado a mono y lo empuja al anillo.
    fn push_frame(&self, frame: &[f32]) {
        let mono = frame.iter().sum::<f32>() / frame.len() as f32;
        let mut buf = self.buf.lock().unwrap();
        while buf.len() >= self.cap {
            buf.pop_front();
        }
        buf.push_back(mono);
    }

    /// Saca hasta `max` muestras mono (las más viejas primero).
    pub fn drain_upto(&self, max: usize) -> Vec<f32> {
        let mut buf = self.buf.lock().unwrap();
        let n = buf.len().min(max);
        buf.drain(..n).collect()
    }

    pub fn clear(&self) {
        self.buf.lock().unwrap().clear();
    }
}

/// Metadatos de la pista en reproducción.
#[derive(Clone, Debug)]
pub struct TrackInfo {
    pub path: std::path::PathBuf,
    /// Tasa de muestreo del archivo.
    pub rate: u32,
    /// Canales del archivo.
    pub channels: u16,
    pub duration: Option<Duration>,
}

impl TrackInfo {
    pub fn title(&self) -> String {
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Sin pista".to_string())
    }
}

/// Salida de audio + cola de pistas + tap hacia el analizador.
pub struct Engine {
    _sink: MixerDeviceSink,
    player: Player,
    tap: Arc<TapRing>,
    eq: Arc<EqShared>,
    out_rate: u32,
    out_channels: u16,
}

impl Engine {
    pub fn new() -> anyhow::Result<Self> {
        let sink = DeviceSinkBuilder::open_default_sink()?;
        let out_rate = sink.config().sample_rate().get();
        let out_channels = sink.config().channel_count().get();
        let player = Player::connect_new(sink.mixer());
        log::info!("Dispositivo: {out_rate} Hz · {out_channels} canales · f32");
        Ok(Self {
            _sink: sink,
            player,
            tap: Arc::new(TapRing::new(TAP_CAP)),
            eq: Arc::new(EqShared::new()),
            out_rate,
            out_channels,
        })
    }

    /// Tasa a la que el sink consume muestras (la del dispositivo).
    pub fn output_rate(&self) -> u32 {
        self.out_rate
    }

    pub fn tap(&self) -> &Arc<TapRing> {
        &self.tap
    }

    /// Parámetros compartidos del ecualizador (UI → hilo de audio).
    pub fn eq(&self) -> Arc<EqShared> {
        self.eq.clone()
    }

    /// Detiene lo que suena y reproduce un archivo.
    pub fn play_file(&self, path: &Path) -> anyhow::Result<TrackInfo> {
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        let decoder = Decoder::try_from(reader)?;
        let file_rate = decoder.sample_rate();
        let file_channels = decoder.channels();
        let duration = decoder.total_duration();

        let source = Pipeline::new(
            PipeSource::Decoder(decoder),
            file_rate.get(),
            file_channels.get(),
            self.out_rate,
            self.out_channels,
            self.tap.clone(),
            Some(self.eq.clone()),
        );

        // `clear` saca la pista anterior sin bloquear por mucho (el skip
        // ocurre en ~5 ms) y pausa; `play` reanuda con la nueva.
        self.player.clear();
        self.player.append(source);
        self.player.play();

        Ok(TrackInfo {
            path: path.to_path_buf(),
            rate: file_rate.get(),
            channels: file_channels.get(),
            duration,
        })
    }

    /// Conecta el anillo de Spotify como fuente (44.1 kHz estéreo).
    pub fn play_spotify(&self, ring: Arc<SpotifyRing>) {
        let source = Pipeline::new(
            PipeSource::Spotify { ring },
            SPOTIFY_RATE,
            SPOTIFY_CHANNELS,
            self.out_rate,
            self.out_channels,
            self.tap.clone(),
            Some(self.eq.clone()),
        );
        self.player.clear();
        self.player.append(source);
        self.player.play();
    }

    /// Saca la fuente de Spotify de rodio (cuando vuelve a local).
    pub fn stop_playback(&self) {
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

    pub fn set_volume(&self, v: f32) {
        self.player.set_volume(v.clamp(0.0, 1.0));
    }

    pub fn position(&self) -> Duration {
        self.player.get_pos()
    }

    pub fn seek(&self, pos: Duration) -> Result<(), SeekError> {
        self.player.try_seek(pos)
    }
}

/// Origen de cuadros del pipeline: archivo local o anillo de Spotify.
enum PipeSource {
    Decoder(Decoder<BufReader<File>>),
    Spotify { ring: Arc<SpotifyRing> },
}

/// Fuente de rodio que convierte el origen al formato del sink y alimenta el
/// tap. Implementa `try_seek` re-inicializando el resampler.
struct Pipeline {
    source: PipeSource,
    file_channels: usize,
    out_channels: usize,
    out_rate: u32,
    /// `None` cuando la tasa ya coincide y el audio pasa sin tocar.
    resampler: Option<Fft<f32>>,
    /// Ecualizador (comparte parámetros con la UI vía `EqShared`).
    eq: Option<Arc<EqShared>>,
    eq_stage: Option<EqStage>,
    in_buf: Vec<f32>,
    out_buf: Vec<f32>,
    /// Cuadros ya en canales de salida, listos para emitirse.
    pending: VecDeque<Vec<f32>>,
    cur_frame: Option<Vec<f32>>,
    cur_idx: usize,
    /// Muestras acumuladas del anillo de Spotify (interrelazadas).
    sp_buf: Vec<f32>,
    sp_pos: usize,
    tap: Arc<TapRing>,
    done: bool,
}

impl Pipeline {
    fn new(
        source: PipeSource,
        file_rate: u32,
        file_channels: u16,
        out_rate: u32,
        out_channels: u16,
        tap: Arc<TapRing>,
        eq: Option<Arc<EqShared>>,
    ) -> Self {
        let resampler = if file_rate == out_rate {
            log::info!("Pista a {file_rate} Hz: pasa sin remuestrear");
            None
        } else {
            log::info!("Resampleando {file_rate} → {out_rate} Hz con rubato Fft");
            match Fft::<f32>::new(
                file_rate as usize,
                out_rate as usize,
                1024,
                file_channels as usize,
                FixedSync::Input,
            ) {
                Ok(res) => Some(res),
                Err(err) => {
                    // Sin resampler el Mixer de rodio remuestrearía con
                    // interpolación lineal; preferimos avisar antes que
                    // degradar en silencio.
                    log::warn!("No se pudo crear el resampler: {err}");
                    None
                }
            }
        };

        let in_buf = Vec::with_capacity(resampler.as_ref().map_or(2, |r| r.input_frames_max() + 8) * file_channels as usize);
        let out_buf = Vec::with_capacity(
            resampler.as_ref().map_or(2, |r| r.output_frames_max() + 8) * file_channels as usize,
        );

        Self {
            source,
            file_channels: file_channels as usize,
            out_channels: out_channels as usize,
            out_rate,
            resampler,
            eq_stage: eq.as_ref().map(|_| EqStage::new(out_rate, out_channels as usize)),
            eq,
            in_buf,
            out_buf,
            pending: VecDeque::new(),
            cur_frame: None,
            cur_idx: 0,
            sp_buf: Vec::new(),
            sp_pos: 0,
            tap,
            done: false,
        }
    }

    /// Aplica el EQ a un cuadro de salida si está encendido.
    fn eq_apply(&mut self, frame: &mut [f32]) {
        if let (Some(shared), Some(stage)) = (&self.eq, &mut self.eq_stage) {
            if shared.enabled.load(std::sync::atomic::Ordering::Relaxed) {
                stage.update(shared);
                stage.apply(frame);
            }
        }
    }

    /// Rellena `pending` con más cuadros (o marca `done`).
    fn fill(&mut self) {
        if self.done {
            return;
        }
        let Some(res) = &mut self.resampler else {
            match self.next_frame_from_inner() {
                Some(frame) => {
                    let mut out = self.map_channels(&frame);
                    self.eq_apply(&mut out);
                    self.tap.push_frame(&out);
                    self.pending.push_back(out);
                }
                None => self.done = true,
            }
            return;
        };

        let need = res.input_frames_next();
        self.in_buf.clear();
        'collect: while self.in_buf.len() < need * self.file_channels {
            match &mut self.source {
                PipeSource::Decoder(decoder) => match decoder.next() {
                    Some(s) => self.in_buf.push(s),
                    None => break 'collect,
                },
                PipeSource::Spotify { ring } => {
                    if self.sp_pos >= self.sp_buf.len() {
                        self.sp_buf.clear();
                        self.sp_pos = 0;
                        if ring.is_empty() {
                            if ring.is_closed() {
                                break 'collect;
                            }
                            // Pausa o carga: llenar el chunk con silencio
                            // para mantener el hilo de audio alimentado.
                            while self.in_buf.len() < need * self.file_channels {
                                self.in_buf.push(0.0);
                            }
                            break 'collect;
                        }
                        ring.drain(&mut self.sp_buf, 8192);
                        if self.sp_buf.is_empty() {
                            while self.in_buf.len() < need * self.file_channels {
                                self.in_buf.push(0.0);
                            }
                            break 'collect;
                        }
                    }
                    let s = self.sp_buf[self.sp_pos];
                    self.sp_pos += 1;
                    self.in_buf.push(s);
                }
            }
        }
        let frames = self.in_buf.len() / self.file_channels;
        if frames == 0 {
            self.done = true;
            return;
        }

        let Ok(input_adapter) =
            InterleavedSlice::new(&self.in_buf, self.file_channels, frames)
        else {
            self.done = true;
            return;
        };
        let out_cap = res.output_frames_max();
        let Ok(mut out_adapter) =
            InterleavedSlice::new_mut(&mut self.out_buf, self.file_channels, out_cap)
        else {
            self.done = true;
            return;
        };
        let indexing = Indexing::new().partial_len(frames);
        match res.process_into_buffer(&input_adapter, &mut out_adapter, Some(&indexing)) {
            Ok((_read, written)) => {
                for f in 0..written {
                    let start = f * self.file_channels;
                    let end = start + self.file_channels;
                    let frame = &self.out_buf[start..end];
                    let mut out = self.map_channels(frame);
                    self.eq_apply(&mut out);
                    self.tap.push_frame(&out);
                    self.pending.push_back(out);
                }
                if frames < need {
                    // Se agotó el archivo: lo ya producido queda pendiente.
                    self.done = true;
                }
            }
            Err(err) => {
                log::warn!("Fallo el resampler: {err}");
                self.done = true;
            }
        }
    }

    /// Un cuadro entrelazado del origen, o `None` al agotarse.
    fn next_frame_from_inner(&mut self) -> Option<Vec<f32>> {
        match &mut self.source {
            PipeSource::Decoder(decoder) => {
                let mut frame = Vec::with_capacity(self.file_channels);
                for _ in 0..self.file_channels {
                    let s = decoder.next()?;
                    frame.push(s);
                }
                Some(frame)
            }
            PipeSource::Spotify { ring } => {
                let mut frame = Vec::with_capacity(self.file_channels);
                while frame.len() < self.file_channels {
                    if self.sp_pos >= self.sp_buf.len() {
                        self.sp_buf.clear();
                        self.sp_pos = 0;
                        if ring.is_empty() {
                            if ring.is_closed() {
                                return None;
                            }
                            // Pausa o carga: cuadro en silencio para que
                            // rodio siga vivo y la onda se aplane.
                            return Some(vec![0.0; self.file_channels]);
                        }
                        ring.drain(&mut self.sp_buf, 8192);
                    }
                    frame.push(self.sp_buf[self.sp_pos]);
                    self.sp_pos += 1;
                }
                Some(frame)
            }
        }
    }

    /// Re-canaliza un cuadro del archivo al canal count del sink.
    /// Para 5.1/7.1: canal par de salida = media de pares del archivo.
    fn map_channels(&self, frame: &[f32]) -> Vec<f32> {
        let src = self.file_channels;
        let dst = self.out_channels;
        if src == dst {
            return frame.to_vec();
        }
        if src == 1 && dst == 2 {
            return vec![frame[0], frame[0]];
        }
        if src == 2 && dst == 1 {
            return vec![(frame[0] + frame[1]) * 0.5];
        }
        let mut out = Vec::with_capacity(dst);
        for ch in 0..dst {
            let picked: Vec<f32> = frame[ch..].iter().step_by(dst).copied().collect();
            out.push(picked.iter().sum::<f32>() / picked.len() as f32);
        }
        out
    }
}

impl Iterator for Pipeline {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        loop {
            if self.cur_frame.is_none() {
                match self.pending.pop_front() {
                    Some(frame) => {
                        self.cur_frame = Some(frame);
                        self.cur_idx = 0;
                    }
                    None => {
                        if self.done {
                            return None;
                        }
                        self.fill();
                        continue;
                    }
                }
            }
            let frame = self.cur_frame.as_ref().unwrap();
            let s = frame[self.cur_idx];
            self.cur_idx += 1;
            if self.cur_idx >= frame.len() {
                self.cur_frame = None;
            }
            return Some(s);
        }
    }
}

impl Source for Pipeline {
    fn current_span_len(&self) -> Option<usize> {
        // Tasa y canales fijos durante toda la pista.
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        rodio::ChannelCount::new(self.out_channels as u16).expect("canales > 0")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        rodio::SampleRate::new(self.out_rate).expect("tasa > 0")
    }

    fn total_duration(&self) -> Option<Duration> {
        match &self.source {
            PipeSource::Decoder(decoder) => decoder.total_duration(),
            PipeSource::Spotify { .. } => None,
        }
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let r = match &mut self.source {
            PipeSource::Decoder(decoder) => decoder.try_seek(pos),
            PipeSource::Spotify { .. } => Ok(()),
        };
        self.pending.clear();
        self.cur_frame = None;
        self.cur_idx = 0;
        self.in_buf.clear();
        self.sp_buf.clear();
        self.sp_pos = 0;
        self.done = false;
        if let Some(res) = &mut self.resampler {
            res.reset();
        }
        if let Some(stage) = &mut self.eq_stage {
            stage.reset();
        }
        self.tap.clear();
        r
    }
}
