//! Whether any part of the window can be seen (HU #7): minimized, hidden or wholly covered, what the
//! repositories have is not looked at and nothing moves. winit knows, but iced does not pass it on.
//! And whether what is seen may move.

use std::sync::{Mutex, PoisonError};

use iced::futures::Stream;
use iced::futures::channel::mpsc;

static TOLD: Mutex<Option<mpsc::UnboundedSender<bool>>> = Mutex::new(None);

/// Whether it can be seen, each time that changes. It can at first.
pub(crate) fn visible() -> impl Stream<Item = bool> {
    let (sender, visible) = mpsc::unbounded();
    *TOLD.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
    visible
}

#[cfg(target_os = "macos")]
fn tell(visible: bool) {
    let told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(told) = &*told {
        let _ = told.unbounded_send(visible);
    }
}

/// Listens to what macOS says of `window`, or says why it could not: it counts as visible then. Runs
/// on the main thread (iced's `window::run`). Idempotent. It needs a real window, so it is checked by
/// hand.
#[cfg(target_os = "macos")]
pub(crate) fn install(window: &dyn iced::window::Window) -> Result<(), String> {
    macos::install(window)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn install(_window: &dyn iced::window::Window) -> Result<(), String> {
    Ok(())
}

/// Whether the system asks for less motion. On the main thread.
#[cfg(target_os = "macos")]
pub(crate) fn less_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn less_motion() -> bool {
    false
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::OnceCell;

    use iced::window::raw_window_handle::RawWindowHandle;
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSView, NSWindow, NSWindowDidChangeOcclusionStateNotification, NSWindowOcclusionState,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol};

    use super::tell;

    thread_local! {
        /// The center does not keep who listens alive.
        static LISTENER: OnceCell<Retained<Listener>> = const { OnceCell::new() };
    }

    define_class!(
        // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "AgentDeckOcclusionListener"]
        struct Listener;

        impl Listener {
            #[unsafe(method(agentDeckOcclusionChanged:))]
            fn changed(&self, notification: &NSNotification) {
                let window = notification.object().and_then(|it| it.downcast::<NSWindow>().ok());
                if let Some(window) = window {
                    tell(window.occlusionState().contains(NSWindowOcclusionState::Visible));
                }
            }
        }

        // SAFETY: no more than what NSObject does.
        unsafe impl NSObjectProtocol for Listener {}
    );

    pub(super) fn install(window: &dyn iced::window::Window) -> Result<(), String> {
        let main_thread = MainThreadMarker::new().ok_or("not on the main thread")?;
        let handle = window.window_handle().map_err(|error| error.to_string())?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return Err("the window is not an AppKit one".into());
        };
        // SAFETY: an AppKit window handle's `ns_view` is a live `NSView` while the handle is
        // borrowed.
        let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        let window = view.window().ok_or("the view has no window")?;
        LISTENER.with(|listener| {
            if listener.get().is_some() {
                return;
            }
            let listener = listener.get_or_init(|| {
                let this = Listener::alloc(main_thread).set_ivars(());
                // SAFETY: NSObject's `init`.
                unsafe { msg_send![super(this), init] }
            });
            // SAFETY: the selector is `Listener`'s, takes the notification, and `listener` lives as
            // long as the thread.
            unsafe {
                NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    listener,
                    sel!(agentDeckOcclusionChanged:),
                    Some(NSWindowDidChangeOcclusionStateNotification),
                    Some(&window),
                );
            }
        });
        Ok(())
    }
}
