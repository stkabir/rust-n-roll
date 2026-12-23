# Rust'n'Roll

Reproductor de música para Windows, con las visualizaciones de
[Veeet](https://github.com/stkabir/veeet). Reproduce tu biblioteca local y
Spotify en una misma cola.

## Funciones

- **Biblioteca local:** índice en SQLite, escaneo incremental y vigilancia de
  carpetas. Vistas por álbum, artista y carpeta.
- **Formatos:** mp3, flac, ogg, m4a y wav.
- **Reproducción:** transición sin hueco, crossfade y ecualizador de 10 bandas.
- **Spotify:** dispositivo Connect integrado (librespot), con caché, calidad
  configurable y modo sin conexión.
- **Letras:** sincronizadas desde LRCLIB, con vista de karaoke.
- **Etiquetas:** editor de etiquetas y portadas; busca datos en iTunes, Deezer y
  MusicBrainz.
- **Apariencia:** temas propios, modo claro/oscuro y escenas de Veeet de fondo.
- **Integración con Windows:** teclas multimedia (SMTC), bandeja del sistema,
  atajos globales, inicio con Windows y actualización automática verificada
  con SHA-256.
- **Una sola ventana:** abrir archivos desde el Explorador los manda a la
  ventana que ya está abierta.

Pulsa **F1** (o **?**) dentro de la app para ver los atajos de teclado.

## Compilar

Necesitas Rust estable (edición 2024) en Windows.

El proyecto depende de dos fuentes que no vienen de crates.io:

| Dependencia | Dónde | Por qué |
| --- | --- | --- |
| `veeet` | `../music-player` (repo hermano) | Análisis de audio, render y escenas del visor |
| `librespot-connect` | `vendor/librespot-connect` | Copia con arreglos para el control desde el celular (busca "rust-n-roll" en el código) |

Clona Veeet junto a este repo:

```sh
git clone https://github.com/stkabir/veeet music-player
git clone https://github.com/stkabir/rust-n-roll
cd rust-n-roll
cargo run            # desarrollo
cargo build --release
```

Una compilación de desarrollo no choca con la versión instalada: usa su propio
candado de instancia (`instance-dev.txt`) y no se actualiza sola.

## Pruebas

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

Las pruebas que usan la red o una cuenta de Spotify están marcadas con
`#[ignore]`. Para correrlas: `cargo test -- --ignored`.

## Datos

Todo vive en `%APPDATA%\rust-n-roll\`:

- `config.toml`: ajustes. Si se daña, se guarda una copia en `config.bak.toml`.
- `library.db`: índice de la biblioteca.
- `session.m3u8` y `recents.m3u8`: la última cola y lo último que sonó.
- `crash.log`: el detalle de cualquier cierre inesperado.

## Publicar una versión

1. Haz commit y push a `main` de tus cambios.
2. Cambia `version` en `Cargo.toml`, el único lugar donde se escribe.
3. Publica con las novedades:

```sh
pnpm release "Qué cambió en esta versión"
```

El comando actualiza `Cargo.lock`, compila, sube el commit de la versión, crea el release `vX.Y.Z` en GitHub y adjunta
`rust-n-roll.exe`. Necesita Node, pnpm y GitHub CLI con sesión (`gh auth login`).

GitHub calcula la suma SHA-256 de cada archivo adjunto, y el actualizador se
niega a instalar un `.exe` que no coincida. Si algún día el release no trae esa
suma, adjunta también `rust-n-roll.exe.sha256`, en el formato de `sha256sum`.

## Licencia

GPL-3.0-or-later.
