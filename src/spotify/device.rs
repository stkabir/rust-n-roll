//! Reproducción de Spotify: sesión de librespot + Player con un sink propio
//! que alimenta el anillo compartido con el pipeline de audio de la app
//! (resample 44.1→48, EQ y tap hacia el analizador).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::Context;
use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::SessionConfig;
use librespot_core::error::ErrorKind;
use librespot_core::session::Session;
use librespot_core::spotify_uri::SpotifyUri;
use librespot_playback::audio_backend::{Sink, SinkResult};
use librespot_playback::config::PlayerConfig;
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::mixer::NoOpVolume;
use librespot_playback::player::{Player, PlayerEvent};
use tokio::sync::mpsc as async_mpsc;

use super::auth;

/// Spotify entrega 44.1 kHz estéreo.
pub const SPOTIFY_RATE: u32 = 44_100;
pub const SPOTIFY_CHANNELS: u16 = 2;

/// ~300 ms de audio: absorbe tirones sin retrasar los cambios de pista.
const RING_CAP: usize = SPOTIFY_RATE as usize * SPOTIFY_CHANNELS as usize * 3 / 10;

enum DeviceCommand {
    /// URI `spotify:track:…`; `flush` descarta lo que quede de la anterior.
    Load { uri: String, flush: bool },
    Seek(u32),
    Stop,
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum DeviceEvent {
    /// El navegador está abierto esperando que el usuario autorice.
    WaitingLogin,
    Connected(String),
    /// La conexión terminó; hay que crear otro `Device`.
    Error(String),
    Position(u32),
    EndOfTrack(String),
    Unavailable(String),
}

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
        let mut state = self.state.lock().unwrap();
        let generation = state.generation;
        while !samples.is_empty() {
            if state.closed || state.generation != generation {
                return;
            }
            let n = samples.len().min(self.cap - state.buf.len());
            if n == 0 {
                state = self.space.wait(state).unwrap();
                continue;
            }
            state.buf.extend(&samples[..n]);
            samples = &samples[n..];
        }
    }

    /// Saca hasta `max` muestras (entrelazadas, 2 canales).
    pub fn drain(&self, out: &mut Vec<f32>, max: usize) {
        let mut state = self.state.lock().unwrap();
        let n = state.buf.len().min(max);
        out.extend(state.buf.drain(..n));
        self.space.notify_all();
    }

    /// Vacía el anillo y vuelve a aceptar audio.
    fn reset(&self) {
        let mut state = self.state.lock().unwrap();
        state.buf.clear();
        state.closed = false;
        state.generation += 1;
        self.space.notify_all();
    }

    /// Vacía el anillo y descarta todo lo que llegue hasta el próximo `reset`.
    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.buf.clear();
        state.closed = true;
        self.space.notify_all();
    }
}

/// Sink de librespot: convierte a f32 y empuja al anillo.
struct RnrSink {
    ring: Arc<SpotifyRing>,
}

impl Sink for RnrSink {
    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        if let AudioPacket::Samples(samples) = packet {
            self.ring.write(&converter.f64_to_f32(&samples));
        }
        Ok(())
    }
}

/// Control del reproductor. La sesión y el player viven en su propio hilo;
/// los comandos enviados antes de conectar esperan en el canal.
pub struct Device {
    pub ring: Arc<SpotifyRing>,
    cmd_tx: async_mpsc::UnboundedSender<DeviceCommand>,
}

impl Device {
    /// Conecta en segundo plano. Sin credenciales guardadas abre el navegador,
    /// salvo que `allow_login` sea falso.
    pub fn start(
        config_dir: &Path,
        allow_login: bool,
    ) -> anyhow::Result<(Device, mpsc::Receiver<DeviceEvent>)> {
        let (event_tx, event_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = async_mpsc::unbounded_channel();
        let ring = Arc::new(SpotifyRing::new(RING_CAP));
        let thread_ring = ring.clone();
        let credentials_dir = credentials_dir(config_dir);

        std::thread::Builder::new()
            .name("rnr-spotify".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .context("no se pudo iniciar el runtime")
                    .and_then(|rt| {
                        rt.block_on(run(
                            credentials_dir,
                            allow_login,
                            thread_ring,
                            cmd_rx,
                            &event_tx,
                        ))
                    });
                if let Err(err) = result {
                    let _ = event_tx.send(DeviceEvent::Error(format!("{err:#}")));
                }
            })?;

        Ok((Device { ring, cmd_tx }, event_rx))
    }

