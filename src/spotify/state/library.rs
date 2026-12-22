//! Biblioteca de Spotify: favoritas, listas, álbumes, artistas y podcasts.

use super::*;

impl Spotify {
    // ——— Biblioteca ———————————————————————————————————————————

    /// Corre una consulta en otro hilo; sus resultados llegan a `poll`.
    pub(super) fn query(&self, f: impl FnOnce(&Api, &mpsc::Sender<Fetch>) + Send + 'static) {
        if self.offline {
            return;
        }
        if let Some(api) = self.api.clone() {
            let tx = self.tx.clone();
            std::thread::spawn(move || f(&api, &tx));
        }
    }

    pub fn login(&mut self) {
        self.library = LibraryStatus::LoginPending;
        self.login_started = Some(Instant::now());
        self.query(|api, tx| {
            let _ = tx.send(match api.with(auth::login_blocking) {
                Ok(()) => Fetch::LoggedIn,
                Err(err) => Fetch::LibraryErr(format!("{err:#}")),
            });
        });
    }

    /// Abandona el login pendiente y libera su puerto local.
    pub fn cancel_login(&mut self, status: LibraryStatus) {
        self.login_started = None;
        self.library = status;
        auth::cancel_login(auth::LIBRARY_PORT);
    }

    /// Canciones guardadas y playlists. Las canciones llegan por páginas, para
    /// que las primeras aparezcan de inmediato.
    pub(super) fn load_library(&mut self) {
        self.liked.clear();
        self.load_collections();
        self.query(|api, tx| match api.call(|c| c.me()) {
            Ok(user) => {
                let name = user.display_name.unwrap_or_default();
                let art = user.images.as_deref().and_then(pick_image);
                let id = user.id.id().to_owned();
                let _ = tx.send(Fetch::Profile(Profile { id, name, art }));
            }
            Err(err) => log::warn!("Spotify: perfil: {err}"),
        });
        self.query(|api, tx| {
            let playlists = all_pages(
                |offset| api.call(|c| c.current_user_playlists_manual(Some(50), Some(offset))),
                |_| {},
            );
            let _ = tx.send(match playlists {
                Ok(items) => Fetch::Playlists(
                    items
                        .into_iter()
                        .map(|p| RemotePlaylist {
                            uri: p.id.uri(),
                            name: p.name,
                            owner: p.owner.display_name.unwrap_or_default(),
                            owner_id: p.owner.id.id().to_owned(),
                            collaborative: p.collaborative,
                            total: p.items.total,
                            art: pick_image(&p.images),
                        })
                        .collect(),
                ),
                Err(err) => Fetch::LibraryErr(err),
            });
            let liked = all_pages(
                |offset| {
                    api.call(|c| c.current_user_saved_tracks_manual(None, Some(50), Some(offset)))
                },
                |page| {
                    let songs = page.iter().filter_map(|s| to_song(s.track.clone())).collect();
                    let _ = tx.send(Fetch::Liked(songs));
                },
            );
            if let Err(err) = liked {
                let _ = tx.send(Fetch::LibraryErr(err));
            }
        });
    }

    /// Álbumes, artistas y podcasts. Si falla alguno (por ejemplo, falta un
    /// permiso de una sesión anterior), solo se queda sin esa sección.
    pub(super) fn load_collections(&self) {
        self.query(|api, tx| {
            let albums = all_pages(
                |offset| api.call(|c| c.current_user_saved_albums_manual(None, Some(50), Some(offset))),
                |_| {},
            );
            match albums {
                Ok(items) => {
                    let items = items
                        .into_iter()
                        .map(|a| RemoteItem {
                            uri: a.album.id.uri(),
                            detail: artist_names(&a.album.artists),
                            art: pick_image(&a.album.images),
                            name: a.album.name,
                        })
                        .collect();
                    let _ = tx.send(Fetch::Albums(items));
                }
                Err(err) => log::warn!("Spotify: álbumes: {err}"),
            }
        });
        self.query(|api, tx| match followed_artists(api) {
            Ok(items) => {
                let items = items
                    .into_iter()
                    .map(|a| RemoteItem {
                        uri: a.id.uri(),
                        art: pick_image(&a.images),
                        name: a.name,
                        detail: String::new(),
                    })
                    .collect();
                let _ = tx.send(Fetch::Artists(items));
            }
            Err(err) => log::warn!("Spotify: artistas: {err}"),
        });
        self.query(|api, tx| {
            let shows = all_pages(
                |offset| api.call(|c| c.get_saved_show_manual(Some(50), Some(offset))),
                |_| {},
            );
            match shows {
                Ok(items) => {
                    let items = items
                        .into_iter()
                        .map(|s| RemoteItem {
                            uri: s.show.id.uri(),
                            // Spotify ya no entrega quién lo publica.
                            detail: String::new(),
                            art: pick_image(&s.show.images),
                            name: s.show.name,
                        })
                        .collect();
                    let _ = tx.send(Fetch::Shows(items));
                }
                Err(err) => log::warn!("Spotify: podcasts: {err}"),
            }
        });
    }

