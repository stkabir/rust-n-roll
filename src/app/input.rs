//! Controles del sistema (bandeja, SMTC) y del teclado, y archivos soltados.

use super::*;

impl RnrApp {
    // ——— Controles del sistema y del teclado ——————————————————————

    pub(super) fn poll_controls(&mut self, ppp: f32) {
        if let Ok((id, bytes)) = self.cover_rx.try_recv()
            && self.queue.current().is_some_and(|s| s.id == id)
        {
            self.publish_song(Some(&bytes));
        }
        let mut commands: Vec<SmtcCommand> = self
            .smtc
            .as_ref()
            .map(|(_, rx)| rx.try_iter().collect())
            .unwrap_or_default();
        commands.extend(self.poll_taskbar(ppp));
        for command in commands {
            match command {
                SmtcCommand::Toggle => self.toggle_play(),
                SmtcCommand::Play if !self.is_playing() => self.toggle_play(),
                SmtcCommand::Pause if self.is_playing() => self.toggle_play(),
                SmtcCommand::Play | SmtcCommand::Pause => {}
                SmtcCommand::Next => self.skip_next(),
                SmtcCommand::Previous => self.skip_prev(),
            }
        }
        // Estado y posición, con un ritmo moderado.
        if let Some((smtc, _)) = &self.smtc
            && self.wants_play
            && self.smtc_time_at.elapsed() >= Duration::from_millis(400)
        {
            self.smtc_time_at = Instant::now();
            smtc.update_status(
                self.is_playing(),
                Duration::from_secs_f32(self.duration_secs()),
                Duration::from_secs_f32(self.position_secs()),
            );
        }
    }

    /// Pone al día la miniatura de la barra de tareas y devuelve lo que pidió.
    #[cfg(windows)]
    fn poll_taskbar(&mut self, ppp: f32) -> Vec<SmtcCommand> {
        let playing = self.is_playing();
        let Some(taskbar) = &mut self.taskbar else {
            return Vec::new();
        };
        let area = self.scene_rect * ppp;
        let area = [area.left(), area.top(), area.right(), area.bottom()];
        let commands = taskbar.poll();
        taskbar.update(playing, area.map(|side| side.round() as i32));
        commands
    }

    #[cfg(not(windows))]
    fn poll_taskbar(&mut self, _ppp: f32) -> Vec<SmtcCommand> {
        Vec::new()
    }

    /// Publica en SMTC la canción actual.
    pub(super) fn publish_song(&self, cover: Option<&[u8]>) {
        if let (Some((smtc, _)), Some(song)) = (&self.smtc, self.queue.current()) {
            let duration = Duration::from_secs_f32(self.duration_secs());
            smtc.update_track(&song.title, &song.artist, &song.album, cover, Some(duration));
        }
    }

    pub(crate) fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        self.karaoke = false;
        // Maximizada, Windows deja la ventana del tamaño del área de trabajo y queda
        // libre la franja de la barra de tareas: primero se restaura y, al salir, se
        // vuelve a maximizar.
        if on {
            self.fullscreen_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if self.fullscreen_maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            if std::mem::take(&mut self.fullscreen_maximized) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
        if on {
            self.fullscreen_enlarged = !self.scene_big;
            self.enlarge_scene();
        } else if std::mem::take(&mut self.fullscreen_enlarged) {
            self.shrink_scene();
        }
    }

    /// El karaoke siempre va en pantalla completa.
    pub(crate) fn set_karaoke(&mut self, ctx: &egui::Context, on: bool) {
        if self.fullscreen != on {
            self.set_fullscreen(ctx, on);
        }
        self.karaoke = on;
    }

    /// Deja solo el visor, cerrando las columnas.
    pub(crate) fn enlarge_scene(&mut self) {
        if !self.scene_big {
            self.scene_big = true;
            self.columns_before = (self.sidebar_open, self.side_open);
            (self.sidebar_open, self.side_open) = (false, false);
        }
    }

    /// Vuelve a mostrar la página, con las columnas que había.
    pub(crate) fn show_content(&mut self) {
        self.karaoke = false;
        self.page_hidden = false;
        self.shrink_scene();
        // En ventanas angostas, la cola ocupa el lugar de la página.
        if self.window_size[0] < COMPACT {
            self.side_open = false;
        }
    }

