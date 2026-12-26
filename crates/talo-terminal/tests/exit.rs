//! HU #46: what a terminal knows of its shell: how it ended, its title and what runs in front.

mod common;

use common::{screen, sh};
use iced::keyboard::key::Code;
use iced::keyboard::{self, Key, Location, Modifiers};
use talo_terminal::config::Config;
use talo_terminal::{EventKind, SessionOptions, TerminalSession};

#[test]
fn hu46_ca6_the_code_of_a_shell_that_exited_comes_after_its_output() {
    for (script, code) in [("printf bye; exit 3", 3), ("printf bye", 0)] {
        let mut terminal = sh(script);
        assert_eq!(terminal.session.exit_code(), None);
        assert!(terminal.pump(TerminalSession::is_closed), "{script}");
        assert_eq!(terminal.session.exit_code(), Some(code), "{script}");
        assert_eq!(screen(&terminal.session).trim(), "bye");
        assert!(!terminal.session.failed_to_start());
    }
}

#[test]
fn hu46_ca6_a_shell_that_cannot_start_says_so() {
    let start = |shell: &str, cwd: &str| {
        TerminalSession::spawn(SessionOptions {
            shell: shell.into(),
            cwd: Some(cwd.into()),
            ..SessionOptions::default()
        })
        .0
    };
    for session in [start("/no/existe", "/"), start("/bin/sh", "/no/existe")] {
        assert!(session.failed_to_start());
        assert_eq!(session.exit_code(), None);
        assert_eq!(session.program_in_front(), None);
    }
}

#[test]
fn hu46_ca3_the_title_is_the_shell_until_a_program_sets_one() {
    let mut terminal = sh("read a; printf '\\033]0;my\\011 tests\\007'; read b; printf '\\033]2;\\007'; read c");
    assert_eq!(terminal.session.title(), "sh");
    // OSC ends at a control character other than its end, or drops it: never on screen.
    terminal.session.input(b"\r");
    assert!(terminal.pump(|session| session.title() != "sh"));
    assert_eq!(terminal.session.title(), "my tests");
    terminal.session.input(b"\r");
    assert!(terminal.pump(|session| session.title() == "sh"), "an empty one takes it away");
}

/// An interactive shell, which puts what it runs in a group of its own.
fn interactive() -> common::Terminal {
    let mut terminal = sh("PS1='$ ' exec /bin/sh -i");
    terminal.wait_for("$");
    terminal
}

#[test]
fn hu46_ca5_the_program_in_front_is_known_while_it_runs() {
    let mut terminal = interactive();
    assert_eq!(terminal.session.program_in_front(), None);
    terminal.session.input(b"sleep 100\r");
    assert!(terminal.pump(|session| session.program_in_front().as_deref() == Some("sleep")));
    terminal.session.input(b"\x03");
    assert!(terminal.pump(|session| session.program_in_front().is_none()));
    // The first one of a pipe ended.
    terminal.session.input(b"true | sleep 100\r");
    assert!(terminal.pump(|session| session.program_in_front().as_deref() == Some("sleep")));
}

#[test]
fn hu46_ca5_dropping_a_terminal_ends_what_runs_in_it() {
    let mut terminal = interactive();
    let marker = format!("100{}", std::process::id());
    terminal.session.input(format!("sleep {marker}\r").as_bytes());
    let runs = || {
        let found = std::process::Command::new("pgrep").args(["-f", &format!("^sleep {marker}")]).output();
        found.unwrap().status.success()
    };
    assert!(terminal.pump(|_| runs()));
    drop(terminal);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while runs() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!runs());
}

#[test]
fn hu46_ca4_the_shortcuts_of_the_app_do_not_get_to_the_program() {
    // The program asked for every key (Kitty), so it would get Cmd+D too.
    let mut terminal = sh("stty raw -echo; printf '\\033[>11uready'; cat -v");
    terminal.wait_for("ready");
    for (letter, code) in [("d", Code::KeyD), ("n", Code::KeyN), ("w", Code::KeyW)] {
        let key = Key::Character(letter.into());
        let physical_key = keyboard::key::Physical::Code(code);
        let (modifiers, location) = (Modifiers::LOGO, Location::Standard);
        let press = keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key.clone(),
            physical_key,
            location,
            modifiers,
            text: None,
            repeat: false,
        };
        let release =
            keyboard::Event::KeyReleased { key: key.clone(), modified_key: key, physical_key, location, modifiers };
        terminal.update(EventKind::Key(press));
        terminal.update(EventKind::Key(release));
    }
    terminal.session.input(b"end");
    terminal.wait_for("end");
    assert_eq!(screen(&terminal.session).trim(), "readyend");
}

#[test]
fn hu46_a_second_terminal_shares_the_fonts() {
    use talo_terminal::render::Fonts;
    let config = Config::default();
    let load = || {
        let started = std::time::Instant::now();
        Fonts::new(&config.font_family.value, config.font_size.value);
        started.elapsed()
    };
    let (first, second) = (load(), load());
    assert!(second < std::time::Duration::from_millis(20), "{first:?} and then {second:?}");
}