    /// ¿Hay credenciales guardadas para conectar sin navegador?
    pub fn has_credentials(config_dir: &Path) -> bool {
        credentials_dir(config_dir).join("credentials.json").is_file()
    }

    pub fn load(&self, uri: &str, flush: bool) {
        self.send(DeviceCommand::Load { uri: uri.to_owned(), flush });
    }

    pub fn seek(&self, position_ms: u32) {
        self.send(DeviceCommand::Seek(position_ms));
    }

    pub fn stop(&self) {
        // Cerrar ya mismo: suelta al player si está esperando espacio.
        self.ring.close();
        self.send(DeviceCommand::Stop);
    }

    pub fn shutdown(&self) {
        self.ring.close();
        self.send(DeviceCommand::Shutdown);
    }

    fn send(&self, command: DeviceCommand) {
        let _ = self.cmd_tx.send(command);
    }
}

fn credentials_dir(config_dir: &Path) -> PathBuf {
    // Es una carpeta pese al nombre: librespot guarda credentials.json dentro.
    config_dir.join("spotify-credentials.json")
}

async fn run(
    credentials_dir: PathBuf,
    allow_login: bool,
    ring: Arc<SpotifyRing>,
    mut commands: async_mpsc::UnboundedReceiver<DeviceCommand>,
    events: &mpsc::Sender<DeviceEvent>,
) -> anyhow::Result<()> {
    let session = connect(credentials_dir, allow_login, events).await?;
    let _ = events.send(DeviceEvent::Connected(session.username()));

    let player_config = PlayerConfig {
        position_update_interval: Some(Duration::from_millis(500)),
        ..Default::default()
    };
    let sink_ring = ring.clone();
    let player = Player::new(
        player_config,
        session.clone(),
        Box::new(NoOpVolume),
        move || Box::new(RnrSink { ring: sink_ring }),
    );
    let mut player_events = player.get_player_event_channel();
    let mut health = tokio::time::interval(Duration::from_secs(3));

    let result = loop {
        tokio::select! {
            command = commands.recv() => match command {
                // Primero la orden y luego el anillo: al soltarse, el player
                // atiende la orden antes de decodificar más audio viejo.
                Some(DeviceCommand::Load { uri, flush }) => match SpotifyUri::from_uri(&uri) {
                    Ok(track) => {
                        player.load(track, true, 0);
                        if flush {
                            ring.reset();
                        }
                    }
                    Err(err) => {
                        log::warn!("URI inválida {uri}: {err}");
                        let _ = events.send(DeviceEvent::Unavailable(uri));
                    }
                },
                Some(DeviceCommand::Seek(ms)) => {
                    player.seek(ms);
                    ring.reset();
                }
                Some(DeviceCommand::Stop) => {
                    player.stop();
                    ring.close();
                }
                Some(DeviceCommand::Shutdown) | None => break Ok(()),
            },
            event = player_events.recv() => match event {
                Some(event) => {
                    if let Some(event) = translate(event) {
                        let _ = events.send(event);
                    }
                }
                None => break Err(anyhow::anyhow!("el reproductor de Spotify se detuvo")),
            },
            _ = health.tick() => {
                if session.is_invalid() {
                    break Err(anyhow::anyhow!("se perdió la conexión con Spotify"));
                }
            }
        }
    };

    // Cerrar antes de soltar el player: su Drop espera al hilo que escribe.
    ring.close();
    player.stop();
    session.shutdown();
    result
}

fn translate(event: PlayerEvent) -> Option<DeviceEvent> {
    match event {
        PlayerEvent::Playing { position_ms, .. }
        | PlayerEvent::Seeked { position_ms, .. }
        | PlayerEvent::PositionChanged { position_ms, .. } => {
            Some(DeviceEvent::Position(position_ms))
        }
        PlayerEvent::EndOfTrack { track_id, .. } => {
            track_id.to_uri().ok().map(DeviceEvent::EndOfTrack)
        }
        PlayerEvent::Unavailable { track_id, .. } => {
            track_id.to_uri().ok().map(DeviceEvent::Unavailable)
        }
        _ => None,
    }
}

