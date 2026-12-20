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
use rspotify::{scopes, AuthCodePkceSpotify, ClientResult, Config, Credentials, OAuth, Token};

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
            "user-library-modify",
            "user-follow-read",
            "user-read-playback-position",
            "user-read-playback-state",
            "user-read-currently-playing",
            "user-modify-playback-state",
            "playlist-read-private",
            "playlist-read-collaborative",
            "playlist-modify-public",
            "playlist-modify-private"
        ),
        ..Default::default()
    };
    let config = Config {
        cache_path,
        token_cached: true,
        // Se renueva en `refresh_if_expired`: rspotify pierde el refresh token.
        token_refreshing: false,
        ..Default::default()
    };
    AuthCodePkceSpotify::with_config(credentials, oauth, config)
}

/// Login de la biblioteca: abre el navegador y guarda el token en el cliente.
/// Bloquea hasta que el usuario autoriza (correr en hilo aparte).
pub fn login_blocking(client: &mut AuthCodePkceSpotify) -> anyhow::Result<()> {
    let url = client.get_authorize_url(None)?;
    let code = client.get_code_from_user(&url)?;
    client.request_token(&code)?;
    client.write_token_cache()?;
    Ok(())
}

/// Carga en el cliente el token guardado. Devuelve si sirve o se puede renovar.
pub fn restore_token(client: &AuthCodePkceSpotify) -> bool {
    match client.read_token_cache(true) {
        Ok(Some(token)) => {
            let usable = !token.is_expired() || token.refresh_token.is_some();
            *client.get_token().lock().unwrap() = Some(token);
            usable
        }
        Ok(None) => false,
        Err(err) => {
            log::warn!("Cache de token de Spotify: {err}");
            false
        }
    }
}

/// Renueva el token si ya venció. Llamar antes de cada consulta.
pub fn refresh_if_expired(client: &AuthCodePkceSpotify) -> ClientResult<()> {
    let old = client.get_token().lock().unwrap().clone();
    let Some(old) = old.filter(Token::is_expired) else {
        return Ok(());
    };
    if let Some(new) = client.refetch_token()? {
        *client.get_token().lock().unwrap() = Some(keep_refresh(new, old));
        client.write_token_cache()?;
    }
    Ok(())
}

/// Spotify no siempre repite el refresh token: en ese caso sigue valiendo el
/// anterior, y sin él la sesión se perdería en una hora.
fn keep_refresh(mut new: Token, old: Token) -> Token {
    new.refresh_token = new.refresh_token.or(old.refresh_token);
    new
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_token_survives_a_renewal() {
        let token = |refresh: Option<&str>| Token {
            refresh_token: refresh.map(str::to_owned),
            ..Default::default()
        };
        let kept = keep_refresh(token(None), token(Some("a")));
        assert_eq!(kept.refresh_token.as_deref(), Some("a"));
        let rotated = keep_refresh(token(Some("b")), token(Some("a")));
        assert_eq!(rotated.refresh_token.as_deref(), Some("b"));
    }
}
