//! The macOS glass behind the window (HU #15 CA6), after Talo's `src-tauri/src/macos_glass.rs`:
//! a transparent window with an `NSVisualEffectView` (`UnderWindowBackground`, behind the window,
//! always active) under the app's content. The sidebar is a translucent black ([`TINT`]), so the
//! blurred desktop shows through it; the chat stays opaque `background`.
//!
//! It is off unless `Translucent window` is on in Settings (HU #26), and only for the dark palette.
//! The window is created transparent or opaque, so a change applies at the next start. With "Reducir transparencia" on (read once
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

/// Glass when the `Translucent window` preference is on (`translucent`), on macOS, in dark mode and
/// unless "Reducir transparencia" is on.
pub fn backdrop(
    translucent: bool,
    macos: bool,
    mode: Mode,
    reduce_transparency: bool,
) -> Backdrop {
    if translucent && macos && mode == Mode::Dark && !reduce_transparency {
        Backdrop::Glass
    } else {
        Backdrop::Solid
    }
}

/// The tint over the glass: the dark sidebar's black, letting 15 % of the desktop through.
pub const TINT: Color = Color::from_rgba8(0, 0, 0, 0.85);

/// The stderr line when the glass could not be put in (the app then stays solid).
pub fn failure(reason: &str) -> String {
    format!("No se pudo activar el vidrio: {reason}")
}

/// Identifier of the effect view, as Talo's `BACKING_ID`: a second install finds it and adds
/// nothing.
pub const BACKING_ID: &str = "talo.glass-backing";

/// Whether macOS asks apps to reduce transparency (Accessibility › Display).
#[cfg(target_os = "macos")]
pub fn reduce_transparency() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

#[cfg(not(target_os = "macos"))]
pub fn reduce_transparency() -> bool {
    false
}

/// Puts the `NSVisualEffectView` behind the content view of `window`, or says why it could not.
/// Runs on the main thread (iced's `window::run`). It is added to the window's frame view, below
/// the content view, so it stays under wgpu's layer; it resizes with the window. Idempotent: if a
/// view tagged [`BACKING_ID`] is already there, nothing is added. Not unit-testable headless (it
/// needs a real AppKit window); [`Message::GlassInstalled`](crate::Message::GlassInstalled)
/// carries the result, and an error makes the app solid.
#[cfg(target_os = "macos")]
pub fn install(window: &dyn iced::window::Window) -> Result<(), String> {
    use iced::window::raw_window_handle::RawWindowHandle;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSAutoresizingMaskOptions, NSUserInterfaceItemIdentification, NSView,
        NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
        NSVisualEffectView, NSWindowOrderingMode,
    };
    use objc2_foundation::NSString;

    let mtm = MainThreadMarker::new().ok_or("no corre en el hilo principal")?;
    let handle = window.window_handle().map_err(|error| error.to_string())?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return Err("la ventana no es de AppKit".into());
    };
    // SAFETY: an AppKit window handle's `ns_view` is a live `NSView` while the handle is borrowed.
    let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let content = view
        .window()
        .and_then(|window| window.contentView())
        .ok_or("la ventana no tiene vista de contenido")?;
    // SAFETY: plain AppKit getter on the main thread.
    let frame = unsafe { content.superview() }.ok_or("la ventana no tiene vista de marco")?;
    let identifier = NSString::from_str(BACKING_ID);
    if frame
        .subviews()
        .iter()
        .any(|view| view.identifier().as_deref() == Some(&*identifier))
    {
        return Ok(());
    }
    let effect = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame.bounds());
    effect.setIdentifier(Some(&identifier));
    effect.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::Active);
    effect.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    frame.addSubview_positioned_relativeTo(&effect, NSWindowOrderingMode::Below, Some(&content));
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn install(_window: &dyn iced::window::Window) -> Result<(), String> {
    Err("solo en macOS".into())
}
