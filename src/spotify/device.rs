//! Reproducción de Spotify. La app es un dispositivo de Spotify Connect: las
//! órdenes propias y las de otros dispositivos pasan por `Spirc`, que maneja al
//! Player de librespot. El audio va a un sink propio que alimenta el anillo compartido con el pipeline de audio de la app
//! (resample 44.1→48, EQ y tap hacia el analizador).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::Context;
use librespot_connect::{
    ConnectConfig, LoadContextOptions, LoadRequest, LoadRequestOptions, Options, PlayingTrack, Spirc,
};
use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::{DeviceType, SessionConfig};
use librespot_core::error::ErrorKind;
use librespot_core::session::Session;
use librespot_core::SpotifyUri;
use librespot_metadata::audio::{AudioItem, UniqueFields};
use librespot_playback::audio_backend::{Sink, SinkResult};
use librespot_playback::config::{NormalisationMethod, PlayerConfig};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::mixer::{Mixer, MixerConfig, NoOpVolume};
use librespot_playback::player::{Player, PlayerEvent};
use tokio::sync::mpsc as async_mpsc;

use super::auth;
use crate::song::Song;

/// Nombre con el que otros dispositivos ven a la app.
pub const DEVICE_NAME: &str = "Rust'n'Roll";

/// Spotify entrega 44.1 kHz estéreo.
pub const SPOTIFY_RATE: u32 = 44_100;
pub const SPOTIFY_CHANNELS: u16 = 2;

/// Canciones que siguen de las que se piden los datos para mostrarlas.
const MAX_UPCOMING: usize = 50;

/// ~300 ms de audio: absorbe tirones sin retrasar los cambios de pista.
const RING_CAP: usize = SPOTIFY_RATE as usize * SPOTIFY_CHANNELS as usize * 3 / 10;

/// Canciones que `Spirc` reproduce en orden, empezando por `index`.
#[derive(Debug)]
pub struct Run {
    pub uris: Vec<String>,
    pub index: usize,
    pub repeat_all: bool,
    pub repeat_one: bool,
    /// Solo lo muestra a los otros dispositivos: `uris` ya viene en el orden
    /// que se va a tocar.
    pub shuffle: bool,
    /// Milisegundo donde empieza la primera; distinto de 0 al rehacer la cola.
    pub seek_ms: u32,
    /// `false` la deja cargada en pausa.
    pub start_playing: bool,
}

