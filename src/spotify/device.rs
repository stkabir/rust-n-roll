//! Dispositivo Spotify Connect: sesión de librespot + Player con un sink
//! propio que alimenta el anillo compartido con el pipeline de audio de la
//! app (resample 44.1→48, EQ y tap hacia el analizador).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::SessionConfig;
use librespot_core::session::Session;
use librespot_core::spotify_uri::SpotifyUri;
use librespot_playback::audio_backend::{Sink, SinkResult};
use librespot_playback::config::PlayerConfig;
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::mixer::NoOpVolume;
use librespot_playback::player::{Player, PlayerEvent};

/// Spotify entrega 44.1 kHz estéreo.
pub const SPOTIFY_RATE: u32 = 44_100;
pub const SPOTIFY_CHANNELS: u16 = 2;

/// Client ID nativo de Spotify ("keymaster"): el mismo que usa librespot por
/// defecto. Los tokens OAuth de apps de terceros NO sirven para la
/// autenticación nativa del AP — por eso el emparejamiento es zeroconf.
const SPOTIFY_KEYMASTER_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";

#[derive(Clone, Debug)]
pub enum DeviceCommand {
    /// URI `spotify:track:…`
    Load(String),
    Pause,
    Play,
    Seek(u32),
    Stop,
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum DeviceEvent {
    Connected(String),
    Error(String),
    /// Modo emparejamiento: el usuario debe elegir el dispositivo en Spotify.
    Pairing,
    Playing(String, u32),
    Paused(String, u32),
    EndOfTrack(String),
    Stopped,
}

/// Anillo entre el hilo del player de librespot y el hilo de audio de rodio.
pub struct SpotifyRing {
    buf: Mutex<VecDeque<f32>>,
    cap: usize,
    closed: AtomicBool,
}

impl SpotifyRing {
    pub fn new(cap: usize) -> Self {
        Self {
            buf: Mutex::new(VecDeque::with_capacity(cap.min(8192))),
            cap,
            closed: AtomicBool::new(false),
        }
    }

    fn write(&self, samples: &[f32]) {
        let mut buf = self.buf.lock().unwrap();
        for s in samples {
            while buf.len() >= self.cap {
                buf.pop_front();
            }
            buf.push_back(*s);
        }
    }

    /// Saca hasta `max` muestras (entrelazadas, 2 canales).
    pub fn drain(&self, out: &mut Vec<f32>, max: usize) {
        let mut buf = self.buf.lock().unwrap();
        let n = buf.len().min(max);
        out.extend(buf.drain(..n));
    }

    pub fn is_empty(&self) -> bool {
        self.buf.lock().unwrap().is_empty()
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }

    pub fn reopen(&self) {
        self.closed.store(false, Ordering::Relaxed);
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    pub fn clear(&self) {
        self.buf.lock().unwrap().clear();
    }
}

/// Sink de librespot: convierte a f32 y empuja al anillo.
struct RnrSink {
    ring: Arc<SpotifyRing>,
}

impl Sink for RnrSink {
    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        match packet {
            AudioPacket::Samples(samples) => {
                let samples_f32 = converter.f64_to_f32(&samples);
                self.ring.write(&samples_f32);
            }
            AudioPacket::Raw(_) => {}
        }
        Ok(())
    }
}

/// Manejo del dispositivo: el Player de librespot corre en su hilo con un
/// runtime de tokio; los comandos son sincrónicos y los eventos llegan por
/// canal a la UI.
pub struct Device {
    player: Arc<Player>,
    pub ring: Arc<SpotifyRing>,
    cmd_tx: mpsc::Sender<DeviceCommand>,
    _thread: JoinHandle<()>,
}

/// Marca de depuración directa a archivo (bypass del logger).
fn dev_mark(s: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::temp_dir().join("rnr-device.log"))
    {
        use std::io::Write;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let _ = writeln!(f, "{nanos} {s}");
    }
}

impl Device {
    /// Client ID nativo de Spotify ("keymaster"): el mismo que usa librespot
    /// por defecto. Los tokens OAuth de apps de terceros NO sirven para la
    /// autenticación nativa del AP — por eso el emparejamiento es zeroconf.
    const SPOTIFY_KEYMASTER_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";

