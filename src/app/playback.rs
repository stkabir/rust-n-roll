//! Reproducción: archivos y Spotify, cola, temporizador y salida de audio.

use super::*;

impl RnrApp {
    // ——— Reproducción ————————————————————————————————————————————

    /// Sin red, Spotify pasa solo a modo sin conexión y vuelve cuando regresa.
    pub(super) fn poll_network(&mut self) {
        if let Some(rx) = &self.net_probe {
            match rx.try_recv() {
                Ok(online) => {
                    self.net_probe = None;
                    self.net_checked = Instant::now();
                    if !online && !self.spotify.is_offline() {
                        self.auto_offline = true;
                        self.set_offline(true);
                        self.notify("Sin conexión a internet: solo suena tu música de este equipo.".into());
                    } else if online && self.auto_offline && self.spotify.is_offline() {
                        self.auto_offline = false;
                        self.set_offline(false);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.net_probe = None,
            }
        }
        let failed = matches!(self.spotify.playback, crate::spotify::PlaybackStatus::Failed(_));
        let wanted = (failed && !self.spotify.is_offline()) || (self.auto_offline && self.spotify.is_offline());
        let wait = Duration::from_secs(if self.auto_offline { 15 } else { 30 });
        if wanted && self.net_probe.is_none() && self.net_checked.elapsed() >= wait {
            let (tx, rx) = mpsc::channel();
            self.net_probe = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(has_internet());
            });
        }
    }