    /// Canciones de una lista, un álbum, un artista o un podcast, según su URI.
    pub fn load_playlist(&self, uri: String) {
        self.query(move |api, tx| {
            let songs = collection_songs(api, &uri);
            let _ = tx.send(Fetch::Playlist(uri, songs));
        });
    }

    /// Busca el álbum (o el primer artista) de una canción para abrirlo.
    pub fn find_origin(&self, song: String, artist: bool) {
        self.query(move |api, tx| {
            let Ok(id) = TrackId::from_id_or_uri(&song) else {
                return;
            };
            let track = match api.call(|c| c.track(id.as_ref(), None)) {
                Ok(track) => track,
                Err(err) => {
                    log::warn!("Spotify: canción: {err}");
                    let _ = tx.send(Fetch::Notice("No se pudo abrir desde Spotify.".into()));
                    return;
                }
            };
            let item = if artist {
                track.artists.first().and_then(|a| {
                    let uri = a.id.as_ref()?.uri();
                    Some(("Artista", RemoteItem { uri, name: a.name.clone(), detail: String::new(), art: None }))
                })
            } else {
                track.album.id.as_ref().map(|id| {
                    ("Álbum", RemoteItem {
                        uri: id.uri(),
                        name: track.album.name.clone(),
                        detail: artist_names(&track.album.artists),
                        art: pick_image(&track.album.images),
                    })
                })
            };
            if let Some((kind, item)) = item {
                let _ = tx.send(Fetch::Origin(kind, item));
            }
        });
    }

    /// ¿Puedes cambiar esta lista? Es tuya o colaborativa.
    pub fn can_edit(&self, uri: &str) -> bool {
        self.library == LibraryStatus::Ready
            && !self.offline
            && self.playlists.iter().any(|p| {
                p.uri == uri && (p.collaborative || (!p.owner_id.is_empty() && p.owner_id == self.profile.id))
            })
    }

    /// ¿La lista abierta tiene todas sus canciones a la vista? Si Spotify
    /// esconde algunas, las posiciones no coinciden y no se puede reordenar.
    pub fn is_complete(&self, uri: &str, shown: usize) -> bool {
        self.playlists.iter().any(|p| p.uri == uri && p.total as usize == shown)
    }

