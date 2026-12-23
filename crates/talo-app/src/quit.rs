//! `Quit` in the Dock and logging out (HU #28 CA7; Cmd+Q and `Quit` in the menu are in
//! [`menu`](crate::menu)). On macOS they end the process at once, without a close request to the
//! window: winit's app delegate does not implement `applicationShouldTerminate:`. This adds it, so
//! the app closes as with the window's button when it has something to ask or to finish.
//!
//! macOS takes that as a no: the logout stops there, and has to be started again. Its own way to
//! wait for the answer keeps winit from running, so nothing could be asked nor saved meanwhile.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use iced::futures::Stream;
use iced::futures::channel::mpsc;

/// Quitting now would lose something; [`requests`] is told instead.
static BUSY: AtomicBool = AtomicBool::new(false);
static ASK: Mutex<Option<mpsc::UnboundedSender<()>>> = Mutex::new(None);

/// Whether quitting has to go through the app.
pub(crate) fn set_busy(busy: bool) {
    BUSY.store(busy, Ordering::SeqCst);
}

/// An item each time the user quits while the app is busy.
pub(crate) fn requests() -> impl Stream<Item = ()> {
    let (sender, requests) = mpsc::unbounded();
    *ASK.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
    requests
}

/// Whether the process may end now; if not, the app was told.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn may_quit() -> bool {
    if BUSY.load(Ordering::SeqCst) {
        let ask = ASK.lock().unwrap_or_else(PoisonError::into_inner);
        if ask
            .as_ref()
            .is_some_and(|ask| ask.unbounded_send(()).is_ok())
        {
            return false;
        }
        // Nobody listens: better to quit than to be impossible to quit.
    }
    // The process ends without going back to `main`.
    talo_core::search_path::stop();
    true
}

/// Makes quitting ask the app first, or says why it could not. Runs on the main thread (iced's
/// `window::run`), once winit's delegate is there. Idempotent. It needs a real AppKit app, so it is
/// checked by hand.
#[cfg(target_os = "macos")]
pub(crate) fn install() -> Result<(), String> {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Imp, Sel};
    use objc2::{MainThreadMarker, class, ffi, msg_send, sel};

    /// `NSTerminateCancel` or `NSTerminateNow`.
    extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
        usize::from(may_quit())
    }

    MainThreadMarker::new().ok_or("not on the main thread")?;
    // SAFETY: plain AppKit getters on the main thread, with their declared types.
    let app: Retained<AnyObject> = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&app, delegate] };
    let delegate = delegate.ok_or("the app has no delegate")?;
    let selector = sel!(applicationShouldTerminate:);
    if delegate.class().responds_to(selector) {
        return Ok(());
    }
    // SAFETY: `should_terminate` has the signature of `applicationShouldTerminate:`, and so says
    // its type encoding: it returns an NSUInteger and takes self, _cmd and an object.
    let added = unsafe {
        let method: extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize =
            should_terminate;
        let method = std::mem::transmute::<
            extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize,
            Imp,
        >(method);
        let class = std::ptr::from_ref(delegate.class()).cast_mut();
        ffi::class_addMethod(class, selector, method, c"Q@:@".as_ptr())
    };
    if !added.as_bool() {
        return Err("the method could not be added".into());
    }
    // AppKit looks at what a delegate implements when it is set.
    // SAFETY: the same delegate, which winit keeps alive.
    unsafe {
        let _: () = msg_send![&app, setDelegate: None::<&AnyObject>];
        let _: () = msg_send![&app, setDelegate: &*delegate];
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn install() -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use iced::futures::StreamExt;

    use super::*;

    #[test]
    fn ca7_quitting_asks_only_a_busy_app_that_listens() {
        assert!(may_quit(), "idle");
        set_busy(true);
        assert!(may_quit(), "nobody listens yet");
        let mut requests = Box::pin(requests());
        assert!(!may_quit());
        let asked = iced::futures::executor::block_on(requests.next());
        assert_eq!(asked, Some(()));
        set_busy(false);
        assert!(may_quit());
        set_busy(true);
        drop(requests);
        assert!(may_quit(), "nobody listens any more");
    }
}
