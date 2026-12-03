pub mod auth;
pub mod device;
mod state;

pub use state::{LibraryStatus, PlaybackStatus, Playlist, Spotify, Update};

/// Pista de Spotify con metadatos resueltos.
#[derive(Clone, Debug)]
pub struct SpotifyItem {
    pub uri: String,
    pub title: String,
    pub artists: String,
    pub album: String,
    pub duration_ms: u32,
    pub art_url: Option<String>,
}
