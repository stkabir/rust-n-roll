//! Otros equipos con Spotify: verlos, mandarles la música y seguir lo que suena en ellos.

use super::*;

impl Spotify {
    // ——— Otros dispositivos ——————————————————————————————————————

    pub fn load_outputs(&mut self) {
        self.outputs = None;
        self.refresh_outputs();
    }

    /// Vuelve a consultar los equipos sin vaciar la lista que se ve.
    pub fn refresh_outputs(&self) {
        self.query(|api, tx| {
            let _ = tx.send(match api.call(|c| c.device()) {
                Ok(devices) => Fetch::Outputs(
                    devices
                        .into_iter()
                        .filter_map(|d| Some(Output { id: d.id?, name: d.name, active: d.is_active }))
                        .collect(),
                ),
                Err(err) => {
                    log::warn!("Spotify: dispositivos: {err}");
                    Fetch::Outputs(Vec::new())
                }
            });
        });
    }

    /// Manda la música a ese equipo.
    pub fn send_to(&self, output: Output) {
        self.query(move |api, tx| {
            match api.call(|c| c.transfer_playback(&output.id, Some(true))) {
                // Si vuelve a esta app, el reproductor propio se encarga.
                Ok(()) if !output.is_this_app() => {
                    let _ = tx.send(Fetch::Transferred);
                }
                Ok(()) => {}
                Err(err) => {
                    log::warn!("Spotify: transferir: {err}");
                    let text = format!("No se pudo mandar la música a {}.", output.name);
                    let _ = tx.send(Fetch::Notice(text));
                }
            }
        });
    }

    /// Muestra lo que el reproductor tocará después, si ya se sabe.
    pub(super) fn show_upcoming(&mut self) {
        let Some((uri, songs)) = &self.device_next else {
            return;
        };
        if !self.following || self.playing.as_ref() != Some(uri) {
            return;
        }
        self.run.truncate(1);
        self.run.extend(songs.iter().map(|s| s.id.clone()));
        self.later.push(Update::Upcoming(uri.clone(), songs.clone()));
    }

    /// Iguala el volumen de la app con el que ven los otros dispositivos.
    pub fn sync_volume(&mut self, volume: &mut f32) {
        let far = self.remote.as_ref().map(|r| r.volume);
        let remote = match (far, &self.device) {
            (Some(far), _) => far,
            (None, Some((device, _))) => device.volume(),
            _ => return,
        };
        if remote != self.volume {
            self.volume = remote;
            self.next_volume.0 = remote;
            *volume = remote as f32 / u16::MAX as f32;
            return;
        }
        let local = to_u16(*volume);
        if local != self.next_volume.0 {
            self.next_volume = (local, Instant::now());
        } else if local != self.volume && self.next_volume.1.elapsed() > VOLUME_DELAY {
            self.volume = local;
            if far.is_some() {
                self.remote_set_volume(local);
            } else if let Some((device, _)) = &self.device {
                device.set_volume(local);
            }
        }
    }

    // ——— Música en otro equipo ———————————————————————————————————

    /// Empieza a mostrar y controlar lo que suena en otro equipo.
    pub fn watch_remote(&mut self) {
        if self.api.is_none() || self.offline {
            return;
        }
        self.watching = Some(Instant::now());
        self.remote_poll_at = Instant::now();
        self.remote_errors = 0;
    }

    /// Deja de seguir al otro equipo; lo que suene allá sigue sonando.
    pub fn unwatch_remote(&mut self) {
        self.watching = None;
        self.remote = None;
        self.remote_inflight = false;
    }

    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    pub(super) fn poll_remote(&mut self) {
        if self.watching.is_none() || self.remote_inflight || Instant::now() < self.remote_poll_at {
            return;
        }
        self.remote_inflight = true;
        self.remote_poll_at = Instant::now() + REMOTE_POLL;
        self.query(|api, tx| {
            let result = api
                .call(|c| c.current_playback(None, Some(&[AdditionalType::Episode])))
                .map(|playback| playback.map(snapshot))
                .map_err(|err| err.to_string());
            let _ = tx.send(Fetch::Remote(result));
        });
    }

    /// Lo que sigue en el otro equipo.
    pub(super) fn load_remote_queue(&self) {
        self.query(|api, tx| match api.call(|c| c.current_user_queue()) {
            Ok(queue) => {
                let songs = queue.queue.into_iter().take(MAX_ITEMS).filter_map(playable_song).collect();
                let _ = tx.send(Fetch::RemoteQueue(songs));
            }
            Err(err) => log::warn!("Spotify: cola remota: {err}"),
        });
    }

