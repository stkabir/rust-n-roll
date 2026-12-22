//! Biblioteca: índice local, listas, búsqueda, etiquetas, portadas y escaneo.

use super::*;

impl RnrApp {
    // ——— Biblioteca ———————————————————————————————————————————————

    /// Canción de la biblioteca para ese archivo, o una mínima si no está.
    pub(super) fn song_for(&self, path: &Path) -> Song {
        self.song_index
            .get(path.to_string_lossy().as_ref())
            .and_then(|&index| self.songs.get(index))
            .cloned()
            .unwrap_or_else(|| Song::from_path(path))
    }

    /// Junta archivos, canciones guardadas en Spotify y listas, en otro hilo:
    /// con una biblioteca grande, leer y agrupar congelaría la ventana.
    pub(super) fn rebuild_library(&mut self) {
        self.library_dirty = false;
        let liked = self.spotify.liked.clone();
        let saved: HashSet<String> = self.spotify.albums.iter().map(|album| fold(&album.name)).collect();
        let has_library = self.library.is_some();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("rnr-library".into()).spawn(move || {
            let local = if has_library {
                library::Library::open_read(&Config::dir().join("library.db")).and_then(|lib| lib.songs())
            } else {
                Ok(Vec::new())
            };
            let _ = tx.send(local.map(|local| LibraryView::build(local, liked, &saved)));
        });
        match spawned {
            Ok(_) => self.library_rx = Some(rx),
            Err(err) => log::error!("No se pudo leer la biblioteca: {err}"),
        }
    }

