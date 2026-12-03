//! Los dos inicios de sesión de Spotify, ambos OAuth PKCE con redirect local.
//!
//! - Biblioteca (Web API): el usuario registra una app gratis en el Developer
//!   Dashboard y pega su Client ID. El token queda en
//!   `%APPDATA%\rust-n-roll\token.json`.
//! - Reproducción (librespot): usa el Client ID nativo de Spotify, porque los
//!   tokens de apps de terceros no sirven para conectarse como reproductor.
//!   Requiere Premium.

use std::io::Write;
use std::net::TcpStream;
use std::path::PathBuf;

use librespot_oauth::{OAuthClientBuilder, OAuthError};
use rspotify::prelude::*;
use rspotify::{scopes, AuthCodePkceSpotify, Config, Credentials, OAuth};

pub const REDIRECT_URI: &str = "http://127.0.0.1:8989/login";
pub const LIBRARY_PORT: u16 = 8989;

const PLAYBACK_REDIRECT_URI: &str = "http://127.0.0.1:8898/login";
pub const PLAYBACK_PORT: u16 = 8898;

/// Construye el cliente PKCE sincrónico (ureq).
pub fn build_client(client_id: &str, cache_path: PathBuf) -> AuthCodePkceSpotify {
    let credentials = Credentials::new_pkce(client_id);
    let oauth = OAuth {
        redirect_uri: REDIRECT_URI.to_owned(),
        scopes: scopes!(
            "user-read-private",
            "user-read-email",
            "user-library-read",
            "playlist-read-private",
            "playlist-read-collaborative"
        ),
        ..Default::default()
    };
    let config = Config {
        cache_path,
        token_cached: true,
        token_refreshing: true,
        ..Default::default()
    };
    AuthCodePkceSpotify::with_config(credentials, oauth, config)
}

/// Login de la biblioteca: abre el navegador y guarda el token en el cliente.
/// Bloquea hasta que el usuario autoriza (correr en hilo aparte).
pub fn login_blocking(client: &mut AuthCodePkceSpotify) -> anyhow::Result<()> {
    let url = client.get_authorize_url(None)?;
    client.prompt_for_token(&url)?;
    Ok(())
}

/// Carga en el cliente el token guardado. Si expiró, rspotify lo renueva solo
/// en la primera consulta. Devuelve si había uno utilizable.
pub fn restore_token(client: &AuthCodePkceSpotify) -> bool {
    match client.read_token_cache(true) {
        Ok(Some(token)) => {
            *client.get_token().lock().unwrap() = Some(token);
            true
        }
        Ok(None) => false,
        Err(err) => {
            log::warn!("Cache de token de Spotify: {err}");
            false
        }
    }
}

/// Token para reproducir. Bloquea hasta que el usuario autoriza.
pub fn playback_token(client_id: &str) -> anyhow::Result<String> {
    let client = OAuthClientBuilder::new(client_id, PLAYBACK_REDIRECT_URI, vec!["streaming"])
        .open_in_browser()
        .with_custom_message("Listo. Ya puedes cerrar esta ventana y volver a Rust'n'Roll.")
        .build()?;
    match client.get_access_token() {
        Ok(token) => Ok(token.access_token),
        Err(OAuthError::AuthCodeNotFound { .. }) => {
            anyhow::bail!("se canceló el inicio de sesión")
        }
        Err(err) => Err(err.into()),
    }
}

/// Cancela un login pendiente y libera su puerto: los servidores locales solo
/// terminan al recibir una petición, así que se les manda una sin código.
pub fn cancel_login(port: u16) {
    // En otro hilo: si ya nadie escucha, Windows tarda en rechazar la conexión.
    std::thread::spawn(move || {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = stream.write_all(b"GET /login?error=cancelled HTTP/1.1\r\n\r\n");
        }
    });
}