    /// Manda una orden al otro equipo y vuelve a preguntar pronto.
    pub(super) fn remote_command(
        &mut self,
        f: impl FnOnce(&AuthCodePkceSpotify, &str) -> ClientResult<()> + Send + 'static,
    ) {
        let Some(remote) = &self.remote else {
            return;
        };
        let id = remote.device_id.clone();
        self.remote_poll_at = Instant::now() + Duration::from_millis(600);
        self.query(move |api, tx| {
            if let Err(err) = api.call(|c| f(c, &id)) {
                log::warn!("Spotify: control remoto: {err}");
                let _ = tx.send(Fetch::Notice("No se pudo controlar el otro equipo.".into()));
            }
        });
    }

    pub fn remote_play(&mut self) {
        if let Some(remote) = &mut self.remote {
            remote.playing = true;
            remote.since = Instant::now();
        }
        self.remote_command(|c, id| c.resume_playback(Some(id), None));
    }

    pub fn remote_pause(&mut self) {
        if let Some(remote) = &mut self.remote {
            remote.position_ms = remote.position_ms();
            remote.playing = false;
        }
        self.remote_command(|c, id| c.pause_playback(Some(id)));
    }

    pub fn remote_next(&mut self) {
        self.remote_command(|c, id| c.next_track(Some(id)));
    }

    pub fn remote_previous(&mut self) {
        self.remote_command(|c, id| c.previous_track(Some(id)));
    }

    pub fn remote_seek(&mut self, position_ms: u32) {
        if let Some(remote) = &mut self.remote {
            remote.position_ms = position_ms;
            remote.since = Instant::now();
        }
        let position = chrono::Duration::milliseconds(position_ms as i64);
        self.remote_command(move |c, id| c.seek_track(position, Some(id)));
    }

    pub fn remote_shuffle(&mut self, on: bool) {
        if let Some(remote) = &mut self.remote {
            remote.shuffle = on;
        }
        self.remote_command(move |c, id| c.shuffle(on, Some(id)));
    }

    pub fn remote_repeat(&mut self, all: bool, one: bool) {
        if let Some(remote) = &mut self.remote {
            remote.repeat = (all, one);
        }
        let state = match (all, one) {
            (_, true) => RepeatState::Track,
            (true, _) => RepeatState::Context,
            _ => RepeatState::Off,
        };
        self.remote_command(move |c, id| c.repeat(state, Some(id)));
    }

    pub(super) fn remote_set_volume(&mut self, volume: u16) {
        let percent = (volume as u32 * 100 / u16::MAX as u32) as u8;
        if let Some(remote) = &mut self.remote {
            remote.volume = volume;
        }
        self.remote_volume_set = Some(Instant::now());
        self.remote_command(move |c, id| c.volume(percent, Some(id)));
    }

    /// Una consulta de `current_playback` llegó.
    pub(super) fn on_remote(&mut self, result: Result<Option<RemoteSnapshot>, String>) -> Option<Update> {
        self.remote_inflight = false;
        let since = self.watching?;
        let snapshot = match result {
            Ok(snapshot) => {
                self.remote_errors = 0;
                snapshot
            }
            Err(err) => {
                log::warn!("Spotify: estado remoto: {err}");
                self.remote_errors += 1;
                if self.remote_errors < REMOTE_MAX_ERRORS {
                    return None;
                }
                None
            }
        };
        let valid = snapshot
            .filter(|s| s.device_name != DEVICE_NAME && s.device_id.is_some() && s.song.is_some());
        let Some(snap) = valid else {
            // Justo después de mandarla, todavía no aparece.
            if self.remote.is_none() && since.elapsed() < REMOTE_GRACE && self.remote_errors == 0 {
                return None;
            }
            self.watching = None;
            return self.remote.take().map(|_| Update::RemoteEnded);
        };
        let (song, device_id) = (snap.song?, snap.device_id?);
        let changed = self.remote.as_ref().is_none_or(|r| r.song.id != song.id);
        let held = self.remote_volume_set.is_some_and(|at| at.elapsed() < REMOTE_VOLUME_HOLD);
        let volume = match (&self.remote, snap.volume) {
            (Some(old), _) if held => old.volume,
            (_, Some(volume)) => volume,
            (Some(old), None) => old.volume,
            (None, None) => self.volume,
        };
        self.remote = Some(Remote {
            device_id,
            device_name: snap.device_name,
            song: song.clone(),
            playing: snap.playing,
            position_ms: snap.position_ms,
            since: Instant::now(),
            volume,
            shuffle: snap.shuffle,
            repeat: snap.repeat,
        });
        if changed {
            self.load_remote_queue();
            return Some(Update::Remote(Box::new(song)));
        }
        None
    }
}
