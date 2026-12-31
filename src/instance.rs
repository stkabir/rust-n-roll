//! Una sola ventana abierta. Abrir otra vez la app (o un archivo con ella
//! desde el Explorador) le pasa los archivos a la que ya está abierta.
//!
//! La primera instancia toma un candado (un mutex con nombre en Windows, un
//! archivo en Mac y Linux) y escucha en `127.0.0.1`, en un puerto que elige el
//! sistema. Lo anota, con una clave al azar, en `instance.txt`. Las siguientes
//! ven el candado tomado, leen el archivo, mandan la clave y las rutas, y se
//! cierran.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::config::{write_file, Config};
use crate::tray::Command;

/// Cuánto espera una segunda instancia a que la primera termine de abrir.
const FORWARD_WAIT: Duration = Duration::from_secs(5);
/// Tope por conexión, para que un cliente colgado no detenga a los demás.
const IO_TIMEOUT: Duration = Duration::from_secs(2);

/// Lo que se pidió en la línea de comandos.
pub struct Args {
    /// Archivos a abrir, ya con ruta completa.
    pub files: Vec<PathBuf>,
    /// Abierta por Windows al iniciar sesión: sin ventana.
    pub tray: bool,
}

impl Args {
    pub fn parse() -> Self {
        let cwd = std::env::current_dir().unwrap_or_default();
        let mut args = Self { files: Vec::new(), tray: false };
        for arg in std::env::args_os().skip(1) {
            if arg == "--tray" {
                args.tray = true;
            } else if !arg.to_string_lossy().starts_with("--") {
                args.files.push(absolute(&cwd, Path::new(&arg)));
            }
        }
        args
    }
}

fn absolute(cwd: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() { path.to_path_buf() } else { cwd.join(path) }
}

/// La instancia que se queda abierta, lista para recibir a las demás.
pub struct Primary {
    listener: Option<(TcpListener, String)>,
}

pub enum Claim {
    /// Esta es la primera: sigue abriendo.
    Primary(Primary),
    /// Ya había una y recibió lo pedido: esta se cierra.
    Forwarded,
}

/// Decide si esta instancia sigue o le pasa todo a la que ya está abierta.
pub fn claim(args: &Args) -> Claim {
    let Some(lock) = InstanceLock::open() else {
        return Claim::Primary(Primary { listener: listen() });
    };
    // La otra puede estar arrancando, o cerrándose tras una actualización:
    // reintentar un rato.
    let until = Instant::now() + FORWARD_WAIT;
    loop {
        if lock.try_take() {
            return Claim::Primary(Primary { listener: listen() });
        }
        match forward(args) {
            Ok(()) => return Claim::Forwarded,
            Err(err) if Instant::now() >= until => {
                // Mejor dos ventanas que ninguna.
                log::warn!("No se pudo hablar con la instancia abierta: {err:#}");
                return Claim::Primary(Primary { listener: None });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(150)),
        }
    }
}

impl Primary {
    /// Atiende a las siguientes instancias en un hilo aparte. Sus pedidos llegan
    /// a `commands` y despiertan la ventana.
    pub fn serve(self, ctx: egui::Context, commands: Sender<Command>) {
        let Some((listener, key)) = self.listener else {
            return;
        };
        let spawned = std::thread::Builder::new().name("rnr-instance".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let (command, stream) = match receive(stream, &key) {
                    Ok(received) => received,
                    Err(err) => {
                        log::warn!("Pedido de otra instancia rechazado: {err:#}");
                        continue;
                    }
                };
                // La ventana ya cerró (p. ej. reiniciando tras actualizar): sin
                // respuesta, la otra instancia se queda y abre la suya.
                if commands.send(command).is_err() {
                    break;
                }
                ctx.request_repaint();
                let _ = (&stream).write_all(b"ok\n");
            }
        });
        if let Err(err) = spawned {
            log::warn!("No se pudo atender a otras instancias: {err}");
        }
    }
}

