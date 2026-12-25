//! iced keyboard events → libghostty-vt key events (S3).
//!
//! This only translates types, the way Ghostty's macOS app fills a key
//! event: physical key, modifiers, the produced text (never C0 controls)
//! and the unshifted codepoint. The bytes come from libghostty-vt's key
//! encoder ([`crate::term::Term::encode_key`]).

use ghostty_vt::key::{Action, Event as GhosttyKey, Key as G, Mods};
use iced::keyboard::key::{Code, Physical};
use iced::keyboard::{Event, Key, Modifiers};

/// Plain Cmd+C and Cmd+V, and the ones of the window. Cmd and not iced's `COMMAND`, which is Ctrl outside macOS: Ctrl+C
/// belongs to the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    Copy,
    Paste,
    /// Cmd+D, Cmd+N and Cmd+W: the app decides what they do, and the program does not get them.
    App,
}

/// The shortcut `event` presses (also on key repeat).
pub fn shortcut(event: &Event) -> Option<Shortcut> {
    let Event::KeyPressed { key, physical_key, modifiers, .. } = event else {
        return None;
    };
    if *modifiers != Modifiers::LOGO {
        return None;
    }
    match key.to_latin(*physical_key)? {
        'c' => Some(Shortcut::Copy),
        'v' => Some(Shortcut::Paste),
        'd' | 'n' | 'w' => Some(Shortcut::App),
        _ => None,
    }
}

/// A key press that is not just a modifier (some programs are told about those too).
pub fn is_typing(event: &Event) -> bool {
    use iced::keyboard::key::Named::{Alt, AltGraph, CapsLock, Control, Fn, Hyper, Meta, Shift, Super};
    match event {
        Event::KeyPressed { key: Key::Named(name), .. } => {
            !matches!(name, Alt | AltGraph | CapsLock | Control | Fn | Hyper | Meta | Shift | Super)
        }
        Event::KeyPressed { .. } => true,
        _ => false,
    }
}

/// Fills `out` from an iced key event. Returns `false` for events that are
/// not key presses or releases.
pub fn to_ghostty(event: &Event, out: &mut GhosttyKey) -> bool {
    let (action, key, physical, modifiers, text) = match event {
        Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            text,
            repeat,
            ..
        } => {
            let action = if *repeat { Action::Repeat } else { Action::Press };
            (action, key, physical_key, modifiers, text.as_deref())
        }
        Event::KeyReleased {
            key,
            physical_key,
            modifiers,
            ..
        } => (Action::Release, key, physical_key, modifiers, None),
        Event::ModifiersChanged(_) => return false,
    };

    // The encoder derives control sequences from key + mods; it must not get
    // C0 controls (Ctrl+C's "\u{3}", Enter's "\r") as text.
    let text = text.filter(|t| !t.chars().any(char::is_control));
    let mods = self::mods(*modifiers);
    // Shift produced the text ("A"), like Ghostty's macOS app reports it.
    let consumed = if text.is_some() && modifiers.shift() {
        Mods::SHIFT
    } else {
        Mods::empty()
    };

    out.set_action(action)
        .set_key(match physical {
            Physical::Code(code) => self::key(*code),
            Physical::Unidentified(_) => G::Unidentified,
        })
        .set_mods(mods)
        .set_consumed_mods(consumed)
        .set_utf8(text);
    // `key` is the key without modifiers ("b" for Option+B).
    let unshifted = match key {
        Key::Character(c) => c.chars().next(),
        _ => None,
    };
    out.set_unshifted_codepoint(unshifted.unwrap_or('\0'));
    true
}

pub(crate) fn mods(m: Modifiers) -> Mods {
    let mut out = Mods::empty();
    out.set(Mods::SHIFT, m.shift());
    out.set(Mods::CTRL, m.control());
    out.set(Mods::ALT, m.alt());
    out.set(Mods::SUPER, m.logo());
    out
}

