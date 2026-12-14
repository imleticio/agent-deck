//! Headless checks of the shell → PTY → libghostty-vt → grid path (S1, S2, S10).
//! The window itself is checked by launching the binary.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use terminal_render::pty::{Pty, PtyEvent};
use terminal_render::session::Session;

/// A deterministic interactive shell: plain `sh` with a fixed prompt.
const SH: &str = "/usr/bin/env";
const SH_ARGS: &[&str] = &["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"];

fn start(program: &str, args: &[&str]) -> (Session, mpsc::Receiver<PtyEvent>) {
    let (tx, rx) = mpsc::channel();
    let session = Session::start(program, args, 80, 24, move |event| {
        let _ = tx.send(event);
    });
    (session, rx)
}

/// Feeds PTY output into the session until `done` holds or the deadline passes.
fn pump_until(
    session: &mut Session,
    rx: &mpsc::Receiver<PtyEvent>,
    deadline: Duration,
    done: impl Fn(&Session) -> bool,
) -> bool {
    let end = Instant::now() + deadline;
    while !done(session) {
        let left = end.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(PtyEvent::Output(bytes)) => session.on_output(&bytes),
            Ok(PtyEvent::Closed) | Err(_) => return done(session),
        }
    }
    true
}

#[test]
fn s1_prompt_appears_within_one_second_with_cursor_after_it() {
    let started = Instant::now();
    let (mut session, rx) = start(SH, SH_ARGS);
    let ok = pump_until(&mut session, &rx, Duration::from_secs(1), |s| {
        s.grid().row_text(0) == "$"
    });
    let elapsed = started.elapsed();
    assert!(ok, "no prompt within 1 s; row 0 = {:?}", session.grid().row_text(0));
    assert!(elapsed < Duration::from_secs(1), "prompt took {elapsed:?}");
    assert_eq!(session.grid().cursor, Some((2, 0)), "cursor must sit right after `$ `");
}

#[test]
fn s2_echo_hola_prints_hola_and_a_new_prompt() {
    let (mut session, rx) = start(SH, SH_ARGS);
    assert!(pump_until(&mut session, &rx, Duration::from_secs(5), |s| {
        s.grid().row_text(0) == "$"
    }));

    session.input(b"echo hola\r");
    let ok = pump_until(&mut session, &rx, Duration::from_secs(5), |s| {
        s.grid().row_text(2) == "$"
    });

    let grid = session.grid();
    assert!(ok, "rows: {:?}", (0..4).map(|y| grid.row_text(y)).collect::<Vec<_>>());
    assert_eq!(grid.row_text(0), "$ echo hola");
    assert_eq!(grid.row_text(1), "hola");
    assert_eq!(grid.row_text(2), "$");
    assert_eq!(grid.cursor, Some((2, 2)));
}

#[test]
fn s2_backspace_erases_the_last_typed_char() {
    let (mut session, rx) = start(SH, SH_ARGS);
    assert!(pump_until(&mut session, &rx, Duration::from_secs(5), |s| {
        s.grid().row_text(0) == "$"
    }));

    session.input(b"echo holaa\x7f\r");
    let ok = pump_until(&mut session, &rx, Duration::from_secs(5), |s| {
        s.grid().row_text(2) == "$"
    });
    assert!(ok);
    assert_eq!(session.grid().row_text(1), "hola");
}

const S10_MESSAGE: &str = "No se pudo iniciar la shell: /no/existe: No such file or directory";

#[test]
fn s10_spawn_error_message_is_exact() {
    let err = Pty::spawn("/no/existe", &[], 80, 24, |_| {}).err().expect("spawn must fail");
    assert_eq!(err.to_string(), S10_MESSAGE);
}

#[test]
fn s10_session_shows_the_error_on_screen_and_keeps_running() {
    let (mut session, _rx) = start("/no/existe", &[]);
    assert_eq!(session.grid().row_text(0), S10_MESSAGE);
    assert_eq!(session.grid().row_text(1), "");
    // Typing with no shell must not panic.
    session.input(b"echo hola\r");
    assert_eq!(session.grid().row_text(0), S10_MESSAGE);
}
