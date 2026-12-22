//! Lecturas de la API de Spotify y su conversión a canciones.

use super::*;

pub(super) fn to_u16(volume: f32) -> u16 {
    (volume.clamp(0.0, 1.0) * u16::MAX as f32).round() as u16
}

/// Junta todas las páginas de una consulta; `on_page` recibe cada una al llegar.
pub(super) fn all_pages<T: serde::de::DeserializeOwned>(
    fetch: impl Fn(u32) -> ClientResult<Page<T>>,
    mut on_page: impl FnMut(&[T]),
) -> Result<Vec<T>, String> {
    let mut items = Vec::new();
    loop {
        let page = fetch(items.len() as u32).map_err(|err| err.to_string())?;
        on_page(&page.items);
        let last = page.items.is_empty() || page.next.is_none();
        items.extend(page.items);
        if last || items.len() >= MAX_ITEMS {
            return Ok(items);
        }
    }
}

pub(super) fn collection_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    if uri.starts_with("spotify:album:") {
        album_songs(api, uri)
    } else if uri.starts_with("spotify:artist:") {
        artist_songs(api, uri)
    } else if uri.starts_with("spotify:show:") {
        show_songs(api, uri)
    } else {
        playlist_songs(api, uri)
    }
}

pub(super) fn album_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    let id = AlbumId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let album = api.call(|c| c.album(id.as_ref(), None)).map_err(|err| err.to_string())?;
    let (artists, art) = (artist_names(&album.artists), pick_image(&album.images));
    let tracks = all_pages(
        |offset| api.call(|c| c.album_track_manual(id.as_ref(), None, Some(50), Some(offset))),
        |_| {},
    )?;
    Ok(tracks
        .into_iter()
        .filter_map(|track| album_song(track, &album.name, &artists, art.clone()))
        .collect())
}

/// Últimos lanzamientos del artista. Spotify quitó sus canciones más
/// populares, así que se juntan las pistas de sus discos más recientes.
pub(super) fn artist_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    let id = ArtistId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let releases = api
        .call(|c| {
            let kinds = [AlbumType::Album, AlbumType::Single];
            c.artist_albums_manual(id.as_ref(), kinds, None, Some(ARTIST_RELEASES), Some(0))
        })
        .map_err(|err| err.to_string())?;
    let mut songs = Vec::new();
    for album in releases.items {
        let Some(album_id) = album.id else {
            continue;
        };
        let (artists, art) = (artist_names(&album.artists), pick_image(&album.images));
        match api.call(|c| c.album_track_manual(album_id.as_ref(), None, Some(50), Some(0))) {
            Ok(page) => songs.extend(
                page.items
                    .into_iter()
                    .filter_map(|track| album_song(track, &album.name, &artists, art.clone())),
            ),
            Err(err) => log::warn!("Spotify: pistas de {}: {err}", album.name),
        }
    }
    Ok(songs)
}

pub(super) fn show_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    let id = ShowId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let show = api.call(|c| c.get_a_show(id.as_ref(), None)).map_err(|err| err.to_string())?;
    let art = pick_image(&show.images);
    let episodes = all_pages(
        |offset| {
            api.call(|c| c.get_shows_episodes_manual(id.as_ref(), None, Some(50), Some(offset)))
        },
        |_| {},
    )?;
    Ok(episodes
        .into_iter()
        .map(|episode| episode_song(episode, &show.name, art.clone()))
        .collect())
}

/// Artistas seguidos. Spotify los pagina con un cursor, no con posiciones.
pub(super) fn followed_artists(api: &Api) -> Result<Vec<rspotify::model::FullArtist>, String> {
    let mut items = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = api
            .call(|c| c.current_user_followed_artists(after.as_deref(), Some(50)))
            .map_err(|err| err.to_string())?;
        let next = page.cursors.and_then(|cursor| cursor.after);
        let empty = page.items.is_empty();
        items.extend(page.items);
        match next {
            Some(next) if !empty && items.len() < MAX_ITEMS => after = Some(next),
            _ => return Ok(items),
        }
    }
}

