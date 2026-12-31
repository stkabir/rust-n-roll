//! Controles multimedia del sistema: teclas de medios y el panel donde se ve lo
//! que suena. SMTC en Windows, el centro de control en Mac y MPRIS en Linux.

#[cfg(not(windows))]
mod other;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
pub use self::other::Smtc;
#[cfg(windows)]
pub use self::windows::Smtc;

#[derive(Clone, Copy, Debug)]
pub enum SmtcCommand {
    Play,
    Pause,
    Next,
    Previous,
    /// Reproducir o pausar, según el estado.
    Toggle,
}