    /// Muestra solo la página: con el visor ampliado, las columnas que había
    /// antes siguen cerradas.
    pub(crate) fn show_page(&mut self) {
        if self.scene_big {
            self.columns_before = (false, false);
        }
        self.show_content();
    }

    /// Deshace `enlarge_scene`. Una página minimizada sigue así.
    pub(crate) fn shrink_scene(&mut self) {
        if std::mem::take(&mut self.scene_big) {
            let (left, right) = std::mem::take(&mut self.columns_before);
            self.sidebar_open |= left;
            self.side_open |= right;
        }
    }

    pub(super) fn handle_keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let pressed = |key| ctx.input(|i| i.key_pressed(key) && !i.modifiers.any());
        let modifier = if cfg!(target_os = "macos") { Modifiers::COMMAND } else { Modifiers::CTRL };
        let ctrl = |key| ctx.input_mut(|i| i.consume_key(modifier, key));

        // Estos aplican siempre.
        if pressed(Key::F11) {
            self.set_fullscreen(ctx, !self.fullscreen);
        }
        if self.fullscreen && pressed(Key::Escape) {
            self.set_fullscreen(ctx, false);
        }
        if ctrl(Key::F) {
            self.open_search();
        }
        if ctrl(Key::O) {
            self.open_file();
        }
        if ctrl(Key::Comma) {
            self.open_settings();
        }
        if pressed(Key::F5) {
            self.rescan_library();
        }
        if pressed(Key::F1) {
            self.show_help = !self.show_help;
        }

        // Mientras se escribe, los atajos de letras se desactivan.
        if ctx.egui_wants_keyboard_input() || self.picking.is_some() || self.editing.is_some() {
            return;
        }
        if pressed(Key::Space) {
            // Soltar el foco, para que no dispare también el botón enfocado.
            if let Some(id) = ctx.memory(|mem| mem.focused()) {
                ctx.memory_mut(|mem| mem.surrender_focus(id));
            }
            self.toggle_play();
        }
        for (key, step) in [(Key::ArrowRight, 5.0), (Key::ArrowLeft, -5.0)] {
            if pressed(key) {
                let end = (self.duration_secs() - 1.0).max(0.0);
                self.seek((self.position_secs() + step).clamp(0.0, end));
            }
        }
        if pressed(Key::N) {
            self.skip_next();
        }
        if pressed(Key::B) {
            self.skip_prev();
        }
        if pressed(Key::K) {
            self.set_karaoke(ctx, !self.karaoke);
        }
        if pressed(Key::M) {
            self.muted = !self.muted;
        }
        for (key, step) in [(Key::ArrowUp, VOLUME_STEP), (Key::ArrowDown, -VOLUME_STEP)] {
            if pressed(key) {
                self.volume = (self.volume + step).clamp(0.0, 1.0);
                self.muted = false;
            }
        }
        if pressed(Key::S) {
            self.toggle_shuffle();
        }
        if pressed(Key::R) {
            self.cycle_repeat();
        }
        // `?` lleva Mayús en casi todos los teclados.
        if ctx.input(|i| i.key_pressed(Key::Questionmark)) {
            self.show_help = !self.show_help;
        }
    }

    pub(super) fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        self.open_paths(dropped);
    }

    /// Archivos soltados en la ventana o abiertos desde el Explorador: las
    /// canciones suenan (o van a la cola si ya suena algo) y las escenas se aplican.
    pub(super) fn open_paths(&mut self, paths: Vec<PathBuf>) {
        let mut songs = Vec::new();
        for path in paths {
            if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("toml")) {
                if let Some(entry) = presets::parse_file(&path) {
                    self.apply_preset(entry);
                }
            } else if library::is_audio_file(&path) {
                songs.push(self.song_for(&path));
            }
        }
        if songs.is_empty() {
        } else if self.wants_play {
            self.notify(format!("{} en la cola.", song_count(songs.len())));
            self.queue.add(songs);
            self.queue_changed();
        } else {
            self.play_all(songs);
        }
    }
}