/// iced (W3C) key codes → Ghostty's, which follow the same W3C names.
fn key(code: Code) -> G {
    use Code as C;
    match code {
        C::Backquote => G::Backquote,
        C::Backslash => G::Backslash,
        C::BracketLeft => G::BracketLeft,
        C::BracketRight => G::BracketRight,
        C::Comma => G::Comma,
        C::Digit0 => G::Digit0,
        C::Digit1 => G::Digit1,
        C::Digit2 => G::Digit2,
        C::Digit3 => G::Digit3,
        C::Digit4 => G::Digit4,
        C::Digit5 => G::Digit5,
        C::Digit6 => G::Digit6,
        C::Digit7 => G::Digit7,
        C::Digit8 => G::Digit8,
        C::Digit9 => G::Digit9,
        C::Equal => G::Equal,
        C::IntlBackslash => G::IntlBackslash,
        C::IntlRo => G::IntlRo,
        C::IntlYen => G::IntlYen,
        C::KeyA => G::A,
        C::KeyB => G::B,
        C::KeyC => G::C,
        C::KeyD => G::D,
        C::KeyE => G::E,
        C::KeyF => G::F,
        C::KeyG => G::G,
        C::KeyH => G::H,
        C::KeyI => G::I,
        C::KeyJ => G::J,
        C::KeyK => G::K,
        C::KeyL => G::L,
        C::KeyM => G::M,
        C::KeyN => G::N,
        C::KeyO => G::O,
        C::KeyP => G::P,
        C::KeyQ => G::Q,
        C::KeyR => G::R,
        C::KeyS => G::S,
        C::KeyT => G::T,
        C::KeyU => G::U,
        C::KeyV => G::V,
        C::KeyW => G::W,
        C::KeyX => G::X,
        C::KeyY => G::Y,
        C::KeyZ => G::Z,
        C::Minus => G::Minus,
        C::Period => G::Period,
        C::Quote => G::Quote,
        C::Semicolon => G::Semicolon,
        C::Slash => G::Slash,
        C::AltLeft => G::AltLeft,
        C::AltRight => G::AltRight,
        C::Backspace => G::Backspace,
        C::CapsLock => G::CapsLock,
        C::ContextMenu => G::ContextMenu,
        C::ControlLeft => G::ControlLeft,
        C::ControlRight => G::ControlRight,
        C::Enter => G::Enter,
        C::SuperLeft => G::MetaLeft,
        C::SuperRight => G::MetaRight,
        C::ShiftLeft => G::ShiftLeft,
        C::ShiftRight => G::ShiftRight,
        C::Space => G::Space,
        C::Tab => G::Tab,
        C::Convert => G::Convert,
        C::KanaMode => G::KanaMode,
        C::NonConvert => G::NonConvert,
        C::Delete => G::Delete,
        C::End => G::End,
        C::Help => G::Help,
        C::Home => G::Home,
        C::Insert => G::Insert,
        C::PageDown => G::PageDown,
        C::PageUp => G::PageUp,
        C::ArrowDown => G::ArrowDown,
        C::ArrowLeft => G::ArrowLeft,
        C::ArrowRight => G::ArrowRight,
        C::ArrowUp => G::ArrowUp,
        C::NumLock => G::NumLock,
        C::Numpad0 => G::Numpad0,
        C::Numpad1 => G::Numpad1,
        C::Numpad2 => G::Numpad2,
        C::Numpad3 => G::Numpad3,
        C::Numpad4 => G::Numpad4,
        C::Numpad5 => G::Numpad5,
        C::Numpad6 => G::Numpad6,
        C::Numpad7 => G::Numpad7,
        C::Numpad8 => G::Numpad8,
        C::Numpad9 => G::Numpad9,
        C::NumpadAdd => G::NumpadAdd,
        C::NumpadBackspace => G::NumpadBackspace,
        C::NumpadClear => G::NumpadClear,
        C::NumpadClearEntry => G::NumpadClearEntry,
        C::NumpadComma => G::NumpadComma,
        C::NumpadDecimal => G::NumpadDecimal,
        C::NumpadDivide => G::NumpadDivide,
        C::NumpadEnter => G::NumpadEnter,
        C::NumpadEqual => G::NumpadEqual,
        C::NumpadMemoryAdd => G::NumpadMemoryAdd,
        C::NumpadMemoryClear => G::NumpadMemoryClear,
        C::NumpadMemoryRecall => G::NumpadMemoryRecall,
        C::NumpadMemoryStore => G::NumpadMemoryStore,
        C::NumpadMemorySubtract => G::NumpadMemorySubtract,
        C::NumpadMultiply | C::NumpadStar => G::NumpadMultiply,
        C::NumpadParenLeft => G::NumpadParenLeft,
        C::NumpadParenRight => G::NumpadParenRight,
        C::NumpadSubtract => G::NumpadSubtract,
        C::Escape => G::Escape,
        C::F1 => G::F1,
        C::F2 => G::F2,
        C::F3 => G::F3,
        C::F4 => G::F4,
        C::F5 => G::F5,
        C::F6 => G::F6,
        C::F7 => G::F7,
        C::F8 => G::F8,
        C::F9 => G::F9,
        C::F10 => G::F10,
        C::F11 => G::F11,
        C::F12 => G::F12,
        C::F13 => G::F13,
        C::F14 => G::F14,
        C::F15 => G::F15,
        C::F16 => G::F16,
        C::F17 => G::F17,
        C::F18 => G::F18,
        C::F19 => G::F19,
        C::F20 => G::F20,
        C::F21 => G::F21,
        C::F22 => G::F22,
        C::F23 => G::F23,
        C::F24 => G::F24,
        C::F25 => G::F25,
        C::Fn => G::Fn,
        C::FnLock => G::FnLock,
        C::PrintScreen => G::PrintScreen,
        C::ScrollLock => G::ScrollLock,
        C::Pause => G::Pause,
        C::Copy => G::Copy,
        C::Cut => G::Cut,
        C::Paste => G::Paste,
        // Media, browser and other keys a terminal does not encode.
        _ => G::Unidentified,
    }
}