    /// Usa la biblioteca armada en el otro hilo, si ya llegó.
    pub(super) fn poll_library(&mut self) {
        let Some(rx) = &self.library_rx else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("el hilo de la biblioteca terminó")),
        };
        self.library_rx = None;
        match result {
            Ok(view) => {
                self.songs = view.songs;
                self.search_keys = view.search_keys;
                self.song_index = view.index;
                self.albums = view.albums;
                self.artists = view.artists;
                self.folders = view.folders;
                self.genres = view.genres;
                self.years = view.years;
                self.rebuild_playlists();
                self.tracks.refresh();
                self.filter_library();
            }
            Err(err) => {
                log::error!("No se pudo leer la biblioteca: {err:#}");
                self.notify(format!("No se pudo leer la biblioteca: {err:#}"));
            }
        }
    }

    pub(super) fn rebuild_playlists(&mut self) {
        self.playlists_dirty = false;
        let remote = self.spotify.playlists.iter().map(|p| Playlist {
            name: p.name.clone(),
            author: p.owner.clone(),
            art: p.art.clone(),
            source: PlaylistSource::Spotify(p.uri.clone()),
        });
        let paths: Vec<PathBuf> = std::fs::read_dir(playlists_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_playlist(path))
            .collect();
        // Solo se vuelve a leer la lista que cambió desde la última vez.
        let mut art = std::mem::take(&mut self.playlist_art);
        art.retain(|path, _| paths.contains(path));
        let files: Vec<Playlist> = paths
            .into_iter()
            .map(|path| {
                let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                let cover = match art.get(&path) {
                    Some((when, cover)) if when.is_some() && *when == modified => cover.clone(),
                    _ => {
                        // La de su primera canción que tenga.
                        let cover = playlist::load(&path)
                            .ok()
                            .and_then(|songs| songs.into_iter().find_map(|s| s.art));
                        art.insert(path.clone(), (modified, cover.clone()));
                        cover
                    }
                };
                Playlist {
                    name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                    author: text::ON_THIS_PC.into(),
                    art: cover,
                    source: PlaylistSource::File(path),
                }
            })
            .collect();
        self.playlist_art = art;
        self.playlists = remote.chain(files).collect();
        self.playlists.sort_by_cached_key(|p| fold(&p.name));
        if !self.spotify.liked.is_empty() {
            let liked = Playlist {
                name: text::LIKED_SONGS.into(),
                author: self.spotify.profile.name.clone(),
                art: Some(LIKED_ART.into()),
                source: PlaylistSource::Liked,
            };
            self.playlists.insert(0, liked);
        }
        self.playlists.sort_by_cached_key(|p| pin_order(&self.prefs.pins, &p.source.id()));
        // Las favoritas abiertas siguen los cambios del corazón.
        if let Some(opened) = &mut self.opened
            && matches!(opened.source, Some(PlaylistSource::Liked))
        {
            opened.songs = Some(self.spotify.liked.clone());
        }
    }

    pub(crate) fn is_pinned(&self, source: &PlaylistSource) -> bool {
        self.prefs.pins.contains(&source.id())
    }

    pub(crate) fn toggle_pin(&mut self, source: &PlaylistSource) {
        let id = source.id();
        if self.is_pinned(source) {
            self.prefs.pins.retain(|pin| *pin != id);
        } else {
            self.prefs.pins.push(id);
        }
        self.playlists_dirty = true;
        self.save_config();
    }

    /// Canciones de la biblioteca que coinciden con la búsqueda.
    pub(super) fn filter_library(&mut self) {
        let words: Vec<String> = fold(&self.search).split_whitespace().map(str::to_owned).collect();
        let catalog = self.found.split_off(self.found_split.min(self.found.len()));
        self.found = if words.is_empty() {
            Vec::new()
        } else {
            // Las que mejor coinciden primero. Solo se copian las que coinciden.
            let mut hits: Vec<(u32, usize)> = self
                .search_keys
                .iter()
                .enumerate()
                .filter_map(|(i, key)| key.score(&words).map(|score| (score, i)))
                .collect();
            hits.sort_by_key(|&(score, i)| (Reverse(score), i));
            hits.into_iter().map(|(_, i)| self.songs[i].clone()).collect()
        };
        self.found_split = self.found.len();
        self.found.extend(catalog);
    }

    pub(crate) fn open_search(&mut self) {
        self.page = Page::Search;
        self.show_content();
        self.focus_search = true;
    }

    /// Cambió el texto del buscador.
    pub(crate) fn search_changed(&mut self) {
        self.found.clear();
        self.found_split = 0;
        self.found_items.clear();
        self.filter_library();
        let long_enough = self.search.trim().chars().count() >= 2;
        self.search_at = long_enough.then(|| Instant::now() + SEARCH_DELAY);
    }

    /// Abre un álbum, un artista o una carpeta.
    pub(crate) fn open_group(&mut self, kind: &'static str, group: &Group) {
        self.show_opened(Opened {
            kind,
            title: group.title.clone(),
            author: group.detail.clone(),
            art: group.songs.iter().find_map(|s| s.art.clone()),
            source: None,
            songs: Some(group.songs.clone()),
            from: self.page,
        });
    }

    pub(super) fn show_opened(&mut self, mut opened: Opened) {
        if let Some(old) = self.opened.as_ref().filter(|_| self.page == Page::Opened) {
            opened.from = old.from;
        }
        self.opened = Some(opened);
        self.show_tracks(Page::Opened);
    }

    /// Muestra la lista abierta o toda la biblioteca, sin filtro.
    pub(crate) fn show_tracks(&mut self, page: Page) {
        self.page = page;
        self.show_content();
        self.tracks = Tracks::default();
    }

    /// Abre el álbum de una canción, si está en la biblioteca.
    pub(crate) fn open_artist_of(&mut self, song: &Song) {
        if song.is_spotify() && !self.spotify.is_offline() {
            self.spotify.find_origin(song.id.clone(), true);
        }
    }

    pub(crate) fn open_album_of(&mut self, song: &Song) {
        if song.is_spotify() && !self.spotify.is_offline() {
            self.spotify.find_origin(song.id.clone(), false);
            return;
        }
        let has_song = |a: &&Group| a.songs.iter().any(|s| s.id == song.id);
        if let Some(album) = self.albums.iter().find(has_song).cloned() {
            self.open_group("Álbum", &album);
        } else {
            self.notify(format!("\"{}\" no está en tus álbumes.", song.album));
        }
    }

    /// Abre un álbum, artista o podcast de Spotify; sus canciones llegan después.
    pub(crate) fn open_remote(&mut self, kind: &'static str, item: &RemoteItem) {
        self.spotify.load_playlist(item.uri.clone());
        self.show_opened(Opened {
            kind,
            title: item.name.clone(),
            author: item.detail.clone(),
            art: item.art.clone(),
            source: Some(PlaylistSource::Spotify(item.uri.clone())),
            songs: None,
            from: self.page,
        });
    }

    pub(crate) fn open_playlist(&mut self, playlist: &Playlist) {
        let songs = match &playlist.source {
            PlaylistSource::Liked => Some(self.spotify.liked.clone()),
            PlaylistSource::Spotify(uri) => {
                self.spotify.load_playlist(uri.clone());
                None
            }
            PlaylistSource::File(path) => match playlist::load(path) {
                Ok(songs) => Some(songs),
                Err(err) => {
                    self.notify(format!("No se pudo abrir \"{}\": {err}", playlist.name));
                    return;
                }
            },
        };
        self.show_opened(Opened {
            kind: "Lista",
            title: playlist.name.clone(),
            author: playlist.author.clone(),
            art: playlist.art.clone(),
            source: Some(playlist.source.clone()),
            songs,
            from: self.page,
        });
    }

    pub(crate) fn delete_playlist(&mut self, name: &str, path: &Path) {
        let result = std::fs::read(path).and_then(|bytes| {
            std::fs::remove_file(path)?;
            Ok(bytes)
        });
        match result {
            Ok(bytes) => {
                let undo = Undo::Playlist(path.to_path_buf(), bytes);
                self.notify_undo(format!("Se borró la lista \"{name}\"."), undo);
            }
            Err(err) => self.notify(format!("No se pudo borrar \"{name}\": {err}")),
        }
        self.playlists_dirty = true;
    }

    /// Cambió el archivo de una lista: si está abierta, se vuelve a leer.
    pub(super) fn playlist_changed(&mut self, path: &Path) {
        self.playlists_dirty = true;
        if let Some(opened) = &mut self.opened
            && matches!(&opened.source, Some(PlaylistSource::File(open)) if open == path)
            && let Ok(songs) = playlist::load(path)
        {
            opened.songs = Some(songs);
            self.tracks.refresh();
        }
    }

    /// Modifica una lista guardada, con opción de deshacer.
    pub(super) fn edit_playlist(&mut self, path: &Path, text: String, edit: impl FnOnce(&mut Vec<Song>)) {
        let result = std::fs::read(path).and_then(|bytes| {
            let mut songs = playlist::load(path)?;
            edit(&mut songs);
            playlist::save(path, &songs)?;
            Ok(bytes)
        });
        match result {
            Ok(bytes) => {
                self.notify_undo(text, Undo::Playlist(path.to_path_buf(), bytes));
                self.playlist_changed(path);
            }
            Err(err) => self.notify(format!("No se pudo cambiar la lista: {err}")),
        }
    }

    pub(crate) fn add_to_playlist(&mut self, name: &str, path: &Path, songs: Vec<Song>) {
        let text = match &songs[..] {
            [song] => format!("\"{}\" se agregó a \"{name}\".", song.title),
            songs => format!("{} en \"{name}\".", song_count(songs.len())),
        };
        self.edit_playlist(path, text, |list| list.extend(songs));
    }

    /// Quita la canción que se ve en el lugar `i`, que cambia con el orden.
    pub(crate) fn remove_from_playlist(&mut self, path: &Path, song: &Song, i: usize) {
        self.edit_playlist(path, format!("Se quitó \"{}\".", song.title), |list| {
            let here = list.get(i).is_some_and(|s| s.id == song.id).then_some(i);
            if let Some(i) = here.or_else(|| list.iter().position(|s| s.id == song.id)) {
                list.remove(i);
            }
        });
    }

    pub(crate) fn move_in_playlist(&mut self, path: &Path, song: &Song, from: usize, to: usize) {
        self.edit_playlist(path, format!("Se movió \"{}\".", song.title), |list| {
            if to < list.len() && list.get(from).is_some_and(|s| s.id == song.id) {
                let song = list.remove(from);
                list.insert(to, song);
            }
        });
    }

    pub(crate) fn rename_playlist(&mut self, path: &Path, name: &str) {
        let Some((name, new)) = playlist_file(name) else {
            return;
        };
        // Cambiar solo mayúsculas apunta al mismo archivo.
        let same = fold(&path.to_string_lossy()) == fold(&new.to_string_lossy());
        if new.exists() && !same {
            self.notify(format!("Ya tienes una lista llamada \"{name}\"."));
            return;
        }
        if let Err(err) = std::fs::rename(path, &new) {
            self.notify(format!("No se pudo cambiar el nombre: {err}"));
            return;
        }
        // Deshacer un cambio anterior recrearía el archivo con el nombre viejo.
        self.notice = None;
        let (old, source) = (path.to_string_lossy(), PlaylistSource::File(new));
        for pin in self.prefs.pins.iter_mut().filter(|pin| **pin == old) {
            *pin = source.id();
        }
        if let Some(opened) = &mut self.opened {
            opened.title = name;
            opened.source = Some(source);
        }
        self.playlists_dirty = true;
        self.save_config();
    }

    /// Guarda la cola como lista con el nombre escrito en el panel.
    pub(crate) fn save_queue(&mut self) {
        let songs = self.queue.items().to_vec();
        self.create_playlist(&songs);
    }

    /// Crea una lista con el nombre escrito. Devuelve si se pudo.
    pub(crate) fn create_playlist(&mut self, songs: &[Song]) -> bool {
        let Some((name, path)) = playlist_file(&self.list_name) else {
            return false;
        };
        if path.exists() {
            self.notify(format!("Ya tienes una lista llamada \"{name}\"."));
            return false;
        }
        let _ = std::fs::create_dir_all(playlists_dir());
        let result = playlist::save(&path, songs);
        match &result {
            Ok(()) => {
                self.notify(format!("Se guardó la lista \"{name}\"."));
                self.list_name.clear();
                self.playlists_dirty = true;
            }
            Err(err) => self.notify(format!("No se pudo guardar la lista: {err}")),
        }
        result.is_ok()
    }

    pub(crate) fn import_playlist(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Importar lista")
            .add_filter("Lista M3U", &["m3u8", "m3u"])
            .pick_file()
        else {
            return;
        };
        // Guardarla de nuevo deja rutas absolutas: las relativas se romperían.
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let dest = playlists_dir().join(format!("{name}.m3u8"));
        if dest.exists() {
            self.notify(format!("Ya tienes una lista llamada \"{name}\"."));
            return;
        }
        let _ = std::fs::create_dir_all(playlists_dir());
        match playlist::load(&path).and_then(|songs| playlist::save(&dest, &songs)) {
            Ok(()) => self.playlists_dirty = true,
            Err(err) => self.notify(format!("No se pudo importar la lista: {err}")),
        }
    }

    pub(crate) fn open_file(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Abrir audio")
            .add_filter("Audio", &library::AUDIO_EXTS);
        if let Some(dir) = self.prefs.last_dir.as_ref() {
            dialog = dialog.set_directory(dir);
        }
        let Some(paths) = dialog.pick_files() else {
            return;
        };
        self.prefs.last_dir = paths
            .first()
            .and_then(|p| p.parent())
            .map(|d| d.to_string_lossy().into_owned());
        let songs = paths.iter().map(|p| self.song_for(p)).collect();
        self.play_all(songs);
    }

    pub(crate) fn choose_avatar(&mut self) {
        let dialog = rfd::FileDialog::new()
            .set_title("Elegir foto")
            .add_filter("Imagen", &["png", "jpg", "jpeg"]);
        if let Some(path) = dialog.pick_file() {
            self.avatar.choose(avatar::Source::File(path));
        }
    }

    pub(crate) fn add_music_folder(&mut self) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Carpeta de música")
            .pick_folder()
        else {
            return;
        };
        let folder = folder.to_string_lossy().into_owned();
        if !self.prefs.music_folders.contains(&folder) {
            self.prefs.music_folders.push(folder);
            self.save_config();
            self.restart_watch();
        }
        self.start_scan();
    }

    /// Vuelve a leer las carpetas de música; solo lee lo que cambió.
    pub(crate) fn rescan_library(&mut self) {
        if self.prefs.music_folders.is_empty() {
            self.notify("Agrega una carpeta de música primero.".into());
        } else {
            self.start_scan();
        }
    }

    /// Vigila las carpetas de música de ahora.
    pub(crate) fn restart_watch(&mut self) {
        let folders: Vec<PathBuf> = self.prefs.music_folders.iter().map(PathBuf::from).collect();
        self.folder_watch = if folders.is_empty() { None } else { FolderWatcher::new(&folders) };
    }

    /// Escribe las etiquetas en cada archivo. Si uno está sonando, lo suelta
    /// mientras tanto y sigue en el mismo punto. Devuelve los que fallaron.
    pub(crate) fn save_tags(&mut self, paths: &[String], edit: &TagEdit) -> Vec<(String, String)> {
        let current = self.queue.current().map(|s| s.id.clone()).filter(|id| paths.contains(id));
        let mut resume = None;
        if let Some(engine) = &self.engine {
            // El archivo que sigue también queda abierto si ya se preparó.
            if self.next_file.as_ref().is_some_and(|n| paths.contains(&n.id)) {
                engine.clear_next();
                self.next_file = None;
            }
            if let Some(id) = current.filter(|_| self.wants_play && !self.spotify.is_active()) {
                resume = Some((id, engine.position(), engine.is_paused()));
                engine.stop();
            }
        }

        let mut failed = Vec::new();
        for path in paths {
            if let Err(err) = tags::write(Path::new(path), edit) {
                log::warn!("No se pudieron guardar las etiquetas de {path}: {err:#}");
                failed.push((path.clone(), format!("{err:#}")));
            } else {
                self.art.invalidate(path);
            }
        }

        if let (Some((id, position, paused)), Some(engine)) = (resume, &self.engine) {
            match engine.play_file(Path::new(&id)) {
                Ok(duration) => {
                    self.file_duration = duration;
                    if let Err(err) = engine.seek(position) {
                        log::warn!("No se pudo volver al mismo punto: {err}");
                    }
                    if paused {
                        engine.pause();
                    }
                }
                Err(err) => {
                    self.wants_play = false;
                    self.notify(format!("No se pudo volver a abrir la canción: {err:#}"));
                }
            }
        }

        // Las copias se actualizan ya; el escaneo corrige el índice después.
        let saved: Vec<&String> = paths.iter().filter(|p| !failed.iter().any(|(f, _)| f == *p)).collect();
        if saved.is_empty() {
            return failed;
        }
        let patch = |song: &mut Song| {
            if saved.contains(&&song.id) {
                tags::apply(song, edit);
            }
        };
        self.songs.iter_mut().for_each(patch);
        self.search_keys = self.songs.iter().map(Song::search_key).collect();
        self.recents.iter_mut().for_each(patch);
        self.queue.patch(patch);
        if let Some(songs) = self.opened.as_mut().and_then(|o| o.songs.as_mut()) {
            songs.iter_mut().for_each(patch);
        }
        if let Some(song) = self.queue.current().filter(|s| saved.contains(&&s.id)).cloned() {
            self.publish_song(None);
            if let Some(key) = song.art {
                let tx = self.cover_tx.clone();
                std::thread::spawn(move || {
                    if let Some(bytes) = art::load(&key) {
                        let _ = tx.send((song.id, bytes));
                    }
                });
            }
        }
        self.save_session();
        self.start_scan();
        failed
    }

    /// Busca en internet la portada de los álbumes que no tienen.
    pub(crate) fn find_missing_covers(&mut self, albums: Vec<Group>) {
        let albums: Vec<Group> =
            albums.into_iter().filter(|a| a.songs.iter().any(|s| !s.is_spotify())).collect();
        if albums.is_empty() || self.cover_job.is_some() {
            return;
        }
        let busy = self.queue.current().filter(|s| !s.is_spotify()).map(|s| s.id.clone());
        let (tx, rx) = mpsc::channel();
        let total = albums.len();
        online::spawn_cover_job(albums, busy, tx);
        self.cover_job = Some((rx, (0, total)));
        self.notify(match total {
            1 => "Buscando la portada…".to_owned(),
            n => format!("Buscando portadas de {n} álbumes…"),
        });
    }

    /// Deja de buscar portadas. Las ya guardadas se quedan.
    pub(crate) fn cancel_covers(&mut self) {
        if self.cover_job.take().is_some() {
            self.notify("Se canceló la búsqueda de portadas.".into());
            self.start_scan();
        }
    }

    /// Avance de la búsqueda de portadas, si hay una.
    pub(crate) fn cover_progress(&self) -> Option<(usize, usize)> {
        self.cover_job.as_ref().map(|(_, progress)| *progress)
    }

    pub(super) fn poll_covers(&mut self) {
        let Some((rx, _)) = &self.cover_job else {
            return;
        };
        let events: Vec<CoverEvent> = rx.try_iter().collect();
        for event in events {
            match event {
                CoverEvent::Progress(done, total) => {
                    if let Some((_, progress)) = &mut self.cover_job {
                        *progress = (done, total);
                    }
                }
                CoverEvent::Saved(paths) => {
                    for path in &paths {
                        self.art.invalidate(path);
                    }
                }
                CoverEvent::Deferred(path, bytes) => {
                    let edit = TagEdit { cover: Some(CoverEdit::Replace(bytes)), ..Default::default() };
                    self.save_tags(&[path], &edit);
                }
                CoverEvent::Done { found, missing } => {
                    self.cover_job = None;
                    self.notify(match (found, missing) {
                        (0, 0) => "Todos tus álbumes ya tienen portada.".to_owned(),
                        (found, 0) => format!("Portadas: {found} encontradas."),
                        (found, missing) => format!("Portadas: {found} encontradas, {missing} sin resultado."),
                    });
                    if found > 0 {
                        self.start_scan();
                    }
                    return;
                }
            }
        }
    }

    /// Actualiza el índice. Sin carpetas, lo vacía.
    pub(crate) fn start_scan(&mut self) {
        let (tx, rx) = mpsc::channel();
        library::spawn_scan(
            self.prefs.music_folders.iter().map(PathBuf::from).collect(),
            Config::dir().join("library.db"),
            tx,
        );
        self.scan_rx = Some(rx);
        self.scan_progress = Some((0, 0));
    }

    /// Detiene el escaneo. Lo que ya leyó queda en el índice.
    pub(crate) fn cancel_scan(&mut self) {
        if self.scan_rx.take().is_some() {
            self.scan_progress = None;
            self.library_dirty = true;
            self.notify("Se canceló la búsqueda de música.".into());
        }
    }

    pub(super) fn poll_scan(&mut self) {
        let Some(rx) = &self.scan_rx else {
            return;
        };
        for event in rx.try_iter().collect::<Vec<_>>() {
            match event {
                ScanEvent::Progress(done, total) => self.scan_progress = Some((done, total)),
                ScanEvent::Done(added, removed) => {
                    log::info!("Escaneo listo: +{added} actualizadas, -{removed} quitadas");
                    if added + removed > 0 {
                        self.notify(format!(
                            "Biblioteca actualizada: {added} nuevas o cambiadas, {removed} quitadas."
                        ));
                    }
                    self.library_dirty = true;
                    self.scan_rx = None;
                    self.scan_progress = None;
                }
                ScanEvent::Error(err) => {
                    self.scan_rx = None;
                    self.scan_progress = None;
                    self.notify(format!("No se pudieron leer tus carpetas: {err}"));
                }
            }
        }
    }
}
