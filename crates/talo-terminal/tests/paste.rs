//! HU #45: pasting with bracketed paste (CA3), the warning without it (CA4) and the borders
//! (CA7). The programs show what they receive with `cat -v`.

mod common;

use std::time::{Duration, Instant};

use common::{Terminal, press_char, sh};
use iced::keyboard::Modifiers;
use iced::keyboard::key::Code;
use talo_terminal::EventKind;

const PLAIN: &str = "stty raw -echo; printf 'ready '; cat -v";

/// A program without bracketed paste.
fn plain() -> Terminal {
    let mut t = sh(PLAIN);
    t.wait_for("ready");
    t
}

/// A program that turned mode 2004 on. `opost onlcr` shows a received line feed as a new row.
fn bracketed() -> Terminal {
    let mut t = sh("stty raw -echo opost onlcr; printf '\\033[?2004hready '; cat -v");
    t.wait_for("ready");
    t
}

/// Whether the program received nothing else until now.
fn assert_received(t: &mut Terminal, expected: &str) {
    t.session.input(b"<end>");
    t.wait_for("<end>");
    let screen = t.screen();
    assert_eq!(screen.trim_end(), format!("ready {expected}<end>"));
}

fn lines(t: &Terminal) -> Option<usize> {
    t.session.pending_paste().map(|paste| paste.lines())
}

#[test]
fn ca3_a_program_with_bracketed_paste_gets_the_text_in_brackets() {
    let mut t = bracketed();
    t.paste(Some("echo a\necho b"));
    assert_eq!(lines(&t), None, "no question");
    assert_received(&mut t, "^[[200~echo a\necho b^[[201~");
}

#[test]
fn ca3_control_characters_in_the_text_do_not_reach_the_program() {
    let mut t = bracketed();
    t.paste(Some("a\u{1b}[201~b\u{9b}201~c"));
    assert_received(&mut t, "^[[200~a [201~b 201~c^[[201~");

    // Every C0 control but tab and the line breaks, and DEL, becomes a space.
    let mut t = plain();
    let controls = (0..0x20u8).chain([0x7f]).filter(|b| !b"\t\n\r".contains(b));
    let text: String = controls.map(char::from).collect();
    t.paste(Some(&format!("[{text}]")));
    assert_eq!(lines(&t), None);
    assert_received(&mut t, &format!("[{}]", " ".repeat(30)));
}

#[test]
fn ca4_several_lines_without_bracketed_paste_wait_for_an_answer() {
    let mut t = plain();
    t.paste(Some("cd api\nnpm ci\nnpm test"));
    assert_eq!(lines(&t), Some(3));
    // Meanwhile no key reaches the program, nor does another paste.
    t.type_text("x\r");
    t.paste(Some("other"));
    t.update(EventKind::Paste(Some("other".into())));
    assert_eq!(lines(&t), Some(3));
    t.update(EventKind::ConfirmPaste);
    assert_eq!(lines(&t), None);
    // Enter is a carriage return, as when typed.
    assert_received(&mut t, "cd api^Mnpm ci^Mnpm test");
}

#[test]
fn ca4_cancel_and_esc_send_nothing() {
    let mut t = plain();
    t.paste(Some("cd api\nnpm ci\nnpm test"));
    t.update(EventKind::CancelPaste);
    assert_eq!(lines(&t), None);
    t.update(EventKind::ConfirmPaste);

    t.paste(Some("ls\n"));
    assert_eq!(lines(&t), Some(1));
    t.escape();
    assert_eq!(lines(&t), None);
    assert_received(&mut t, "");
}

#[test]
fn ca4_every_kind_of_line_break_counts() {
    for (text, count) in [
        ("a\n", 1),
        ("\n", 1),
        ("a\r\nb", 2),
        ("a\rb", 2),
        ("a\n\nb\n", 3),
    ] {
        let mut t = plain();
        t.paste(Some(text));
        assert_eq!(lines(&t), Some(count), "{text:?}");
    }
    let mut t = plain();
    t.paste(Some("a\r\nb"));
    t.update(EventKind::ConfirmPaste);
    assert_received(&mut t, "a^Mb");
}

#[test]
fn ca4_one_line_is_pasted_without_asking() {
    let mut t = plain();
    t.paste(Some("npm test"));
    assert_eq!(lines(&t), None);
    assert_received(&mut t, "npm test");
}

#[test]
fn ca4_a_paste_the_program_does_not_read_does_not_block_the_ui() {
    let mut t = sh("stty raw -echo; echo ready; sleep 30");
    t.wait_for("ready");
    let started = Instant::now();
    t.paste(Some(&"x".repeat(1 << 20)));
    t.type_text("y");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn ca7_an_empty_clipboard_or_an_image_pastes_nothing() {
    let mut t = bracketed();
    t.paste(None);
    t.paste(Some(""));
    assert_received(&mut t, "");
}

#[test]
fn ca7_a_shell_that_exited_gets_no_paste() {
    let mut t = sh("echo bye");
    t.wait_closed();
    t.paste(Some("a\nb"));
    assert_eq!(lines(&t), None);
    // Nor one whose clipboard arrives after the exit.
    t.update(EventKind::Paste(Some("a\nb".into())));
    assert_eq!(lines(&t), None);
    assert_eq!(t.key(press_char('v', Code::KeyV, Modifiers::LOGO)), []);

    // A shell that never started.
    let (mut session, _) = talo_terminal::TerminalSession::spawn(talo_terminal::SessionOptions {
        shell: "/no/existe".into(),
        ..Default::default()
    });
    let id = session.id();
    let kind = EventKind::Paste(Some("a\nb".into()));
    let _ = session.update(talo_terminal::Event { id, kind });
    assert!(session.pending_paste().is_none());
}

#[test]
fn ca7_the_shell_exiting_closes_the_question() {
    let mut t = sh("stty raw -echo; echo ready; sleep 0.5");
    t.wait_for("ready");
    t.paste(Some("a\nb"));
    assert_eq!(lines(&t), Some(2));
    t.wait_closed();
    assert_eq!(lines(&t), None);
}

#[test]
fn ca7_pasting_removes_the_selection() {
    let mut t = plain();
    t.drag(t.at(0.1, 0.5), t.at(4.9, 0.5));
    assert_eq!(t.highlighted(), ["ready"]);
    t.paste(Some("x"));
    assert_eq!(t.highlighted(), [] as [&str; 0]);
}