/// Mutex con nombre que tiene la instancia abierta. Lo toma el hilo principal
/// y no lo suelta: Windows lo libera cuando el proceso termina.
#[cfg(windows)]
struct InstanceLock(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl InstanceLock {
    /// `None` si no se pudo crear: entonces esta instancia sigue sola.
    fn open() -> Option<Self> {
        use windows::Win32::System::Threading::CreateMutexW;
        use windows::core::w;
        // SAFETY: crea o abre un mutex con nombre. El handle no se cierra: debe
        // vivir tanto como el proceso.
        // Una compilación de desarrollo no se mezcla con la versión instalada.
        let name = if cfg!(debug_assertions) {
            w!("Local\\rust-n-roll-instance-dev")
        } else {
            w!("Local\\rust-n-roll-instance")
        };
        match unsafe { CreateMutexW(None, false, name) } {
            Ok(handle) => Some(Self(handle)),
            Err(err) => {
                log::warn!("No se pudo crear el mutex de instancia: {err}");
                None
            }
        }
    }

    /// Lo toma si nadie lo tiene, o si su dueño terminó sin soltarlo.
    fn try_take(&self) -> bool {
        use windows::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::WaitForSingleObject;
        // SAFETY: el handle es válido; esperar 0 ms no bloquea.
        let result = unsafe { WaitForSingleObject(self.0, 0) };
        result == WAIT_OBJECT_0 || result == WAIT_ABANDONED
    }
}

/// Archivo bloqueado por la instancia abierta. No se cierra: el sistema suelta
/// el candado cuando el proceso termina, aunque sea de golpe.
#[cfg(not(windows))]
struct InstanceLock(&'static std::fs::File);

#[cfg(not(windows))]
impl InstanceLock {
    /// `None` si no se pudo crear: entonces esta instancia sigue sola.
    fn open() -> Option<Self> {
        use std::os::unix::fs::PermissionsExt;
        let path = instance_file().with_extension("lock");
        std::fs::create_dir_all(Config::dir())
            // Ahí quedan la clave de `instance.txt` y la sesión de Spotify.
            .and_then(|()| {
                std::fs::set_permissions(Config::dir(), std::fs::Permissions::from_mode(0o700))
            })
            .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&path))
            .map(|file| Self(Box::leak(Box::new(file))))
            .inspect_err(|err| log::warn!("No se pudo abrir {}: {err}", path.display()))
            .ok()
    }

    /// Lo toma si nadie lo tiene.
    fn try_take(&self) -> bool {
        self.0.try_lock().is_ok()
    }
}

fn instance_file() -> PathBuf {
    let name = if cfg!(debug_assertions) { "instance-dev.txt" } else { "instance.txt" };
    Config::dir().join(name)
}

fn listen() -> Option<(TcpListener, String)> {
    let result = (|| -> anyhow::Result<(TcpListener, String)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let key = uuid::Uuid::new_v4().simple().to_string();
        std::fs::create_dir_all(Config::dir())?;
        write_file(&instance_file(), format!("{port} {key}").as_bytes())?;
        Ok((listener, key))
    })();
    result.map_err(|err| log::warn!("No se pudo escuchar a otras instancias: {err:#}")).ok()
}

/// Lo que manda una segunda instancia: la clave, las rutas y una línea vacía.
fn forward(args: &Args) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(instance_file())?;
    let (port, key) = text.trim().split_once(' ').ok_or_else(|| anyhow::anyhow!("instance.txt raro"))?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse::<u16>()?));
    let mut stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let mut message = format!("{key}\n");
    if args.tray {
        message.push_str("--tray\n");
    }
    for file in &args.files {
        message.push_str(&file.to_string_lossy());
        message.push('\n');
    }
    message.push('\n');
    stream.write_all(message.as_bytes())?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    anyhow::ensure!(answer.trim() == "ok", "respuesta inesperada");
    Ok(())
}

/// Lee un pedido. La respuesta la manda quien lo atienda, ya entregado.
fn receive(stream: TcpStream, key: &str) -> anyhow::Result<(Command, TcpStream)> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        lines.push(line.to_owned());
        anyhow::ensure!(lines.len() <= 10_000, "demasiadas rutas");
    }
    let mut lines = lines.into_iter();
    anyhow::ensure!(lines.next().as_deref() == Some(key), "clave equivocada");
    let lines: Vec<String> = lines.collect();
    let tray = lines.iter().any(|line| line == "--tray");
    let files: Vec<PathBuf> = lines.into_iter().filter(|line| line != "--tray").map(PathBuf::from).collect();
    let command = if !files.is_empty() {
        Command::Open(files)
    } else if tray {
        // Otra vez al iniciar sesión: la ventana sigue como estaba.
        Command::Nothing
    } else {
        Command::Show
    };
    Ok((command, stream))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_become_absolute() {
        let (cwd, relative, other) = if cfg!(windows) {
            ("C:\\Musica", "C:\\Musica\\a.mp3", "D:\\b.flac")
        } else {
            ("/musica", "/musica/a.mp3", "/otra/b.flac")
        };
        let cwd = Path::new(cwd);
        assert_eq!(absolute(cwd, Path::new("a.mp3")), PathBuf::from(relative));
        assert_eq!(absolute(cwd, Path::new(other)), PathBuf::from(other));
    }

    #[test]
    fn a_second_instance_hands_over_its_files() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let (command, stream) = receive(stream, "clave").unwrap();
            (&stream).write_all(b"ok\n").unwrap();
            command
        });
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.write_all(b"clave\nC:\\a.mp3\nC:\\b.mp3\n\n").unwrap();
        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer).unwrap();
        assert_eq!(answer, "ok\n");
        let paths = vec![PathBuf::from("C:\\a.mp3"), PathBuf::from("C:\\b.mp3")];
        assert_eq!(server.join().unwrap(), Command::Open(paths));
    }

    #[test]
    fn a_wrong_key_is_rejected() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            receive(stream, "clave").is_err()
        });
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.write_all(b"otra\n\n").unwrap();
        assert!(server.join().unwrap());
    }
}
