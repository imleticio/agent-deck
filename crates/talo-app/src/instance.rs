//! One process per data folder (HU #29 CA8). The first holds the folder's lock and listens on a
//! local socket in it; another one that finds the lock taken connects to the socket, which asks the
//! first to bring its window to the front, and ends.

use std::io::{self, ErrorKind};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iced::Task;
use iced::futures::channel::mpsc::{self, UnboundedReceiver};
use iced::futures::{Stream, StreamExt, stream};
use talo_core::data_dir::FolderLock;
use talo_core::errors::AppResult;

use crate::Message;

/// What the second process prints.
pub const ALREADY_RUNNING: &str = "agent-deck is already running.";

const SOCKET: &str = "app.sock";

/// How long the second process tries to reach the first, which may still be starting.
const REACH: Duration = Duration::from_secs(1);

/// This process's hold on its data folder, for as long as it lives.
#[derive(Debug)]
pub struct Instance {
    lock: Arc<FolderLock>,
    requests: Mutex<Option<UnboundedReceiver<()>>>,
}

impl Instance {
    /// Takes `directory`, creating it if needed. `None`: another process has it, and it was asked
    /// to bring its window to the front.
    pub fn claim(directory: &Path) -> AppResult<Option<Self>> {
        let Some(lock) = FolderLock::acquire(directory)? else {
            if let Err(error) = reach(directory) {
                eprintln!("Could not bring its window to the front: {error}");
            }
            return Ok(None);
        };
        // The lock is what matters: without the socket the app works, only its window stays.
        let requests = listen(directory)
            .inspect_err(|error| eprintln!("Could not listen on {SOCKET}: {error}"))
            .ok();
        Ok(Some(Self {
            lock: Arc::new(lock),
            requests: Mutex::new(requests),
        }))
    }

    pub fn lock(&self) -> &Arc<FolderLock> {
        &self.lock
    }

    /// An item each time another process asks for this one's window. Only the first call gets them.
    pub fn requests(&self) -> impl Stream<Item = ()> + Send + use<> {
        let requests = self
            .requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        stream::iter(requests).flatten()
    }
}

fn listen(directory: &Path) -> io::Result<UnboundedReceiver<()>> {
    let socket = directory.join(SOCKET);
    // Left by a process that was killed: this one has the lock, so nobody listens on it.
    match std::fs::remove_file(&socket) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = at_socket(directory, |socket| UnixListener::bind(socket))?;
    let (sender, receiver) = mpsc::unbounded();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            match connection {
                Ok(_) if sender.unbounded_send(()).is_err() => break,
                Ok(_) => {}
                // Out of file descriptors, for example: it may pass.
                Err(_) => std::thread::sleep(REACH),
            }
        }
    });
    Ok(receiver)
}

/// Runs `action` on the socket's path in `directory`. When that is longer than the system takes
/// (104 bytes on macOS), through a short link to the folder that is there only meanwhile.
fn at_socket<T>(directory: &Path, action: impl Fn(&Path) -> io::Result<T>) -> io::Result<T> {
    static LINKS: AtomicUsize = AtomicUsize::new(0);
    match action(&directory.join(SOCKET)) {
        Err(error) if error.kind() == ErrorKind::InvalidInput => {}
        result => return result,
    }
    let link = std::env::temp_dir().join(format!(
        "agent-deck-{}-{}",
        std::process::id(),
        LINKS.fetch_add(1, Ordering::Relaxed)
    ));
    std::os::unix::fs::symlink(directory.canonicalize()?, &link)?;
    let result = action(&link.join(SOCKET));
    let _ = std::fs::remove_file(&link);
    result
}

/// Connects to the process that has `directory`; the connection is the whole request.
fn reach(directory: &Path) -> io::Result<()> {
    let limit = Instant::now() + REACH;
    loop {
        match at_socket(directory, |socket| UnixStream::connect(socket)) {
            Ok(_) => return Ok(()),
            Err(error)
                if Instant::now() < limit
                    && matches!(
                        error.kind(),
                        ErrorKind::NotFound | ErrorKind::ConnectionRefused
                    ) =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Brings `window` to the front, also when it is minimized or its app is hidden.
pub fn bring_to_front(window: iced::window::Id) -> Task<Message> {
    #[cfg(target_os = "macos")]
    return iced::window::run(window, raise).discard();
    #[cfg(not(target_os = "macos"))]
    return Task::batch([
        iced::window::minimize(window, false),
        iced::window::gain_focus(window),
    ]);
}

/// iced's `gain_focus` does nothing while the window is minimized or on its way back, so this asks
/// AppKit. Not unit-testable headless (it needs an AppKit window).
#[cfg(target_os = "macos")]
fn raise(window: &dyn iced::window::Window) {
    use iced::window::raw_window_handle::RawWindowHandle;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSView};

    let (Some(main_thread), Ok(handle)) = (MainThreadMarker::new(), window.window_handle()) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: an AppKit window handle's `ns_view` is a live `NSView` while the handle is borrowed,
    // and iced runs this on the main thread.
    let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let Some(window) = view.window() else {
        return;
    };
    let app = NSApplication::sharedApplication(main_thread);
    app.unhide(None);
    if window.isMiniaturized() {
        window.deminiaturize(None);
    }
    // As winit does: `activate` alone only asks, and the app in front has not yielded to this one.
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    window.makeKeyAndOrderFront(None);
}
