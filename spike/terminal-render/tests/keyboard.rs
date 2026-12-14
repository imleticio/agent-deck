//! S3: iced key events are encoded by libghostty-vt's key encoder.
//! A session without a shell keeps the terminal in its default modes, so the
//! encoded bytes are deterministic; modes are switched by feeding sequences.

use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{Event, Key, Location, Modifiers};
use terminal_render::session::Session;

fn session() -> Session {
    Session::start("/no/existe", &[], 80, 24, |_| {})
}

/// A key press as winit/iced report it on macOS: `key` without modifiers,
/// `modified_key` with them (except Ctrl), and the text with all of them.
fn press(key: Key, modified: Key, code: Code, modifiers: Modifiers, text: Option<&str>) -> Event {
    Event::KeyPressed {
        key,
        modified_key: modified,
        physical_key: Physical::Code(code),
        location: Location::Standard,
        modifiers,
        text: text.map(Into::into),
        repeat: false,
    }
}

fn named(name: Named, code: Code, text: Option<&str>) -> Event {
    press(Key::Named(name), Key::Named(name), code, Modifiers::empty(), text)
}

fn ch(c: &str) -> Key {
    Key::Character(c.into())
}

#[test]
fn s3_printable_text_enter_backspace() {
    let mut s = session();
    assert_eq!(s.encode_key(&press(ch("a"), ch("a"), Code::KeyA, Modifiers::empty(), Some("a"))), b"a");
    assert_eq!(s.encode_key(&press(ch("a"), ch("A"), Code::KeyA, Modifiers::SHIFT, Some("A"))), b"A");
    assert_eq!(s.encode_key(&press(ch("ñ"), ch("ñ"), Code::Semicolon, Modifiers::empty(), Some("ñ"))), "ñ".as_bytes());
    assert_eq!(s.encode_key(&named(Named::Enter, Code::Enter, Some("\r"))), b"\r");
    assert_eq!(s.encode_key(&named(Named::Backspace, Code::Backspace, Some("\u{8}"))), b"\x7f");
}

#[test]
fn s3_arrows_follow_cursor_key_mode() {
    let mut s = session();
    let up = named(Named::ArrowUp, Code::ArrowUp, None);
    assert_eq!(s.encode_key(&up), b"\x1b[A");
    assert_eq!(s.encode_key(&named(Named::ArrowDown, Code::ArrowDown, None)), b"\x1b[B");
    assert_eq!(s.encode_key(&named(Named::ArrowRight, Code::ArrowRight, None)), b"\x1b[C");
    assert_eq!(s.encode_key(&named(Named::ArrowLeft, Code::ArrowLeft, None)), b"\x1b[D");
    // DECCKM (zsh's zle turns it on with smkx): application cursor keys.
    s.on_output(b"\x1b[?1h");
    assert_eq!(s.encode_key(&up), b"\x1bOA");
}

#[test]
fn s3_tab_and_ctrl_keys() {
    let mut s = session();
    assert_eq!(s.encode_key(&named(Named::Tab, Code::Tab, Some("\t"))), b"\t");
    // Ctrl text is a C0 control char; the encoder works from key + mods.
    let ctrl = |c: &str, code, text| press(ch(c), ch(c), code, Modifiers::CTRL, Some(text));
    assert_eq!(s.encode_key(&ctrl("c", Code::KeyC, "\u{3}")), b"\x03");
    assert_eq!(s.encode_key(&ctrl("r", Code::KeyR, "\u{12}")), b"\x12");
    assert_eq!(s.encode_key(&ctrl("d", Code::KeyD, "\u{4}")), b"\x04");
}

#[test]
fn s3_option_is_alt_on_macos() {
    let mut s = session();
    // Option+B on a US layout: macOS text is "∫", the key without mods is "b".
    let opt_b = press(ch("b"), ch("∫"), Code::KeyB, Modifiers::ALT, Some("∫"));
    assert_eq!(s.encode_key(&opt_b), b"\x1bb");
    let opt_f = press(ch("f"), ch("ƒ"), Code::KeyF, Modifiers::ALT, Some("ƒ"));
    assert_eq!(s.encode_key(&opt_f), b"\x1bf");
}

#[test]
fn s3_navigation_and_function_keys() {
    let mut s = session();
    assert_eq!(s.encode_key(&named(Named::Home, Code::Home, None)), b"\x1b[H");
    assert_eq!(s.encode_key(&named(Named::End, Code::End, None)), b"\x1b[F");
    assert_eq!(s.encode_key(&named(Named::PageUp, Code::PageUp, None)), b"\x1b[5~");
    assert_eq!(s.encode_key(&named(Named::PageDown, Code::PageDown, None)), b"\x1b[6~");
    assert_eq!(s.encode_key(&named(Named::Delete, Code::Delete, None)), b"\x1b[3~");
    assert_eq!(s.encode_key(&named(Named::Escape, Code::Escape, Some("\u{1b}"))), b"\x1b");
    assert_eq!(s.encode_key(&named(Named::F1, Code::F1, None)), b"\x1bOP");
    assert_eq!(s.encode_key(&named(Named::F5, Code::F5, None)), b"\x1b[15~");
    assert_eq!(s.encode_key(&named(Named::F12, Code::F12, None)), b"\x1b[24~");
}

#[test]
fn s3_releases_and_lone_modifiers_send_nothing() {
    let mut s = session();
    let release = Event::KeyReleased {
        key: ch("a"),
        modified_key: ch("a"),
        physical_key: Physical::Code(Code::KeyA),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
    };
    assert_eq!(s.encode_key(&release), b"");
    let shift = press(Key::Named(Named::Shift), Key::Named(Named::Shift), Code::ShiftLeft, Modifiers::SHIFT, None);
    assert_eq!(s.encode_key(&shift), b"");
}

#[test]
fn s3_cmd_shortcuts_are_not_typed() {
    let mut s = session();
    let cmd_v = press(ch("v"), ch("v"), Code::KeyV, Modifiers::LOGO, Some("v"));
    assert_eq!(s.encode_key(&cmd_v), b"");
}
