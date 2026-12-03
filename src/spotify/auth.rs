//! Login de Spotify con OAuth PKCE y redirect local.
//!
//! El usuario registra una app gratis en el Developer Dashboard (requiere
//! Premium en su cuenta) y pega su Client ID; el redirect va a
//! `http://127.0.0.1:8989/login`, que rspotify atiende con su propio
//! servidor local. Los tokens quedan en `%APPDATA%\rust-n-roll\token.json`.

use std::path::PathBuf;

use rspotify::prelude::*;
use rspotify::{scopes, AuthCodePkceSpotify, Config, Credentials, OAuth};

pub const REDIRECT_URI: &str = "http://127.0.0.1:8989/login";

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

/// Abre el navegador, escucha el redirect local y devuelve el access token
/// para librespot. Bloquea hasta que el usuario autoriza (correr en hilo
/// aparte).
pub fn login_blocking(client: &mut AuthCodePkceSpotify) -> anyhow::Result<String> {
    log::info!("Spotify: abriendo autorización en el navegador");
    let url = client.get_authorize_url(None)?;
    client.prompt_for_token(&url)?;
    log::info!("Spotify: código recibido, canjeando token");
    let token = client
        .read_token_cache(true)?
        .ok_or_else(|| anyhow::anyhow!("Spotify no devolvió token"))?;
    log::info!("Spotify: token listo (cacheado en token.json)");
    Ok(token.access_token)
}
