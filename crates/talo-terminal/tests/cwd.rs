//! S3: the session starts in `options.cwd`; a cwd that does not exist is
//! reported on screen instead of starting the shell.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use talo_terminal::{Event, EventKind, SessionOptions, TerminalSession};

const SH: &str = "/usr/bin/env";
const SH_ARGS: &[&str] = &["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"];

fn spawn(cwd: &str) -> TerminalSession {
    let (session, _wake) = TerminalSession::spawn(SessionOptions {
        shell: SH.to_string(),
        args: SH_ARGS.iter().map(|a| a.to_string()).collect(),
        cwd: Some(PathBuf::from(cwd)),
        cols: 200,
        ..SessionOptions::default()
    });
    session
}

/// Feeds output to the session until `done` holds (5 s at most).
fn pump_until(session: &mut TerminalSession, done: impl Fn(&TerminalSession) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while !done(session) && Instant::now() < end {
        let _ = session.update(Event { id: session.id(), kind: EventKind::Output });
        std::thread::sleep(Duration::from_millis(10));
    }
    done(session)
}

/// A directory in the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("talo-terminal-cwd-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn s3_valid_cwd_pwd_prints_its_absolute_path() {
    let scratch = Scratch::new("api");
    let mut s = spawn(scratch.0.to_str().unwrap());
    assert!(pump_until(&mut s, |s| s.grid().row_text(0) == "$"), "row 0 = {:?}", s.grid().row_text(0));
    s.input(b"pwd\r");
    assert!(pump_until(&mut s, |s| s.grid().row_text(2) == "$"), "row 1 = {:?}", s.grid().row_text(1));
    // The temp dir may be behind a symlink (/var → /private/var on macOS).
    let real = std::fs::canonicalize(&scratch.0).unwrap();
    assert_eq!(s.grid().row_text(1), real.to_str().unwrap());
}

#[test]
fn s3_missing_cwd_shows_the_exact_message_and_does_not_crash() {
    let mut s = spawn("/no/existe/dev/api");
    assert_eq!(s.grid().row_text(0), "The folder does not exist: /no/existe/dev/api");
    assert_eq!(s.grid().row_text(1), "");
    // No shell: typing, output wake-ups and resizes must not panic.
    s.input(b"pwd\r");
    let _ = s.update(Event { id: s.id(), kind: EventKind::Output });
    assert_eq!(s.grid().row_text(0), "The folder does not exist: /no/existe/dev/api");
    assert!(!s.grid().row_text(1).starts_with('/'), "no shell ran pwd");
}

#[test]
fn s3_missing_cwd_under_home_shows_the_path_as_given() {
    let mut s = spawn("~/talo-terminal-no-such-dir/api");
    assert_eq!(s.grid().row_text(0), "The folder does not exist: ~/talo-terminal-no-such-dir/api");
    let _ = s.update(Event { id: s.id(), kind: EventKind::Output });
    assert_eq!(s.grid().row_text(0), "The folder does not exist: ~/talo-terminal-no-such-dir/api");
}

#[test]
fn s3_no_cwd_starts_in_home_as_before() {
    let (mut s, _wake) = TerminalSession::spawn(SessionOptions {
        shell: SH.to_string(),
        args: SH_ARGS.iter().map(|a| a.to_string()).collect(),
        cols: 200,
        ..SessionOptions::default()
    });
    assert!(pump_until(&mut s, |s| s.grid().row_text(0) == "$"));
    s.input(b"pwd -P\r");
    assert!(pump_until(&mut s, |s| s.grid().row_text(2) == "$"), "row 1 = {:?}", s.grid().row_text(1));
    let home = std::fs::canonicalize(std::env::var_os("HOME").unwrap()).unwrap();
    assert_eq!(s.grid().row_text(1), home.to_str().unwrap());
}