    /// Bandeja y atajos globales: lo que piden se hace aquí.
    pub(super) fn poll_system(&mut self, ctx: &egui::Context) {
        use egui::ViewportCommand as Cmd;
        // Con la bandeja activa, cerrar solo esconde la ventana.
        if self.tray.is_some() && !self.quitting && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(Cmd::CancelClose);
            ctx.send_viewport_cmd(if crate::system::can_hide_window() {
                Cmd::Visible(false)
            } else {
                Cmd::Minimized(true)
            });
        }
        while let Ok(command) = self.system_rx.try_recv() {
            match command {
                tray::Command::Toggle => self.toggle_play(),
                tray::Command::Next => self.skip_next(),
                tray::Command::Previous => self.skip_prev(),
                tray::Command::Show => {
                    ctx.send_viewport_cmd(Cmd::Visible(true));
                    ctx.send_viewport_cmd(Cmd::Minimized(false));
                    ctx.send_viewport_cmd(Cmd::Focus);
                }
                tray::Command::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(Cmd::Close);
                }
                tray::Command::Open(paths) => {
                    self.open_paths(paths);
                    ctx.send_viewport_cmd(Cmd::Visible(true));
                    ctx.send_viewport_cmd(Cmd::Minimized(false));
                    ctx.send_viewport_cmd(Cmd::Focus);
                }
                tray::Command::Nothing => {}
            }
        }
    }

    // ——— Temporizador ——————————————————————————————————————————————

    /// Pausa la música dentro de `after`; `None` lo cancela.
    pub(crate) fn set_sleep(&mut self, after: Option<Duration>) {
        self.sleep_at = after.map(|after| Instant::now() + after);
        match after {
            Some(after) => {
                let minutes = after.as_secs().div_ceil(60).max(1);
                self.notify(format!("La música se pausa en {minutes} min."));
            }
            None => self.notify("Se canceló el temporizador.".into()),
        }
    }

    /// Lo que falta para pausar.
    pub(crate) fn sleep_left(&self) -> Option<Duration> {
        self.sleep_at.map(|at| at.saturating_duration_since(Instant::now()))
    }

    pub(super) fn check_sleep(&mut self) {
        if self.sleep_at.is_some_and(|at| Instant::now() >= at) {
            self.sleep_at = None;
            if self.is_playing() {
                self.toggle_play();
            }
            self.notify("Se pausó la música: terminó el temporizador.".into());
        }
    }

    // ——— Salida de audio ———————————————————————————————————————————

    /// Salidas de audio conectadas. Se vuelven a leer cada pocos segundos:
    /// preguntarle al sistema en cada cuadro es lento.
    pub(crate) fn audio_outputs(&mut self) -> &[String] {
        if self.audio_outputs.0.is_none_or(|read| read.elapsed() >= OUTPUTS_REREAD) {
            self.audio_outputs = (Some(Instant::now()), crate::engine::output_devices());
        }
        &self.audio_outputs.1
    }

    /// Nombre de la salida que suena ahora.
    pub(crate) fn audio_output(&self) -> Option<&str> {
        self.engine.as_ref().map(Engine::device).filter(|name| !name.is_empty())
    }

    /// Cambia la salida de audio; `None` = la predeterminada del sistema.
    pub(crate) fn set_audio_output(&mut self, name: Option<String>) {
        self.prefs.output_device = name;
        self.save_config();
        self.reopen_engine();
    }

    /// Si la salida falló (se desconectó el dispositivo), abre otra y avisa.
    /// Sin ninguna, reintenta de vez en cuando por si se conecta una.
    pub(super) fn watch_output(&mut self) {
        if let Some(engine) = &self.engine {
            let running = !engine.is_paused() && !engine.ended();
            if stalled(&mut self.output_moved, engine.position(), running, Instant::now()) {
                log::warn!("La salida \"{}\" dejó de avanzar; se abre otra vez", engine.device());
                self.reopen_engine();
                return;
            }
        }
        match &self.engine {
            Some(engine) if engine.failed() && self.engine_opened.elapsed() >= OUTPUT_RETRY => {
                let lost = engine.device().to_owned();
                self.reopen_engine();
                if let Some(now) = self.audio_output().map(str::to_owned) {
                    let lost = if lost.is_empty() { "la salida de audio".to_owned() } else { format!("\"{lost}\"") };
                    self.notify(format!("Se perdió {lost}. Ahora suena en \"{now}\"."));
                }
            }
            None if self.engine_opened.elapsed() >= OUTPUT_RETRY * 3 => {
                self.engine_opened = Instant::now();
                if let Ok(engine) = Engine::new(self.prefs.output_device.as_deref()) {
                    engine.set_crossfade(self.prefs.crossfade);
                    self.engine = Some(engine);
                }
            }
            _ => {}
        }
    }

    /// Abre la salida otra vez y sigue la canción donde iba.
    pub(super) fn reopen_engine(&mut self) {
        self.engine_opened = Instant::now();
        let eq = self.engine.as_ref().map(|engine| {
            let eq = engine.eq();
            (eq.enabled.load(Ordering::Relaxed), eq.gains())
        });
        let resume = self.wants_play.then(|| (self.position_secs(), self.is_playing()));
        self.spotify_output = None;
        self.next_file = None;
        // Suelta el dispositivo antes de abrir otro.
        self.engine = None;
        self.engine = match Engine::new(self.prefs.output_device.as_deref()) {
            Ok(engine) => Some(engine),
            Err(err) => {
                log::error!("No se pudo abrir el dispositivo de audio: {err:#}");
                self.wants_play = false;
                self.notify("No hay dispositivo de audio.".into());
                return;
            }
        };
        if let Some(engine) = &self.engine {
            if let Some((enabled, gains)) = eq {
                engine.eq().set(enabled, gains);
            }
            engine.set_crossfade(self.prefs.crossfade);
        }
        if let Some((position, playing)) = resume
            && self.try_play()
        {
            self.seek(position);
            if !playing {
                self.toggle_play();
            }
        }
    }

    /// Activa o apaga el icono de la bandeja.
    pub(crate) fn set_tray(&mut self, ctx: &egui::Context, on: bool) {
        self.tray = if on { Tray::new(ctx, self.system_tx.clone()) } else { None };
        if on && self.tray.is_none() {
            self.notify("No se pudo crear el icono de la bandeja.".into());
        }
        self.save_config();
    }

    pub(crate) fn set_hotkeys(&mut self, ctx: &egui::Context, on: bool) {
        self.hotkeys = None;
        if on {
            self.hotkeys = Hotkeys::new(ctx, self.system_tx.clone());
            if self.hotkeys.is_none() {
                self.notify("No se pudieron registrar los atajos globales.".into());
            }
        }
        self.save_config();
    }

    pub(crate) fn set_autostart(&mut self, on: bool) {
        match tray::set_autostart(on) {
            Ok(()) => self.prefs.autostart = on,
            Err(err) => self.notify(format!("No se pudo cambiar el inicio con {}: {err}", crate::system::NAME)),
        }
        self.save_config();
    }

    /// El usuario eligió el modo sin conexión: ya no lo cambia la red.
    pub(crate) fn set_offline_by_user(&mut self, on: bool) {
        self.auto_offline = false;
        self.set_offline(on);
    }

    /// Entra o sale del modo sin conexión.
    pub(crate) fn set_offline(&mut self, on: bool) {
        if on && self.spotify.is_active() {
            if let Some(engine) = &self.engine {
                engine.stop();
            }
            self.spotify_output = None;
            self.finish();
        }
        self.spotify.set_offline(on);
        self.library_dirty = true;
        self.save_config();
        let text = if on { "Sin conexión: solo suena música de este equipo." } else { "Conectando con Spotify…" };
        self.notify(text.into());
    }

    /// Colores que se ven ahora: los del tema elegido para el modo claro u
    /// oscuro, o los predeterminados si ese modo no tiene tema.
    pub(crate) fn mode_colors(&self, ctx: &egui::Context) -> Colors {
        self.prefs.appearance.colors(system_dark(ctx), &self.prefs.themes).unwrap_or(self.prefs.colors)
    }

    /// Reemplaza la cola y reproduce desde `start`.
    pub(crate) fn play_list(&mut self, songs: Vec<Song>, start: usize) {
        // Quien llama desde una lista de la barra lateral lo vuelve a poner.
        self.playing_from = None;
        self.queue.play_from(songs, start);
        self.play_current();
    }

    /// Reproduce la lista entera: con el aleatorio, desde una al azar.
    pub(crate) fn play_all(&mut self, songs: Vec<Song>) {
        let start = self.random_start(songs.len());
        self.play_list(songs, start);
    }

    /// Dónde empieza una lista entera: al azar si el aleatorio está activado.
    pub(crate) fn random_start(&mut self, len: usize) -> usize {
        if self.queue.shuffle() && len > 0 { self.queue.random(len) } else { 0 }
    }

    /// Reproduce la canción actual de la cola, sea archivo o de Spotify.
    pub(crate) fn play_current(&mut self) {
        self.try_play();
    }

    /// Reproduce la actual. Salta los archivos que no se puedan abrir.
    pub(super) fn play_or_skip(&mut self) {
        for _ in 0..self.queue.items().len() {
            if self.try_play() {
                return;
            }
            if self.queue.next(true).is_none() {
                break;
            }
        }
        self.finish();
    }

    /// Devuelve `false` si el archivo no se pudo abrir.
    pub(super) fn try_play(&mut self) -> bool {
        self.play_at = None;
        self.next_file = None;
        let Some(song) = self.queue.current().cloned() else {
            return true;
        };
        // Reproducir aquí deja de seguir al otro equipo.
        self.spotify.unwatch_remote();
        let Some(engine) = &self.engine else {
            self.notify("No hay dispositivo de audio.".into());
            return true;
        };
        if song.is_spotify() && self.spotify.is_offline() {
            // Sin red no hay claves para descifrar: ni la caché sirve.
            self.notify(format!("\"{}\" es de Spotify y estás sin conexión.", song.title));
            return false;
        }
        if song.is_spotify() {
            self.queue_edited = None;
            let Some(ring) = self.spotify.load(self.spotify_run(0, true)) else {
                self.notify("No se pudo conectar con Spotify.".into());
                return true;
            };
            connect_output(engine, &mut self.spotify_output, ring);
            self.file_duration = None;
        } else {
            self.spotify_output = None;
            match engine.play_file(Path::new(&song.id)) {
                Ok(duration) => {
                    self.spotify.stop();
                    self.file_duration = duration;
                }
                Err(err) => {
                    engine.stop();
                    self.spotify.stop();
                    self.wants_play = false;
                    self.notify(format!("No se pudo reproducir \"{}\": {err:#}", song.title));
                    return false;
                }
            }
        }
        self.song_started(song);
        true
    }

    /// Las canciones de Spotify de la cola alrededor de la actual.
    pub(super) fn spotify_run(&self, seek_ms: u32, start_playing: bool) -> Run {
        let (uris, index) = self.queue.spotify_run();
        let whole = uris.len() == self.queue.items().len();
        Run {
            uris,
            index,
            repeat_all: whole && self.queue.repeat == Repeat::All,
            repeat_one: self.queue.repeat == Repeat::One,
            shuffle: self.queue.shuffle(),
            seek_ms,
            start_playing,
        }
    }

    /// Se quitó, movió o agregó algo en la cola. Spotify no deja editar la
    /// suya, así que en un momento se le vuelve a cargar entera.
    pub(crate) fn queue_changed(&mut self) {
        if self.spotify.is_active() {
            self.queue_edited = Some(Instant::now());
        }
    }

    /// Le pasa a Spotify la cola como se ve, sin cortar la canción que suena.
    /// Así no reproduce lo que se quitó, y los otros dispositivos ven la misma.
    pub(super) fn sync_spotify_queue(&mut self) {
        self.queue_edited = None;
        let current = self.queue.current().is_some_and(Song::is_spotify);
        if !current || !self.wants_play || !self.spotify.is_active() || self.play_at.is_some() {
            return;
        }
        let (uris, index) = self.queue.spotify_run();
        if self.spotify.plays_run(&uris, index) {
            return;
        }
        let playing = self.engine.as_ref().is_some_and(|e| !e.is_paused());
        let run = self.spotify_run(self.spotify.position_ms, playing);
        // Sigue la misma canción: Spotify solo cambia lo que viene después.
        if uris.get(index).is_some_and(|uri| self.spotify.is_playing(uri)) && !self.spotify.loading {
            self.spotify.requeue(run);
            return;
        }
        if let (Some(ring), Some(engine)) = (self.spotify.load(run), &self.engine) {
            connect_output(engine, &mut self.spotify_output, ring);
            if !playing {
                engine.pause();
            }
        }
    }

    /// Abre con tiempo el archivo que sigue, para pasar a él sin pausa, y
    /// reconoce cuándo empezó a sonar.
    pub(super) fn poll_next_file(&mut self) {
        let Some(engine) = &self.engine else {
            return;
        };
        if engine.switched() && let Some(next) = self.next_file.take() {
            if self.queue.peek(true).is_some_and(|s| s.id == next.id) {
                self.queue.next(true);
            } else if !self.queue.select_id(&next.id) {
                // Se quitó de la cola justo cuando empezaba.
                self.advance();
                return;
            }
            self.file_duration = next.duration;
            if let Some(song) = self.queue.current().cloned() {
                self.song_started(song);
            }
            return;
        }
        for (id, track) in self.next_rx.try_iter() {
            if let Some(next) = self.next_file.as_mut().filter(|n| n.id == id && !n.ready) {
                next.ready = true;
                next.duration = track.duration();
                engine.set_next(track);
            }
        }

        let left = self.duration_secs() - self.position_secs();
        let due = self.wants_play
            && self.play_at.is_none()
            && !self.spotify.is_active()
            && !self.spotify.is_remote()
            && left <= NEXT_LEAD + self.prefs.crossfade;
        let wanted = self.queue.peek(true).filter(|s| due && !s.is_spotify()).map(|s| s.id.clone());
        if self.next_file.as_ref().map(|n| &n.id) == wanted.as_ref() {
            return;
        }
        if self.next_file.as_ref().is_some_and(|n| n.ready) && !engine.clear_next() {
            // Acaba de empezar: se atiende en el próximo cuadro.
            return;
        }
        if let Some(id) = &wanted {
            let (tx, id, format) = (self.next_tx.clone(), id.clone(), engine.format());
            std::thread::spawn(move || match Track::open(Path::new(&id), format) {
                Ok(track) => {
                    let _ = tx.send((id, track));
                }
                Err(err) => log::warn!("No se pudo preparar {id}: {err:#}"),
            });
        }
        self.next_file = wanted.map(|id| NextFile { id, ready: false, duration: None });
    }

    pub(crate) fn set_crossfade(&mut self, secs: f32) {
        self.prefs.crossfade = secs;
        if let Some(engine) = &self.engine {
            engine.set_crossfade(secs);
        }
        self.save_config();
    }

    /// Publica y recuerda la canción que empezó.
    pub(super) fn song_started(&mut self, song: Song) {
        self.wants_play = true;
        self.seek_value = None;
        self.started_at = Some(Instant::now());
        self.publish_song(None);
        self.save_session();

        self.recents.retain(|s| s.id != song.id);
        self.recents.insert(0, song.clone());
        self.recents.truncate(MAX_RECENTS);
        if let Err(err) = playlist::save(&recents_path(), &self.recents) {
            log::warn!("No se pudo guardar el historial: {err}");
        }

        if let Some(key) = song.art {
            let tx = self.cover_tx.clone();
            std::thread::spawn(move || {
                if let Some(bytes) = art::load(&key) {
                    let _ = tx.send((song.id, bytes));
                }
            });
        }
    }

    /// Suena una canción de Spotify: la que pidió la app, la siguiente, o una
    /// elegida en otro dispositivo.
    pub(super) fn on_spotify_playing(&mut self, song: Song) {
        // Llegó junto con el fin de la anterior y la app ya pidió otra.
        if !self.spotify.is_playing(&song.id) {
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        self.play_at = None;
        if let Some(ring) = self.spotify.ring() {
            connect_output(engine, &mut self.spotify_output, ring);
        }
        let same = self.queue.current().is_some_and(|s| s.id == song.id);
        if same && self.wants_play {
            return;
        }
        self.file_duration = None;
        if !self.queue.select_id(&song.id) {
            // La eligieron en otro dispositivo: ya no sale de una lista de aquí.
            self.playing_from = None;
            self.queue.play_from(vec![song.clone()], 0);
        }
        self.song_started(self.queue.current().cloned().unwrap_or(song));
    }

    /// La canción terminó: seguir con la que toque.
    pub(super) fn advance(&mut self) {
        if self.queue_edited.take().is_some() {
            // Spotify sigue con su lista vieja: elegir aquí la que toca.
            match self.queue.next(true) {
                Some(_) => self.play_or_skip(),
                None => self.finish(),
            }
            return;
        }
        let was_spotify = self.spotify.is_active();
        let next = self.queue.peek(true);
        // El reproductor ya va por ella, o ya la está tocando: su aviso llegó
        // en la misma tanda que el fin de la anterior y la selecciona.
        if was_spotify
            && (self.spotify.continues_with(next)
                || next.is_some_and(|song| self.spotify.is_playing(&song.id)))
        {
            return;
        }
        // Si el reproductor sigue con otra cosa, hay que ganarle.
        let hurry = self.spotify.continues();
        match self.queue.next(true) {
            // Los últimos milisegundos de Spotify siguen sonando.
            Some(_) if was_spotify && !hurry => self.play_at = Some(Instant::now() + SPOTIFY_TAIL),
            Some(_) => self.play_or_skip(),
            None => self.finish(),
        }
    }

    /// Se terminó la música.
    pub(super) fn finish(&mut self) {
        self.wants_play = false;
        self.spotify.stop();
        if let Some((smtc, _)) = &self.smtc {
            smtc.clear();
        }
    }

    /// Hay una canción en curso, aunque esté en pausa.
    pub(crate) fn wants_play(&self) -> bool {
        self.wants_play
    }

    pub(crate) fn is_playing(&self) -> bool {
        if let Some(remote) = &self.spotify.remote {
            return self.wants_play && remote.playing;
        }
        self.wants_play && self.engine.as_ref().is_some_and(|e| !e.is_paused())
    }

    pub(crate) fn duration_secs(&self) -> f32 {
        match self.file_duration {
            Some(duration) => duration.as_secs_f32(),
            None => self.queue.current().map_or(0.0, |s| s.duration),
        }
    }

    pub(crate) fn position_secs(&self) -> f32 {
        if !self.wants_play {
            0.0
        } else if let Some(remote) = &self.spotify.remote {
            remote.position_ms() as f32 / 1000.0
        } else if self.spotify.is_active() {
            self.spotify.position_ms as f32 / 1000.0
        } else {
            self.engine.as_ref().map_or(0.0, |e| e.position().as_secs_f32())
        }
    }

    pub(crate) fn seek(&mut self, secs: f32) {
        if !self.wants_play {
            return;
        }
        if self.spotify.is_remote() {
            self.spotify.remote_seek((secs * 1000.0) as u32);
        } else if self.spotify.is_active() {
            self.spotify.seek((secs * 1000.0) as u32);
        } else if let Some(engine) = &self.engine
            && let Err(err) = engine.seek(Duration::from_secs_f32(secs))
        {
            log::warn!("No se pudo adelantar: {err}");
        }
    }

    /// Con Spotify se pausa su reproductor, y la salida cuando este confirma.
    /// Al revés, quedaría bloqueado esperando espacio en el anillo.
    pub(crate) fn toggle_play(&mut self) {
        if let Some(remote) = &self.spotify.remote {
            if remote.playing {
                self.spotify.remote_pause();
            } else {
                self.spotify.remote_play();
            }
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        match (engine.is_paused(), self.spotify.is_active()) {
            _ if !self.wants_play => self.play_current(),
            (true, true) => self.spotify.play(),
            (false, true) => self.spotify.pause(),
            (true, false) => engine.play(),
            (false, false) => engine.pause(),
        }
    }

    pub(crate) fn skip_next(&mut self) {
        if self.spotify.is_remote() {
            self.spotify.remote_next();
            return;
        }
        if self.queue_edited.is_some() {
            self.sync_spotify_queue();
        }
        if self.spotify.is_following() {
            self.spotify.next();
        } else if self.queue.next(false).is_some() {
            self.play_current();
        }
    }

    /// Vuelve al inicio de la canción; si va empezando, pasa a la anterior.
    pub(crate) fn skip_prev(&mut self) {
        if self.spotify.is_remote() {
            if self.position_secs() > 3.0 {
                self.seek(0.0);
            } else {
                self.spotify.remote_previous();
            }
            return;
        }
        if self.queue_edited.is_some() {
            self.sync_spotify_queue();
        }
        if self.spotify.is_following() {
            self.spotify.previous();
        } else if self.position_secs() > 3.0 {
            self.seek(0.0);
        } else {
            self.queue.prev();
            self.play_current();
        }
    }

    pub(crate) fn toggle_shuffle(&mut self) {
        if let Some(remote) = &self.spotify.remote {
            // El orden lo lleva el otro equipo; aquí solo se enciende el botón.
            let on = !remote.shuffle;
            self.spotify.remote_shuffle(on);
            self.queue.mark_shuffle(on);
            return;
        }
        let on = !self.queue.shuffle();
        if self.spotify.is_following() {
            self.spotify.set_shuffle(on);
        } else {
            self.queue.set_shuffle(on);
            self.queue_changed();
        }
    }

    pub(crate) fn cycle_repeat(&mut self) {
        self.queue.repeat = self.queue.repeat.cycle();
        if self.spotify.is_remote() {
            let (all, one) = (self.queue.repeat == Repeat::All, self.queue.repeat == Repeat::One);
            self.spotify.remote_repeat(all, one);
        } else if self.spotify.is_active() {
            let whole = self.queue.items().iter().all(Song::is_spotify);
            let all = self.queue.repeat == Repeat::All && whole;
            self.spotify.set_repeat(all, self.queue.repeat == Repeat::One);
        }
    }

    pub(super) fn poll_spotify(&mut self) {
        for update in self.spotify.poll() {
            match update {
                Update::Library => self.library_dirty = true,
                Update::Playlist(uri, songs) => {
                    let Some(opened) = self.opened.as_mut().filter(|o| {
                        matches!(&o.source, Some(PlaylistSource::Spotify(open)) if *open == uri)
                    }) else {
                        continue;
                    };
                    self.tracks.refresh();
                    match songs {
                        Ok(songs) => {
                            opened.songs = Some(songs);
                        }
                        Err(err) => {
                            let text = format!("No se pudo abrir \"{}\": {err}", opened.title);
                            opened.songs = Some(Vec::new());
                            self.notify(text);
                        }
                    }
                }
                Update::Search(text, songs) => {
                    if text == self.search.trim() {
                        self.found.truncate(self.found_split);
                        let known: Vec<&str> = self.songs.iter().map(|s| s.id.as_str()).collect();
                        self.found
                            .extend(songs.into_iter().filter(|s| !known.contains(&s.id.as_str())));
                    }
                }
                Update::Origin(kind, item) => self.open_remote(kind, &item),
                Update::SearchItems(text, items) => {
                    if text == self.search.trim() {
                        self.found_items = items;
                    }
                }
                Update::Playing(song) => self.on_spotify_playing(*song),
                Update::Paused => {
                    if let Some(engine) = &self.engine {
                        engine.pause();
                    }
                }
                Update::Ended => self.advance(),
                Update::Stopped => match self.queue.next(true) {
                    Some(_) if !self.spotify.is_following() => self.play_or_skip(),
                    _ => self.finish(),
                },
                Update::Released => {
                    if let Some(engine) = &self.engine {
                        engine.stop();
                    }
                    self.spotify_output = None;
                    self.wants_play = false;
                    self.spotify.load_outputs();
                    self.spotify.watch_remote();
                    self.notify("La música pasó a otro dispositivo.".into());
                }
                Update::Upcoming(uri, songs) => {
                    if self.queue.current().is_some_and(|s| s.id == uri) {
                        self.queue.set_upcoming(songs);
                    }
                }
                // Siguiendo a otro dispositivo, el orden nuevo llega en `Upcoming`.
                Update::Shuffle(on) if self.spotify.is_following() => self.queue.set_shuffle(on),
                // Lo cambiaron en otro dispositivo, pero la lista es de la app:
                // la revuelve aquí y se la pasa a Spotify con el orden nuevo.
                Update::Shuffle(on) => {
                    if self.queue.shuffle() != on {
                        self.queue.set_shuffle(on);
                        self.sync_spotify_queue();
                    }
                }
                Update::Repeat { all, one } => {
                    self.queue.repeat = match (all, one) {
                        (_, true) => Repeat::One,
                        (true, _) => Repeat::All,
                        _ => Repeat::Off,
                    };
                }
                Update::Unavailable(give_up) => {
                    if give_up {
                        self.finish();
                        self.notify(
                            "Spotify no entregó las últimas canciones. Revisa tu conexión y que \
                             la cuenta sea Premium."
                                .into(),
                        );
                    } else {
                        let title = self.queue.current().map_or("", |s| &s.title);
                        self.notify(format!("\"{title}\" no está disponible en Spotify."));
                    }
                }
                Update::Disconnected(msg) => {
                    if let Some(engine) = &self.engine {
                        engine.stop();
                    }
                    self.spotify_output = None;
                    self.finish();
                    self.notify(format!("Spotify se desconectó: {msg}"));
                }
                Update::Remote(song) => {
                    self.playing_from = None;
                    self.file_duration = None;
                    self.queue.mark_shuffle(self.spotify.remote.as_ref().is_some_and(|r| r.shuffle));
                    self.queue.play_from(vec![(*song).clone()], 0);
                    self.song_started(*song);
                }
                Update::RemoteQueue(songs) => {
                    // Solo si todavía es la misma canción.
                    if self.spotify.remote.as_ref().is_some_and(|r| self.queue.current().is_some_and(|s| s.id == r.song.id)) {
                        self.queue.set_upcoming(songs);
                    }
                }
                Update::RemoteEnded => {
                    self.wants_play = false;
                    self.notify("Se terminó la música del otro dispositivo.".into());
                    self.spotify.load_outputs();
                }
                Update::Notice(text) => self.notify(text),
            }
        }
    }
}

/// ¿Lleva `OUTPUT_STALL` sin avanzar? Al avisar, la cuenta empieza de nuevo.
fn stalled(moved: &mut (Duration, Instant), position: Duration, running: bool, now: Instant) -> bool {
    if !running || moved.0 != position {
        *moved = (position, now);
        return false;
    }
    let stalled = now.duration_since(moved.1) >= OUTPUT_STALL;
    if stalled {
        moved.1 = now;
    }
    stalled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_an_output_that_stopped_moving() {
        let start = Instant::now();
        let at = Duration::from_secs(10);
        let mut moved = (at, start);
        assert!(!stalled(&mut moved, at, true, start + OUTPUT_STALL / 2));
        assert!(stalled(&mut moved, at, true, start + OUTPUT_STALL));
        // Espera otra vez antes de volver a intentarlo.
        assert!(!stalled(&mut moved, at, true, start + OUTPUT_STALL * 3 / 2));
        // Si avanza o está en pausa, no hay falla.
        assert!(!stalled(&mut moved, at * 2, true, start + OUTPUT_STALL * 3));
        assert!(!stalled(&mut moved, at * 2, false, start + OUTPUT_STALL * 9));
        assert!(!stalled(&mut moved, at * 2, true, start + OUTPUT_STALL * 9));
    }
}
