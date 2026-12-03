pub mod auth;
pub mod device;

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

/// Resultados de las consultas a la Web API (hilos de fondo → UI).
pub enum SpotifyFetch {
    Token(String),
    Playlists(Vec<(String, String)>, bool),
    Items(Vec<SpotifyItem>),
    Meta(SpotifyItem, Option<Vec<u8>>),
    Err(String),
}