    /// Cambia una lista de Spotify y, al terminar, la vuelve a pedir.
    pub(super) fn edit_playlist(
        &self,
        uri: String,
        f: impl FnOnce(&AuthCodePkceSpotify, PlaylistId<'_>) -> ClientResult<()> + Send + 'static,
    ) {
        self.query(move |api, tx| {
            let Ok(id) = PlaylistId::from_id_or_uri(&uri) else {
                return;
            };
            match api.call(|c| f(c, id.as_ref())) {
                Ok(()) => {
                    let songs = playlist_songs(api, &uri);
                    let _ = tx.send(Fetch::Playlist(uri, songs));
                }
                Err(err) => {
                    log::warn!("Spotify: editar lista: {err}");
                    let _ = tx.send(Fetch::Notice("No se pudo cambiar la lista en Spotify.".into()));
                }
            }
        });
    }

    /// Agrega canciones (por URI) al final de una lista de Spotify.
    pub fn add_to_playlist(&self, uri: String, songs: Vec<String>) {
        self.edit_playlist(uri, move |c, id| {
            let ids: Vec<TrackId> = songs.iter().filter_map(|s| TrackId::from_id_or_uri(s).ok()).collect();
            if ids.is_empty() {
                return Ok(());
            }
            c.playlist_add_items(id, ids.into_iter().map(PlayableId::Track), None).map(|_| ())
        });
    }

    /// Quita una canción de una lista de Spotify, donde esté.
    pub fn remove_from_playlist(&self, uri: String, song: String) {
        self.edit_playlist(uri, move |c, id| {
            let Ok(track) = TrackId::from_id_or_uri(&song) else {
                return Ok(());
            };
            c.playlist_remove_all_occurrences_of_items(id, [PlayableId::Track(track)], None).map(|_| ())
        });
    }

    /// Mueve la canción de la posición `from` a la posición `to` de la lista.
    pub fn move_in_playlist(&self, uri: String, from: usize, to: usize) {
        // Spotify cuenta el lugar de inserción antes de quitar la canción.
        let before = if to > from { to + 1 } else { to };
        self.edit_playlist(uri, move |c, id| {
            c.playlist_reorder_items(id, Some(from as i32), Some(before as i32), Some(1), None).map(|_| ())
        });
    }

    /// Busca en el catálogo. Sin sesión no hace nada.
    pub fn search(&self, text: String) {
        if self.library != LibraryStatus::Ready {
            return;
        }
        let words = text.clone();
        self.query(move |api, tx| {
            let kinds = [SearchType::Album, SearchType::Artist, SearchType::Show];
            let result = api.call(|c| c.search_multiple(&words, kinds, None, None, Some(5), None));
            match result {
                Ok(found) => {
                    let mut items = Vec::new();
                    for album in found.albums.into_iter().flat_map(|p| p.items) {
                        let Some(id) = album.id else { continue };
                        items.push(("Álbum", RemoteItem {
                            uri: id.uri(),
                            detail: artist_names(&album.artists),
                            art: pick_image(&album.images),
                            name: album.name,
                        }));
                    }
                    for artist in found.artists.into_iter().flat_map(|p| p.items) {
                        items.push(("Artista", RemoteItem {
                            uri: artist.id.uri(),
                            art: pick_image(&artist.images),
                            name: artist.name,
                            detail: String::new(),
                        }));
                    }
                    for show in found.shows.into_iter().flat_map(|p| p.items) {
                        items.push(("Podcast", RemoteItem {
                            uri: show.id.uri(),
                            art: pick_image(&show.images),
                            name: show.name,
                            detail: String::new(),
                        }));
                    }
                    let _ = tx.send(Fetch::SearchItems(words, items));
                }
                Err(err) => log::warn!("Spotify: búsqueda de álbumes: {err}"),
            }
        });
        self.query(move |api, tx| {
            let result =
                api.call(|c| c.search(&text, SearchType::Track, None, None, Some(10), None));
            match result {
                Ok(SearchResult::Tracks(page)) => {
                    let songs = page.items.into_iter().filter_map(to_song).collect();
                    let _ = tx.send(Fetch::Search(text, songs));
                }
                Ok(_) => {}
                Err(err) => log::warn!("Spotify: búsqueda: {err}"),
            }
        });
    }

    pub fn is_liked(&self, id: &str) -> bool {
        self.liked.iter().any(|s| s.id == id)
    }

    /// Guarda o quita una canción de las favoritas. Se ve de inmediato y se
    /// deshace si Spotify no lo acepta.
    pub fn toggle_like(&mut self, song: Song) {
        let like = !self.is_liked(&song.id);
        self.set_liked(&song, like);
        self.query(move |api, tx| {
            let result = api.call(|c| {
                let Ok(id) = TrackId::from_id_or_uri(&song.id) else {
                    return Ok(());
                };
                let id = [LibraryId::Track(id)];
                if like { c.library_add(id) } else { c.library_remove(id) }
            });
            if let Err(err) = result {
                log::warn!("Spotify: favoritas: {err}");
                let _ = tx.send(Fetch::LikeErr(song, like));
            }
        });
    }

    pub(super) fn set_liked(&mut self, song: &Song, like: bool) {
        self.liked.retain(|s| s.id != song.id);
        if like {
            self.liked.insert(0, song.clone());
        }
    }
}