pub(super) fn playlist_songs(api: &Api, uri: &str) -> Result<Vec<Song>, String> {
    let id = PlaylistId::from_id_or_uri(uri).map_err(|err| err.to_string())?;
    let items = all_pages(
        |offset| {
            let id = id.as_ref();
            api.call(|c| c.playlist_items_manual(id, None, None, Some(100), Some(offset)))
        },
        |_| {},
    )?;
    Ok(items
        .into_iter()
        .filter_map(|i| match i.item {
            Some(PlayableItem::Track(track)) => to_song(track),
            _ => None,
        })
        .collect())
}

pub(super) fn snapshot(playback: rspotify::model::CurrentPlaybackContext) -> RemoteSnapshot {
    let repeat = match playback.repeat_state {
        RepeatState::Track => (false, true),
        RepeatState::Context => (true, false),
        RepeatState::Off => (false, false),
    };
    RemoteSnapshot {
        device_id: playback.device.id,
        device_name: playback.device.name,
        song: playback.item.and_then(playable_song),
        playing: playback.is_playing,
        position_ms: playback.progress.map_or(0, |p| p.num_milliseconds().max(0) as u32),
        volume: playback.device.volume_percent.map(|v| (v.min(100) * u16::MAX as u32 / 100) as u16),
        shuffle: playback.shuffle_state,
        repeat,
    }
}

pub(super) fn playable_song(item: PlayableItem) -> Option<Song> {
    match item {
        PlayableItem::Track(track) => to_song(track),
        PlayableItem::Episode(episode) => Some(full_episode_song(episode)),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

pub(super) fn full_episode_song(episode: FullEpisode) -> Song {
    let show = episode.show.name.clone();
    Song {
        id: episode.id.uri(),
        artist: show.clone(),
        artists: vec![show.clone()],
        album: show,
        art: pick_image(&episode.images).or_else(|| pick_image(&episode.show.images)),
        title: episode.name,
        duration: episode.duration.num_milliseconds() as f32 / 1000.0,
        ..Default::default()
    }
}

pub(super) fn artist_names(artists: &[SimplifiedArtist]) -> String {
    artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Pista de un álbum: el álbum y la portada vienen del álbum, no de la pista.
pub(super) fn album_song(
    track: SimplifiedTrack,
    album: &str,
    album_artist: &str,
    art: Option<String>,
) -> Option<Song> {
    Some(Song {
        id: track.id?.uri(),
        artist: artist_names(&track.artists),
        artists: track.artists.iter().map(|a| a.name.clone()).collect(),
        album_artist: album_artist.to_owned(),
        album: album.to_owned(),
        art,
        title: track.name,
        track: Some(track.track_number),
        duration: track.duration.num_milliseconds() as f32 / 1000.0,
        quality: None,
        ..Default::default()
    })
}

/// Episodio de un podcast: el show va de artista y de álbum.
pub(super) fn episode_song(episode: SimplifiedEpisode, show: &str, show_art: Option<String>) -> Song {
    Song {
        id: episode.id.uri(),
        artist: show.to_owned(),
        artists: vec![show.to_owned()],
        album: show.to_owned(),
        art: pick_image(&episode.images).or(show_art),
        title: episode.name,
        duration: episode.duration.num_milliseconds() as f32 / 1000.0,
        ..Default::default()
    }
}

pub(super) fn to_song(track: FullTrack) -> Option<Song> {
    Some(Song {
        id: track.id?.uri(),
        artist: artist_names(&track.artists),
        artists: track.artists.iter().map(|a| a.name.clone()).collect(),
        album_artist: artist_names(&track.album.artists),
        art: pick_image(&track.album.images),
        title: track.name,
        album: track.album.name,
        track: Some(track.track_number),
        duration: track.duration.num_milliseconds() as f32 / 1000.0,
        quality: None,
        ..Default::default()
    })
}

/// La imagen más chica que se vea nítida como miniatura.
pub(super) fn pick_image(images: &[Image]) -> Option<String> {
    images
        .iter()
        .filter(|i| i.width.is_some_and(|w| w >= 200))
        .min_by_key(|i| i.width)
        .or(images.first())
        .map(|i| i.url.clone())
}