/// Sesión con las credenciales guardadas o, si faltan o ya no sirven, con un
/// inicio de sesión en el navegador.
async fn connect(
    credentials_dir: PathBuf,
    allow_login: bool,
    events: &mpsc::Sender<DeviceEvent>,
) -> anyhow::Result<Session> {
    let cache = Cache::new(Some(credentials_dir), None, None, None)?;

    if let Some(credentials) = cache.credentials() {
        let session = Session::new(SessionConfig::default(), Some(cache.clone()));
        match session.connect(credentials, true).await {
            Ok(()) => return Ok(session),
            Err(err) if err.kind == ErrorKind::PermissionDenied && allow_login => {
                log::warn!("Spotify rechazó las credenciales guardadas: {err}");
            }
            Err(err) => return Err(err).context("no se pudo conectar con Spotify"),
        }
    }
    anyhow::ensure!(allow_login, "hay que iniciar sesión en Spotify");

    let _ = events.send(DeviceEvent::WaitingLogin);
    let config = SessionConfig::default();
    let client_id = config.client_id.clone();
    let token = tokio::task::spawn_blocking(move || auth::playback_token(&client_id)).await??;
    let session = Session::new(config, Some(cache));
    session
        .connect(Credentials::with_access_token(token), true)
        .await
        .context("no se pudo conectar con Spotify")?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_secs(2);

    /// Corre `f` en otro hilo y avisa al terminar, para detectar bloqueos.
    fn spawn(f: impl FnOnce() + Send + 'static) -> mpsc::Receiver<()> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            f();
            let _ = tx.send(());
        });
        rx
    }

    #[test]
    fn full_ring_waits_and_keeps_every_sample() {
        let ring = Arc::new(SpotifyRing::new(8));
        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let (writer, expected) = (ring.clone(), input.clone());
        let done = spawn(move || writer.write(&input));

        let mut out = Vec::new();
        let start = std::time::Instant::now();
        while out.len() < expected.len() && start.elapsed() < WAIT {
            ring.drain(&mut out, 6);
        }
        done.recv_timeout(WAIT).expect("el escritor quedó bloqueado");
        assert_eq!(out, expected);
    }

    #[test]
    fn close_and_reset_release_a_blocked_writer() {
        for release in [SpotifyRing::close, SpotifyRing::reset] {
            let ring = Arc::new(SpotifyRing::new(4));
            let writer = ring.clone();
            let done = spawn(move || writer.write(&[1.0; 10]));
            assert!(done.recv_timeout(Duration::from_millis(50)).is_err());

            release(&ring);
            done.recv_timeout(WAIT).expect("el escritor quedó bloqueado");
            let mut out = Vec::new();
            ring.drain(&mut out, 10);
            assert!(out.is_empty(), "quedó audio de la pista anterior");
        }
    }

    #[test]
    fn closed_ring_discards_until_reset() {
        let ring = SpotifyRing::new(4);
        ring.close();
        ring.write(&[1.0; 10]);
        ring.reset();
        ring.write(&[2.0; 2]);
        let mut out = Vec::new();
        ring.drain(&mut out, 10);
        assert_eq!(out, [2.0, 2.0]);
    }

    /// Prueba manual con la cuenta real: `cargo test live_playback -- --ignored --nocapture`.
    #[test]
    #[ignore = "necesita credenciales de Spotify y red"]
    fn live_playback() {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("info,librespot=debug"),
        )
        .try_init();
        let (device, events) = Device::start(&crate::config::Config::dir(), false).unwrap();
        let engine = crate::engine::Engine::new().unwrap();
        engine.set_volume(0.0);

        // La segunda vuelta cubre el cambio de canción mientras otra suena.
        for uri in ["spotify:track:4uLU6hMCjMI75M1A2tKUQC", "spotify:track:7qiZfU4dY1lWllzX7mPBI3"] {
            device.load(uri, true);
            engine.play_spotify(device.ring.clone());
            let (mut peak, mut position) = (0.0f32, 0);
            let start = std::time::Instant::now();
            while start.elapsed() < Duration::from_secs(8) {
                peak = engine.tap().drain_upto(48_000).iter().fold(peak, |p, s| p.max(s.abs()));
                while let Ok(event) = events.try_recv() {
                    println!("{:>6} ms  {event:?}", start.elapsed().as_millis());
                    if let DeviceEvent::Position(ms) = event {
                        position = ms;
                    }
                }
                std::thread::sleep(Duration::from_millis(16));
            }
            println!("{uri}: pico {peak}, posición {position} ms, paused={} ended={}", engine.is_paused(), engine.ended());
            assert!(peak > 0.01, "no llegó audio (pico {peak})");
            assert!(position > 3_000, "la posición no avanzó ({position} ms)");
        }
        device.shutdown();
    }
}
