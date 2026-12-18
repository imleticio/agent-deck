//! The macOS glass behind the window (HU #15 CA6), after Talo's `src-tauri/src/macos_glass.rs`:
//! a transparent window with an `NSVisualEffectView` (`UnderWindowBackground`, behind the window,
//! always active) under the app's content. The sidebar and the margins around the central card
//! are tinted like Talo's `html.window-glass.dark .talo-shell` (`rgb(13 15 20 / 0.85)`), so the
//! blurred desktop shows through them; the card stays opaque `background`.
//!
//! As in Talo, the glass is only for the dark palette. With "Reducir transparencia" on (read once
//! at launch from `NSWorkspace`) or off macOS, the window is the solid `sidebar` color.
//!
//! Talo's effect view is nearly invisible (alpha 0.01) and its blur comes from the private
//! WindowServer call `CGSSetWindowBackgroundBlurRadius`; here the effect view itself blurs, with
//! public AppKit only.

use iced::Color;

use crate::theme::Mode;

/// What is behind the app's content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backdrop {
    /// A transparent window over an `NSVisualEffectView`.
    Glass,
    /// An opaque window: the sidebar is the solid `sidebar` color.
    #[default]
    Solid,
}

/// Glass on macOS, in dark mode, unless "Reducir transparencia" is on.
pub fn backdrop(macos: bool, mode: Mode, reduce_transparency: bool) -> Backdrop {
    if macos && mode == Mode::Dark && !reduce_transparency {
        Backdrop::Glass
    } else {
        Backdrop::Solid
    }
}

/// Talo's glass tint of the window (`rgb(13 15 20 / var(--window-glass-opacity, 0.85))`).
pub const TINT: Color = Color::from_rgba8(13, 15, 20, 0.85);

/// Whether macOS asks apps to reduce transparency (Accessibility › Display).
#[cfg(target_os = "macos")]
pub fn reduce_transparency() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

#[cfg(not(target_os = "macos"))]
pub fn reduce_transparency() -> bool {
    false
}

/// Puts the `NSVisualEffectView` behind the content view of `window`. Runs on the main thread
/// (iced's `window::run`). It is added to the window's frame view, below the content view, so
/// it stays under wgpu's layer; it resizes with the window.
#[cfg(target_os = "macos")]
pub fn install(window: &dyn iced::window::Window) {
    use iced::window::raw_window_handle::RawWindowHandle;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSAutoresizingMaskOptions, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
        NSVisualEffectState, NSVisualEffectView, NSWindowOrderingMode,
    };

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: an AppKit window handle's `ns_view` is a live `NSView` while the handle is borrowed.
    let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let Some(content) = view.window().and_then(|window| window.contentView()) else {
        return;
    };
    // SAFETY: plain AppKit getter on the main thread.
    let Some(frame) = (unsafe { content.superview() }) else {
        return;
    };
    let effect = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame.bounds());
    effect.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::Active);
    effect.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    frame.addSubview_positioned_relativeTo(&effect, NSWindowOrderingMode::Below, Some(&content));
}

#[cfg(not(target_os = "macos"))]
pub fn install(_window: &dyn iced::window::Window) {}