enum DeviceCommand {
    Load(Run),
    Play,
    Pause,
    Next,
    Previous,
    Seek(u32),
    Shuffle(bool),
    Repeat { all: bool, one: bool },
    Volume(u16),
    /// Dejar de ser el dispositivo activo.
    Release,
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum DeviceEvent {
    /// El navegador está abierto esperando que el usuario autorice.
    WaitingLogin,
    Connected,
    /// La conexión terminó; hay que crear otro `Device`.
    Error(String),
    /// La app pasó a ser el dispositivo activo.
    Active,
    /// La música se fue a otro dispositivo, o la app la soltó.
    Released,
    /// Empezó o siguió sonando esta canción.
    Playing(Box<Song>, u32),
    Paused(u32),
    Position(u32),
    EndOfTrack(String),
    /// No queda nada por sonar; `true` si la última canción terminó completa.
    Stopped(bool),
    Unavailable(String),
    /// Otro dispositivo eligió qué suena; el orden ahora es suyo.
    Remote,
    /// La canción con esa URI y las que el reproductor tocará después.
    Upcoming(String, Vec<Song>),
    /// Cambios hechos en otro dispositivo.
    Shuffle(bool),
    Repeat { all: bool, one: bool },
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

    /// Vuelve a aceptar audio, sin tocar lo que falta por sonar.
    fn open(&self) {
        self.state.lock().unwrap().closed = false;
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

/// Volumen que comparten la app y los otros dispositivos. Lo aplica rodio.
struct SharedVolume(Arc<AtomicU16>);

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

/// Control del reproductor. La sesión y el player viven en su propio hilo;
/// los comandos enviados antes de conectar esperan en el canal.
pub struct Device {
    pub ring: Arc<SpotifyRing>,
    volume: Arc<AtomicU16>,
    cmd_tx: async_mpsc::UnboundedSender<DeviceCommand>,
}

impl Device {
    /// Conecta en segundo plano. Sin credenciales guardadas abre el navegador,
    /// salvo que `allow_login` sea falso.
    pub fn start(
        config_dir: &Path,
        allow_login: bool,
        volume: u16,
    ) -> anyhow::Result<(Device, mpsc::Receiver<DeviceEvent>)> {
        let (event_tx, event_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = async_mpsc::unbounded_channel();
        let ring = Arc::new(SpotifyRing::new(RING_CAP));
        let volume = Arc::new(AtomicU16::new(volume));
        let setup = Setup {
            credentials_dir: credentials_dir(config_dir),
            device_id: device_id(config_dir),
            allow_login,
            ring: ring.clone(),
            volume: volume.clone(),
        };

        std::thread::Builder::new()
            .name("rnr-spotify".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .context("no se pudo iniciar el runtime")
                    .and_then(|rt| {
                        rt.block_on(run(setup, cmd_rx, &event_tx))
                    });
                if let Err(err) = result {
                    let _ = event_tx.send(DeviceEvent::Error(format!("{err:#}")));
                }
            })?;

        Ok((Device { ring, volume, cmd_tx }, event_rx))
    }

    /// ¿Hay credenciales guardadas para conectar sin navegador?
    pub fn has_credentials(config_dir: &Path) -> bool {
        credentials_dir(config_dir).join("credentials.json").is_file()
    }

    pub fn load(&self, run: Run) {
        self.send(DeviceCommand::Load(run));
    }

    pub fn play(&self) {
        self.send(DeviceCommand::Play);
    }

    pub fn pause(&self) {
        self.send(DeviceCommand::Pause);
    }

    pub fn next(&self) {
        self.send(DeviceCommand::Next);
    }

    pub fn previous(&self) {
        self.send(DeviceCommand::Previous);
    }

    pub fn seek(&self, position_ms: u32) {
        self.send(DeviceCommand::Seek(position_ms));
    }

    pub fn set_shuffle(&self, on: bool) {
        self.send(DeviceCommand::Shuffle(on));
    }

    pub fn set_repeat(&self, all: bool, one: bool) {
        self.send(DeviceCommand::Repeat { all, one });
    }

    /// Volumen vigente, que otro dispositivo pudo haber cambiado.
    pub fn volume(&self) -> u16 {
        self.volume.load(Ordering::Relaxed)
    }

    pub fn set_volume(&self, volume: u16) {
        self.volume.store(volume, Ordering::Relaxed);
        self.send(DeviceCommand::Volume(volume));
    }

    pub fn release(&self) {
        // Cerrar ya mismo: suelta al player si está esperando espacio.
        self.ring.close();
        self.send(DeviceCommand::Release);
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

/// Identidad fija, para no aparecer como un dispositivo nuevo en cada arranque.
fn device_id(config_dir: &Path) -> String {
    let path = config_dir.join("device-id");
    if let Ok(id) = std::fs::read_to_string(&path)
        && uuid::Uuid::parse_str(&id).is_ok()
    {
        return id;
    }
    let id = uuid::Uuid::new_v4().to_string();
    if let Err(err) = std::fs::write(&path, &id) {
        log::warn!("No se pudo guardar {}: {err}", path.display());
    }
    id
}

struct Setup {
    credentials_dir: PathBuf,
    device_id: String,
    allow_login: bool,
    ring: Arc<SpotifyRing>,
    volume: Arc<AtomicU16>,
}

async fn run(
    setup: Setup,
    mut commands: async_mpsc::UnboundedReceiver<DeviceCommand>,
    events: &mpsc::Sender<DeviceEvent>,
) -> anyhow::Result<()> {
    let cache = Cache::new(Some(setup.credentials_dir.clone()), None, None, None)?;
    let saved = cache.credentials();
    let (credentials, was_saved) = match saved {
        Some(credentials) => (credentials, true),
        None => (login(setup.allow_login, events).await?, false),
    };
    let (spirc, task, player, session) = match connect(&setup, &cache, credentials).await {
        Err(err) if was_saved && setup.allow_login && err.kind == ErrorKind::PermissionDenied => {
            log::warn!("Spotify rechazó las credenciales guardadas: {err}");
            connect(&setup, &cache, login(true, events).await?).await
        }
        result => result,
    }
    .context("no se pudo conectar con Spotify")?;
    let mut player_events = player.get_player_event_channel();
    let mut upcoming = spirc.upcoming();
    // Datos de la cola en camino; se aborta si la cola cambia antes.
    let mut describing: Option<tokio::task::JoinHandle<()>> = None;
    let _ = events.send(DeviceEvent::Connected);

    let ring = &setup.ring;
    let mut translator = Translator::default();
    let mut task = std::pin::pin!(task);
    let result = loop {
        tokio::select! {
            command = commands.recv() => {
                let sent = match command {
                    Some(DeviceCommand::Load(run)) => load(&spirc, run),
                    Some(DeviceCommand::Play) => spirc.play(),
                    Some(DeviceCommand::Pause) => spirc.pause(),
                    Some(DeviceCommand::Next) => spirc.next(),
                    Some(DeviceCommand::Previous) => spirc.prev(),
                    Some(DeviceCommand::Seek(ms)) => spirc.set_position_ms(ms),
                    Some(DeviceCommand::Shuffle(on)) => spirc.shuffle(on),
                    Some(DeviceCommand::Repeat { all, one }) => {
                        spirc.repeat(all).and_then(|()| spirc.repeat_track(one))
                    }
                    Some(DeviceCommand::Volume(volume)) => spirc.set_volume(volume),
                    Some(DeviceCommand::Release) => spirc.disconnect(true),
                    Some(DeviceCommand::Shutdown) | None => break Ok(()),
                };
                if let Err(err) = sent {
                    break Err(err.into());
                }
            },
            event = player_events.recv() => match event {
                Some(event) => {
                    match event {
                        PlayerEvent::Seeked { .. } => ring.reset(),
                        // Si la anterior terminó sola, sus últimos milisegundos
                        // todavía deben sonar.
                        PlayerEvent::PlayRequestIdChanged { .. } if translator.ended => ring.open(),
                        PlayerEvent::PlayRequestIdChanged { .. } => ring.reset(),
                        _ => {}
                    }
                    if let Some(event) = translator.translate(event) {
                        let _ = events.send(event);
                    }
                }
                None => break Err(anyhow::anyhow!("el reproductor de Spotify se detuvo")),
            },
            Ok(()) = upcoming.changed() => {
                let now = upcoming.borrow_and_update().clone();
                if let Some(old) = describing.take() {
                    old.abort();
                }
                let (session, events) = (session.clone(), events.clone());
                describing = Some(tokio::spawn(async move {
                    let songs = describe(&session, &now.next).await;
                    let _ = events.send(DeviceEvent::Upcoming(now.current, songs));
                }));
            },
            () = &mut task => {
                break Err(anyhow::anyhow!("se perdió la conexión con Spotify"));
            }
        }
    };

    if let Some(task) = describing {
        task.abort();
    }
    // Cerrar antes de soltar el player: su Drop espera al hilo que escribe.
    ring.close();
    if result.is_ok() && spirc.shutdown().is_ok() {
        // Avisar a Spotify, para que el dispositivo deje de aparecer.
        let _ = tokio::time::timeout(Duration::from_secs(1), task).await;
    }
    player.stop();
    result
}

fn load(spirc: &Spirc, run: Run) -> Result<(), librespot_core::Error> {
    let options = LoadRequestOptions {
        start_playing: run.start_playing,
        seek_to: run.seek_ms,
        context_options: Some(LoadContextOptions::Options(Options {
            shuffle: run.shuffle,
            repeat: run.repeat_all,
            repeat_track: run.repeat_one,
        })),
        playing_track: Some(PlayingTrack::Index(run.index as u32)),
    };
    spirc.activate()?;
    spirc.load(LoadRequest::from_tracks(run.uris, options))
}

/// Convierte los eventos del player en los que le importan a la app.
#[derive(Default)]
struct Translator {
    song: Song,
    /// La última canción terminó sola y aún no carga otra.
    ended: bool,
    /// Al activarse, `Spirc` repite sus opciones: no las cambió nadie.
    activating: bool,
}

impl Translator {
    fn translate(&mut self, event: PlayerEvent) -> Option<DeviceEvent> {
        Some(match event {
            PlayerEvent::PlayRequestIdChanged { .. } => {
                self.ended = false;
                return None;
            }
            PlayerEvent::TrackChanged { audio_item } => {
                self.song = to_song(*audio_item);
                return None;
            }
            PlayerEvent::Playing { track_id, position_ms, .. } => {
                // El audio puede venir de otra edición: manda la URI pedida.
                let song = Song { id: track_id.to_uri().ok()?, ..self.song.clone() };
                DeviceEvent::Playing(Box::new(song), position_ms)
            }
            PlayerEvent::Paused { position_ms, .. } => DeviceEvent::Paused(position_ms),
            PlayerEvent::Seeked { position_ms, .. }
            | PlayerEvent::PositionCorrection { position_ms, .. }
            | PlayerEvent::PositionChanged { position_ms, .. } => DeviceEvent::Position(position_ms),
            PlayerEvent::EndOfTrack { track_id, .. } => {
                self.ended = true;
                DeviceEvent::EndOfTrack(track_id.to_uri().ok()?)
            }
            PlayerEvent::Stopped { .. } => DeviceEvent::Stopped(self.ended),
            PlayerEvent::Unavailable { track_id, .. } => {
                DeviceEvent::Unavailable(track_id.to_uri().ok()?)
            }
            PlayerEvent::SessionConnected { .. } => {
                self.activating = true;
                DeviceEvent::Active
            }
            PlayerEvent::SessionDisconnected { .. } => DeviceEvent::Released,
            // Al activarse también llega; fuera de eso, lo manda el parche de
            // `vendor/librespot-connect` cuando otro dispositivo carga música.
            PlayerEvent::SessionClientChanged { .. } if !self.activating => DeviceEvent::Remote,
            PlayerEvent::ShuffleChanged { shuffle } if !self.activating => {
                DeviceEvent::Shuffle(shuffle)
            }
            // Es la última de las opciones que repite.
            PlayerEvent::RepeatChanged { context, track } => {
                if std::mem::take(&mut self.activating) {
                    return None;
                }
                DeviceEvent::Repeat { all: context, one: track }
            }
            _ => return None,
        })
    }
}

/// Datos de las primeras canciones de la lista, en orden. Las que no se
/// encuentran se omiten.
async fn describe(session: &Session, uris: &[String]) -> Vec<Song> {
    let mut tasks = tokio::task::JoinSet::new();
    for (i, uri) in uris.iter().take(MAX_UPCOMING).enumerate() {
        let Ok(id) = SpotifyUri::from_uri(uri) else {
            continue;
        };
        let session = session.clone();
        tasks.spawn(async move { (i, AudioItem::get_file(&session, id).await) });
    }
    let mut found = Vec::new();
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok((i, Ok(item))) => found.push((i, to_song(item))),
            Ok((_, Err(err))) => log::warn!("Spotify: datos de la cola: {err}"),
            Err(_) => {}
        }
    }
    found.sort_by_key(|(i, _)| *i);
    found.into_iter().map(|(_, song)| song).collect()
}

fn to_song(item: AudioItem) -> Song {
    let art = item
        .covers
        .iter()
        .filter(|c| c.width >= 200)
        .min_by_key(|c| c.width)
        .or(item.covers.first())
        .map(|c| c.url.clone());
    let mut song = Song {
        id: item.uri,
        title: item.name,
        duration: item.duration_ms as f32 / 1000.0,
        art,
        ..Default::default()
    };
    match item.unique_fields {
        UniqueFields::Track { artists, album, album_artists, number, .. } => {
            let names: Vec<&str> = artists.0.iter().map(|a| a.name.as_str()).collect();
            song.artist = names.join(", ");
            song.artists = names.into_iter().map(str::to_owned).collect();
            song.album = album;
            song.album_artist = album_artists.join(", ");
            song.track = Some(number);
        }
        UniqueFields::Episode { show_name, .. } => song.artist = show_name,
        UniqueFields::Local { .. } => {}
    }
    song
}

/// Registra la app como dispositivo de Spotify Connect.
async fn connect(
    setup: &Setup,
    cache: &Cache,
    credentials: Credentials,
) -> Result<(Spirc, impl Future<Output = ()> + use<>, Arc<Player>, Session), librespot_core::Error> {
    let config = SessionConfig {
        device_id: setup.device_id.clone(),
        // Al terminar la cola sigue la app, no las recomendaciones de Spotify.
        autoplay: Some(false),
        ..Default::default()
    };
    let session = Session::new(config, Some(cache.clone()));
    let player_config = PlayerConfig {
        position_update_interval: Some(Duration::from_millis(500)),
        // Como en Spotify, las canciones fuertes bajan al nivel de las demás.
        // Este método solo baja el volumen, sin comprimir.
        normalisation: true,
        normalisation_method: NormalisationMethod::Basic,
        ..Default::default()
    };
    let ring = setup.ring.clone();
    let player = Player::new(
        player_config,
        session.clone(),
        Box::new(NoOpVolume),
        move || Box::new(RnrSink { ring }),
    );
    let connect_config = ConnectConfig {
        name: DEVICE_NAME.into(),
        device_type: DeviceType::Computer,
        initial_volume: setup.volume.load(Ordering::Relaxed),
        ..Default::default()
    };
    let mixer = Arc::new(SharedVolume(setup.volume.clone()));
    let (spirc, task) =
        Spirc::new(connect_config, session.clone(), credentials, player.clone(), mixer).await?;
    Ok((spirc, task, player, session))
}

/// Pide permiso para reproducir en el navegador.
async fn login(allowed: bool, events: &mpsc::Sender<DeviceEvent>) -> anyhow::Result<Credentials> {
    anyhow::ensure!(allowed, "hay que iniciar sesión en Spotify");
    let _ = events.send(DeviceEvent::WaitingLogin);
    let client_id = SessionConfig::default().client_id;
    let token = tokio::task::spawn_blocking(move || auth::playback_token(&client_id)).await??;
    Ok(Credentials::with_access_token(token))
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
        let (device, events) = Device::start(&crate::config::Config::dir(), false, u16::MAX / 2).unwrap();
        let engine = crate::engine::Engine::new().unwrap();
        engine.set_volume(0.0);

        // La segunda vuelta cubre el cambio de canción mientras otra suena.
        for uri in ["spotify:track:4uLU6hMCjMI75M1A2tKUQC", "spotify:track:7qiZfU4dY1lWllzX7mPBI3"] {
            device.load(Run {
                uris: vec![uri.into()],
                index: 0,
                repeat_all: false,
                repeat_one: false,
                shuffle: false,
                seek_ms: 0,
                start_playing: true,
            });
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
