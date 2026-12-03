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
    LoggedIn,
    /// (uri, nombre) de cada playlist, y si quedan más páginas.
    Playlists(Vec<(String, String)>, bool),
    Items(Vec<SpotifyItem>),
    /// Portada de la pista con esa URI.
    Cover(String, Vec<u8>),
    /// Falló el login o la carga de playlists: la biblioteca no está lista.
    LibraryErr(String),
    Err(String),
}