    /// Levanta el dispositivo: con credenciales emparejadas (cache) conecta
    /// directo; si no, entra en modo emparejamiento (zeroconf) hasta que el
    /// usuario elija "Rust'n'Roll" en su app de Spotify.
    pub fn start(
        cache_dir: PathBuf,
        ring_cap: usize,
    ) -> anyhow::Result<(Arc<Device>, mpsc::Receiver<DeviceEvent>)> {
        let (event_tx, event_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (player_tx, player_rx) = mpsc::channel::<Arc<Player>>();
        let ring = Arc::new(SpotifyRing::new(ring_cap));
        let sink_ring = ring.clone();

        let thread = std::thread::Builder::new()
            .name("rnr-spotify".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        let _ = event_tx.send(DeviceEvent::Error(format!("runtime: {err}")));
                        return;
                    }
                };
                rt.block_on(async move {
                    let device_id = uuid::Uuid::new_v4().as_hyphenated().to_string();
                    let mut session_config = SessionConfig::default();
                    session_config.client_id =
                        SPOTIFY_KEYMASTER_CLIENT_ID.to_owned();
                    let cache = Cache::new(
                        Some(cache_dir.join("spotify-credentials.json")),
                        None,
                        None,
                        None,
                    )
                    .ok();

                    let session = Session::new(session_config, cache.clone());

                    // Credenciales emparejadas previamente → conexión directa.
                    let mut paired = false;
                    if let Some(cache) = &cache
                        && let Some(creds) = cache.credentials()
                    {
                        log::info!(
                            "Spotify: credenciales emparejadas para {}",
                            creds.username.as_deref().unwrap_or("?")
                        );
                        dev_mark("conectando con credenciales de cache");
                        paired = true;
                        let connect_result = session.connect(creds, true).await;
                        if let Err(err) = connect_result {
                            dev_mark(&format!("paso cache-err: {err}"));
                            log::error!("librespot connect falló: {err}");
                            paired = false;
                        }
                    }

                    // Sin credenciales: emparejamiento por zeroconf.
                    if !paired {
                        use futures_util::StreamExt;

                        dev_mark("emparejamiento zeroconf");
                        let _ = event_tx.send(DeviceEvent::Pairing);
                        let mut discovery = match librespot_discovery::Discovery::builder(
                            device_id.clone(),
                            SPOTIFY_KEYMASTER_CLIENT_ID.to_owned(),
                        )
                        .name("Rust'n'Roll")
                        .device_type(librespot_discovery::DeviceType::Computer)
                        .launch()
                        {
                            Ok(discovery) => discovery,
                            Err(err) => {
                                dev_mark(&format!("discovery-err: {err}"));
                                let _ = event_tx.send(DeviceEvent::Error(format!(
                                    "No se pudo iniciar el emparejamiento: {err}"
                                )));
                                return;
                            }
                        };

                        let next = tokio::time::timeout(
                            Duration::from_secs(180),
                            discovery.next(),
                        )
                        .await;
                        let creds = match next {
                            Ok(Some(creds)) => creds,
                            Ok(None) => {
                                let _ = event_tx.send(DeviceEvent::Error(
                                    "emparejamiento cancelado".into(),
                                ));
                                return;
                            }
                            Err(_) => {
                                let _ = event_tx.send(DeviceEvent::Error(
                                    "nadie emparejó el dispositivo en 3 minutos".into(),
                                ));
                                return;
                            }
                        };
                        log::info!(
                            "Spotify: emparejado con {}",
                            creds.username.as_deref().unwrap_or("?")
                        );
                        if let Err(err) = session.connect(creds, true).await {
                            dev_mark(&format!("paso pair-connect-err: {err}"));
                            log::error!("librespot connect falló: {err}");
                            let _ = event_tx.send(DeviceEvent::Error(format!(
                                "No se pudo conectar: {err}"
                            )));
                            return;
                        }
                    }

                    dev_mark("paso conectado");

                    let mut player_config = PlayerConfig::default();
                    player_config.normalisation = false;
                    player_config.position_update_interval =
                        Some(Duration::from_millis(500));

                    let task_ring = sink_ring.clone();
                    let sink_for_closure = task_ring.clone();
                    let player = Player::new(
                        player_config,
                        session.clone(),
                        Box::new(NoOpVolume),
                        move || Box::new(RnrSink { ring: sink_for_closure.clone() }),
                    );
                    let device_player = player.clone();
                    let _ = player_tx.send(device_player);
                    log::info!("dispositivo: Player creado");
                    let mut event_rx = player.get_player_event_channel();
                    let session_for_shutdown = session.clone();
                    let ev_tx = event_tx.clone();

                    // Bucle de comandos y eventos, en el futuro principal del
                    // runtime: vive mientras el Device (cmd_tx) exista.
                    log::info!("dispositivo: bucle de eventos iniciado");
                    loop {
                        // Comandos de la UI (canal estándar, no bloqueando).
                        loop {
                            match cmd_rx.try_recv() {
                                Ok(DeviceCommand::Load(uri)) => {
                                    task_ring.clear();
                                    task_ring.reopen();
                                    match SpotifyUri::from_uri(&uri) {
                                        Ok(track_uri) => player.load(track_uri, true, 0),
                                        Err(err) => {
                                            log::warn!("URI inválida {uri}: {err}");
                                        }
                                    }
                                }
                                Ok(DeviceCommand::Pause) => player.pause(),
                                Ok(DeviceCommand::Play) => player.play(),
                                Ok(DeviceCommand::Seek(ms)) => player.seek(ms),
                                Ok(DeviceCommand::Stop) => {
                                    player.stop();
                                    task_ring.close();
                                }
                                Ok(DeviceCommand::Shutdown) => {
                                    player.stop();
                                    session_for_shutdown.shutdown();
                                    task_ring.close();
                                    return;
                                }
                                Err(mpsc::TryRecvError::Empty) => break,
                                Err(mpsc::TryRecvError::Disconnected) => {
                                    player.stop();
                                    session_for_shutdown.shutdown();
                                    return;
                                }
                            }
                        }

                        // Eventos del player (canal de tokio, no bloqueando).
                        loop {
                            match event_rx.try_recv() {
                                Ok(PlayerEvent::Playing { track_id, position_ms, .. }) => {
                                    if let Ok(uri) = track_id.to_uri() {
                                        let _ =
                                            ev_tx.send(DeviceEvent::Playing(uri, position_ms));
                                    }
                                }
                                Ok(PlayerEvent::Paused { track_id, position_ms, .. }) => {
                                    if let Ok(uri) = track_id.to_uri() {
                                        let _ =
                                            ev_tx.send(DeviceEvent::Paused(uri, position_ms));
                                    }
                                }
                                Ok(PlayerEvent::EndOfTrack { track_id, .. }) => {
                                    if let Ok(uri) = track_id.to_uri() {
                                        task_ring.close();
                                        let _ = ev_tx.send(DeviceEvent::EndOfTrack(uri));
                                    }
                                }
                                Ok(PlayerEvent::Stopped { .. }) => {
                                    task_ring.close();
                                    let _ = ev_tx.send(DeviceEvent::Stopped);
                                }
                                Ok(_) => {}
                                Err(_) => break,
                            }
                        }

                        tokio::time::sleep(Duration::from_millis(16)).await;
                    }
                });
            })?;

        let device = Arc::new(Device {
            player: player_rx
                .recv()
                .map_err(|_| anyhow::anyhow!("el hilo de Spotify murió"))?,
            ring,
            cmd_tx,
            _thread: thread,
        });
        Ok((device, event_rx))
    }

    pub fn load(&self, uri: &str) {
        let _ = self.cmd_tx.send(DeviceCommand::Load(uri.to_owned()));
    }

    pub fn pause(&self) {
        let _ = self.cmd_tx.send(DeviceCommand::Pause);
    }

    pub fn play(&self) {
        let _ = self.cmd_tx.send(DeviceCommand::Play);
    }

    pub fn seek(&self, position_ms: u32) {
        self.ring.clear();
        let _ = self.cmd_tx.send(DeviceCommand::Seek(position_ms));
    }

    pub fn stop(&self) {
        let _ = self.cmd_tx.send(DeviceCommand::Stop);
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(DeviceCommand::Shutdown);
    }
}
