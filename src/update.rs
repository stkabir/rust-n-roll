//! Actualizador: busca el último release en GitHub y cambia el `.exe`.
//!
//! El nuevo se baja junto al actual y se intercambian por nombre: Windows deja
//! renombrar un ejecutable en uso, no sobrescribirlo. El viejo queda como
//! `.exe.old` y se borra en el siguiente arranque.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::{bail, Context};

const LATEST_API: &str = "https://api.github.com/repos/stkabir/rust-n-roll/releases/latest";
/// La app solo se reemplaza a sí misma en Windows. En Mac y Linux cada quien
/// baja el instalador nuevo de [`RELEASES_URL`].
pub const SELF_UPDATES: bool = cfg!(windows);
/// Página para bajar una versión a mano. Las de Mac y Linux son de prueba, y
/// GitHub no las muestra como la última.
pub const RELEASES_URL: &str = if SELF_UPDATES {
    "https://github.com/stkabir/rust-n-roll/releases/latest"
} else {
    "https://github.com/stkabir/rust-n-roll/releases"
};
/// Nombre del ejecutable adjunto a cada release.
const ASSET: &str = "rust-n-roll.exe";
/// Suma SHA-256 publicada junto al `.exe`, si GitHub no trae `digest`.
const SUM_ASSET: &str = "rust-n-roll.exe.sha256";
/// Tope de la descarga, con margen sobre el tamaño del `.exe`.
const MAX_BYTES: u64 = 200 * 1024 * 1024;

/// Al cerrar la ventana, abrir la versión nueva.
pub static RESTART: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    Downloading(String),
    /// Instalada; se usa al reiniciar.
    Ready(String),
    Failed(String),
}

#[derive(Debug)]
pub enum Event {
    UpToDate,
    Downloading(String),
    Ready(String),
    Failed(String),
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    /// `sha256:<hex>`, que GitHub calcula al subir el archivo.
    #[serde(default)]
    digest: Option<String>,
}

/// Busca e instala en un hilo aparte.
pub fn spawn_check(tx: Sender<Event>) {
    let _ = std::thread::Builder::new().name("rnr-update".into()).spawn(move || {
        if let Err(err) = run(&tx) {
            let _ = tx.send(Event::Failed(format!("{err:#}")));
        }
    });
}

fn run(tx: &Sender<Event>) -> anyhow::Result<()> {
    let release: Release = ureq::get(LATEST_API)
        .header("User-Agent", "rust-n-roll")
        .header("Accept", "application/vnd.github+json")
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .call()
        .context("no se pudo consultar GitHub")?
        .body_mut()
        .read_json()?;

    let current = parse_version(env!("CARGO_PKG_VERSION")).context("versión propia")?;
    let latest = parse_version(&release.tag_name)
        .with_context(|| format!("versión rara en GitHub: {}", release.tag_name))?;
    if latest <= current {
        let _ = tx.send(Event::UpToDate);
        return Ok(());
    }
    let tag = release.tag_name;
    let find = |name: &str| release.assets.iter().find(|a| a.name.eq_ignore_ascii_case(name));
    let Some(asset) = find(ASSET) else {
        bail!("la versión {tag} todavía no trae {ASSET}");
    };
    // En desarrollo se reemplazaría el binario de `target`.
    if cfg!(debug_assertions) {
        bail!("hay una versión {tag}, pero en desarrollo no se instala");
    }

    // Sin suma conocida no se instala: no habría cómo saber si el archivo es
    // el que se publicó.
    let expected = match asset.digest.as_deref().and_then(parse_digest) {
        Some(sum) => sum,
        None => {
            let Some(sum_asset) = find(SUM_ASSET) else {
                bail!("la versión {tag} no trae suma SHA-256 para verificarla");
            };
            let text = download(&sum_asset.browser_download_url, 60, 4096)?;
            parse_sum_file(&String::from_utf8_lossy(&text))
                .with_context(|| format!("{SUM_ASSET} no trae una suma válida"))?
        }
    };

    let _ = tx.send(Event::Downloading(tag.clone()));
    let bytes = download(&asset.browser_download_url, 600, MAX_BYTES)?;
    if bytes.len() as u64 != asset.size {
        bail!("la descarga quedó incompleta");
    }
    if sha256_hex(&bytes) != expected {
        bail!("la descarga no coincide con la suma SHA-256 publicada");
    }
    install(&bytes)?;
    let _ = tx.send(Event::Ready(tag));
    Ok(())
}

fn download(url: &str, timeout_secs: u64, limit: u64) -> anyhow::Result<Vec<u8>> {
    Ok(ureq::get(url)
        .header("User-Agent", "rust-n-roll")
        .config()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .build()
        .call()
        .context("no se pudo descargar")?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// El campo `digest` de GitHub: `sha256:<hex>`.
fn parse_digest(digest: &str) -> Option<String> {
    let hex = digest.trim().strip_prefix("sha256:")?;
    is_sha256_hex(hex).then(|| hex.to_ascii_lowercase())
}

/// Formato de `sha256sum`: `<hex>  rust-n-roll.exe`, o solo `<hex>`.
fn parse_sum_file(text: &str) -> Option<String> {
    let hex = text.split_whitespace().next()?;
    is_sha256_hex(hex).then(|| hex.to_ascii_lowercase())
}

/// `v1.2.3` o `1.2.3`.
fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim().trim_start_matches(['v', 'V']).split('.').map(|n| n.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn paths() -> anyhow::Result<(PathBuf, PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?;
    Ok((exe.with_extension("exe.new"), exe.with_extension("exe.old"), exe))
}

fn install(bytes: &[u8]) -> anyhow::Result<()> {
    let (new, old, exe) = paths()?;
    fs::write(&new, bytes).with_context(|| format!("no se pudo escribir en {}", new.display()))?;
    let _ = fs::remove_file(&old);
    if let Err(err) = fs::rename(&exe, &old) {
        let _ = fs::remove_file(&new);
        return Err(err).context("no se pudo apartar la versión actual");
    }
    if let Err(err) = fs::rename(&new, &exe) {
        let _ = fs::rename(&old, &exe);
        return Err(err).context("no se pudo poner la versión nueva");
    }
    Ok(())
}

/// Borra lo que dejó la actualización anterior.
pub fn cleanup() {
    if SELF_UPDATES
        && let Ok((new, old, _)) = paths()
    {
        let _ = fs::remove_file(old);
        let _ = fs::remove_file(new);
    }
}

/// Abre la versión instalada. Se llama ya cerrada la ventana.
pub fn relaunch() {
    if RESTART.load(Ordering::Relaxed)
        && let Ok(exe) = std::env::current_exe()
        && let Err(err) = std::process::Command::new(&exe).spawn()
    {
        log::error!("No se pudo abrir la versión nueva: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(parse_version("v0.9.3"), Some((0, 9, 3)));
        assert_eq!(parse_version("0.10.0"), Some((0, 10, 0)));
        assert!(parse_version("v0.10.0") > parse_version("v0.9.3"));
        assert_eq!(parse_version("v1.0"), None);
        assert_eq!(parse_version("v1.0.0-beta"), None);
    }

    #[test]
    fn sums_parse_and_match() {
        let hex = sha256_hex(b"abc");
        assert_eq!(hex, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(parse_digest(&format!("sha256:{}", hex.to_uppercase())), Some(hex.clone()));
        assert_eq!(parse_digest("sha512:abc"), None);
        assert_eq!(parse_sum_file(&format!("{hex}  rust-n-roll.exe
")), Some(hex.clone()));
        assert_eq!(parse_sum_file("no-hex"), None);
    }
}
