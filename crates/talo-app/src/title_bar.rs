//! The macOS title bar (HU #26 CA3): transparent, without a title, and over the app's content, so
//! the window buttons share the row of the app's top bar ([`crate::TOP_BAR`]).

use iced::window::settings::PlatformSpecific;

/// The content goes up to the top of the window, under a transparent title bar.
#[cfg(target_os = "macos")]
pub fn settings() -> PlatformSpecific {
    PlatformSpecific {
        title_hidden: true,
        titlebar_transparent: true,
        fullsize_content_view: true,
    }
}

#[cfg(not(target_os = "macos"))]
pub fn settings() -> PlatformSpecific {
    PlatformSpecific::default()
}

/// Where the first window button starts, and the distance between one and the next (macOS's own).
/// They end at 76 pt, before the top bar's content.
#[cfg(target_os = "macos")]
const BUTTONS_LEFT: f64 = 16.0;
#[cfg(target_os = "macos")]
const BUTTON_STEP: f64 = 23.0;

/// Centers the window buttons in the top bar. AppKit lays them out for its own 28 pt title bar and
/// does it again when the window changes size, so it runs after each change. In full screen they
/// belong to the menu bar and are left alone. Not unit-testable headless (it needs an AppKit
/// window); if a view is not found, the buttons stay where macOS puts them.
#[cfg(target_os = "macos")]
pub fn center_buttons(window: &dyn iced::window::Window) {
    use iced::window::raw_window_handle::RawWindowHandle;
    use objc2_app_kit::{NSView, NSWindowButton, NSWindowStyleMask};

    let height = f64::from(crate::TOP_BAR);
    let Ok(handle) = window.window_handle() else {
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
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    let buttons = [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ]
    .map(|kind| window.standardWindowButton(kind));
    // SAFETY: plain AppKit getters on the main thread.
    let container = buttons[0]
        .as_ref()
        .and_then(|button| unsafe { button.superview() })
        .and_then(|title_bar| unsafe { title_bar.superview() });
    let Some(container) = container else {
        return;
    };
    // The title bar's container, at the top of the window, as high as the app's bar.
    let mut frame = container.frame();
    frame.size.height = height;
    frame.origin.y = window.frame().size.height - height;
    container.setFrame(frame);
    for (index, button) in buttons.iter().enumerate() {
        let Some(button) = button else {
            continue;
        };
        let mut origin = button.frame().origin;
        origin.x = BUTTONS_LEFT + BUTTON_STEP * index as f64;
        origin.y = (height - button.frame().size.height) / 2.0;
        button.setFrameOrigin(origin);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn center_buttons(_window: &dyn iced::window::Window) {}
