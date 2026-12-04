//! SMTC de Windows: controles multimedia del sistema.
//!
//! Publica pista/portada/estado/timeline en el mini-player de Windows y
//! recibe los botones del overlay y las teclas de medios. Se inicializa
//! desde el hilo principal (el mismo que bombea mensajes de winit), sobre
//! el HWND de la ventana vía el interop `GetForWindow`.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use windows::core::HSTRING;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
    SystemMediaTransportControlsButton,
    SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::{
    DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;

#[derive(Clone, Copy, Debug)]
pub enum SmtcCommand {
    Play,
    Pause,
    Next,
    Previous,
    /// Reproducir o pausar, según el estado.
    Toggle,
}

pub struct Smtc {
    controls: SystemMediaTransportControls,
}

impl Smtc {
    /// Se engancha a la ventana; devuelve el receptor de comandos.
    pub fn for_window(hwnd: isize) -> anyhow::Result<(Self, Receiver<SmtcCommand>)> {
        // Apartment STA en el hilo principal (winit ya pudo inicializarlo).
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }

        let interop: ISystemMediaTransportControlsInterop = windows::core::factory::<
            SystemMediaTransportControls,
            ISystemMediaTransportControlsInterop,
        >()?;
        let controls = unsafe {
            interop.GetForWindow::<SystemMediaTransportControls>(HWND(
                hwnd as *mut core::ffi::c_void,
            ))?
        };

        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        controls.SetIsStopEnabled(false)?;

        let (tx, rx): (Sender<SmtcCommand>, Receiver<SmtcCommand>) = channel();
        let handler_tx = tx.clone();
        let handler: TypedEventHandler<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        > = TypedEventHandler::new(
            move |_sender: windows::core::Ref<SystemMediaTransportControls>,
                  args: windows::core::Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
                let args = args.ok()?;
                let button = args.Button()?;
                let command = match button {
                    SystemMediaTransportControlsButton::Play => Some(SmtcCommand::Play),
                    SystemMediaTransportControlsButton::Pause => Some(SmtcCommand::Pause),
                    SystemMediaTransportControlsButton::Next => Some(SmtcCommand::Next),
                    SystemMediaTransportControlsButton::Previous => {
                        Some(SmtcCommand::Previous)
                    }
                    _ => None,
                };
                if let Some(command) = command {
                    let _ = handler_tx.send(command);
                }
                Ok(())
            },
        );
        controls.ButtonPressed(&handler)?;

        Ok((Self { controls }, rx))
    }

    /// Pista activa: metadatos, portada y duración.
    pub fn update_track(
        &self,
        title: &str,
        artist: &str,
        album: &str,
        art: Option<&[u8]>,
        duration: Option<Duration>,
    ) {
        let _ = self.controls.SetPlaybackStatus(MediaPlaybackStatus::Stopped);
        if let Ok(display) = self.controls.DisplayUpdater() {
            let _ = display.SetType(MediaPlaybackType::Music);
            if let Ok(music) = display.MusicProperties() {
                let _ = music.SetTitle(&HSTRING::from(title));
                let _ = music.SetArtist(&HSTRING::from(artist));
                let _ = music.SetAlbumTitle(&HSTRING::from(album));
            }
            if let Some(bytes) = art {
                if let Ok(reference) = thumb_reference(bytes) {
                    let _ = display.SetThumbnail(&reference);
                }
            }
            let _ = display.Update();
        }
        if let Some(duration) = duration {
            self.update_status(false, duration, Duration::ZERO);
        }
    }

    /// Estado y timeline (posición en vivo).
    pub fn update_status(&self, playing: bool, duration: Duration, position: Duration) {
        let _ = self.controls.SetPlaybackStatus(if playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        });
        if duration.is_zero() {
            return;
        }
        let hundred_ns = |d: Duration| TimeSpan {
            Duration: (d.as_micros() * 10) as i64, // unidades de 100 ns
        };
        let Ok(timeline) = SystemMediaTransportControlsTimelineProperties::new() else {
            return;
        };
        let _ = timeline.SetStartTime(TimeSpan { Duration: 0 });
        let _ = timeline.SetMinSeekTime(TimeSpan { Duration: 0 });
        let _ = timeline.SetEndTime(hundred_ns(duration));
        let _ = timeline.SetMaxSeekTime(hundred_ns(duration));
        let _ = timeline.SetPosition(hundred_ns(position.min(duration)));
        let _ = self.controls.UpdateTimelineProperties(&timeline);
    }

    /// Sin pista: estado detenido y limpiar metadatos.
    pub fn clear(&self) {
        let _ = self.controls.SetPlaybackStatus(MediaPlaybackStatus::Stopped);
        if let Ok(display) = self.controls.DisplayUpdater() {
            let _ = display.ClearAll();
            let _ = display.Update();
        }
    }
}

/// Bytes → RandomAccessStreamReference: memoria + DataWriter. El `StoreAsync`
/// de WinRT se bloquea vía `IntoFuture` + pollster.
fn thumb_reference(bytes: &[u8]) -> windows::core::Result<RandomAccessStreamReference> {
    use std::future::IntoFuture;
    let stream = InMemoryRandomAccessStream::new()?;
    let output = stream.GetOutputStreamAt(0)?;
    let writer = DataWriter::CreateDataWriter(&output)?;
    let _ = writer.WriteBytes(bytes);
    let _ = pollster::block_on(writer.StoreAsync()?.into_future()).ok();
    stream.Seek(0)?;
    RandomAccessStreamReference::CreateFromStream(&stream)
}
