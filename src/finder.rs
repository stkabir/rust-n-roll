//! Archivos que se abren desde el Finder y clics en el Dock. macOS no los pasa
//! en la línea de comandos: los manda como «Apple events».

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::sync::mpsc::Sender;

use eframe::egui;
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{AnyThread, define_class, msg_send, sel};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSString,
};

use crate::tray::Command;

/// `kCoreEventClass`, y los eventos de abrir documentos y de reabrir la app.
const CORE_EVENTS: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
const REOPEN: u32 = u32::from_be_bytes(*b"rapp");
/// `keyDirectObject`: la lista de archivos del evento.
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
/// `typeFileURL`.
const FILE_URL: u32 = u32::from_be_bytes(*b"furl");

/// Lo que llegó antes de que la ventana pudiera atenderlo, y a dónde va después.
struct Inbox {
    waiting: Vec<PathBuf>,
    window: Option<(egui::Context, Sender<Command>)>,
}

static INBOX: Mutex<Inbox> = Mutex::new(Inbox { waiting: Vec::new(), window: None });

define_class!(
    // SAFETY: NSObject no pone condiciones a sus subclases, y esta no tiene `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "RustNRollAppleEvents"]
    struct Handler;

    impl Handler {
        /// La app va a terminar de abrir: AppKit ya puso sus manejadores y aún
        /// no entrega ningún evento.
        #[unsafe(method(willFinishLaunching:))]
        fn will_finish_launching(&self, _notification: &NSNotification) {
            let manager = NSAppleEventManager::sharedAppleEventManager();
            // SAFETY: los métodos existen, con la firma que pide el manejador, y el
            // objeto no se libera nunca (ver `install`).
            unsafe {
                manager.setEventHandler_andSelector_forEventClass_andEventID(
                    self,
                    sel!(openDocuments:reply:),
                    CORE_EVENTS,
                    OPEN_DOCUMENTS,
                );
                manager.setEventHandler_andSelector_forEventClass_andEventID(
                    self,
                    sel!(reopen:reply:),
                    CORE_EVENTS,
                    REOPEN,
                );
            }
        }

        #[unsafe(method(openDocuments:reply:))]
        fn open_documents(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let paths = paths(event);
            // CI busca este texto (ver `.github/workflows/beta-mac-linux.yml`).
            log::info!("El Finder pidió abrir {} archivo(s)", paths.len());
            deliver(Command::Open(paths));
        }

        /// Clic en el Dock, quizá con la ventana escondida.
        #[unsafe(method(reopen:reply:))]
        fn reopen(&self, _event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            deliver(Command::Show);
        }
    }
);

/// Llamar desde el hilo principal, antes de abrir la ventana.
pub fn install() {
    // SAFETY: `init` de NSObject, sin variables propias que preparar.
    let handler: Retained<Handler> = unsafe { msg_send![Handler::alloc(), init] };
    let name = NSString::from_str("NSApplicationWillFinishLaunchingNotification");
    // SAFETY: el método existe y recibe una notificación.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &handler,
            sel!(willFinishLaunching:),
            Some(&name),
            None,
        );
    }
    // Debe vivir tanto como la app: quien avisa no lo retiene.
    std::mem::forget(handler);
}

/// La ventana ya puede atender: recibe lo que esperaba y lo que venga.
pub fn listen(ctx: egui::Context, commands: Sender<Command>) {
    let mut inbox = INBOX.lock().unwrap_or_else(PoisonError::into_inner);
    let waiting = std::mem::take(&mut inbox.waiting);
    if !waiting.is_empty() {
        let _ = commands.send(Command::Open(waiting));
    }
    inbox.window = Some((ctx, commands));
}

fn deliver(command: Command) {
    let mut inbox = INBOX.lock().unwrap_or_else(PoisonError::into_inner);
    match (&inbox.window, command) {
        (Some((ctx, commands)), command) => {
            let _ = commands.send(command);
            ctx.request_repaint();
        }
        (None, Command::Open(paths)) => inbox.waiting.extend(paths),
        // Aún se está abriendo: la ventana va a salir de todos modos.
        (None, _) => {}
    }
}

fn paths(event: &NSAppleEventDescriptor) -> Vec<PathBuf> {
    let Some(list) = event.paramDescriptorForKeyword(DIRECT_OBJECT) else {
        return Vec::new();
    };
    // Las listas de Apple empiezan en 1.
    (1..=list.numberOfItems())
        .filter_map(|i| list.descriptorAtIndex(i)?.coerceToDescriptorType(FILE_URL)?.fileURLValue())
        .filter_map(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()))
        .collect()
}
