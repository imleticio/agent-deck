//! HU #4: what a terminal needs to run an agent: its own environment, and to be stopped with all it started.

mod common;

use std::process::Command;
use std::time::{Duration, Instant};

use common::{screen, sh};
use talo_terminal::{Environment, EventKind, SessionOptions, TerminalSession};

/// The processes whose arguments have `mark`, but not those that already ended.
fn alive(mark: &str) -> usize {
    let list = Command::new("/bin/ps").args(["-axo", "stat=,command="]).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout).into_owned();
    list.lines().filter(|line| line.contains(mark) && !line.trim_start().starts_with('Z')).count()
}

/// [`alive`] is `count`, now or soon: a process takes a moment to start and to go.
fn soon(mark: &str, count: usize) -> bool {
    let limit = Instant::now() + Duration::from_secs(5);
    while alive(mark) != count {
        if Instant::now() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn ca3_a_program_gets_its_environment_and_its_arguments_as_they_are() {
    // SAFETY: the only test of this binary that changes the environment, before it starts anything.
    unsafe { std::env::set_var("HU4_INHERITED", "yes") };
    let start = |removed: &[&str]| {
        TerminalSession::spawn(SessionOptions {
            shell: "/bin/sh".into(),
            args: ["-c", "echo \"$1|$HU4_SET|$HU4_INHERITED|\"", "x", "a $HOME; b"].map(Into::into).into(),
            environment: Environment {
                set: vec![("HU4_SET".into(), "new".into())],
                removed: removed.iter().map(|name| (*name).to_owned()).collect(),
            },
            ..SessionOptions::default()
        })
        .0
    };
    for (removed, expected) in [(vec![], "a $HOME; b|new|yes|"), (vec!["HU4_INHERITED"], "a $HOME; b|new||")] {
        let mut session = start(&removed);
        let limit = Instant::now() + Duration::from_secs(10);
        while !session.is_closed() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(10));
            let id = session.id();
            let _ = session.update(talo_terminal::Event { id, kind: EventKind::Output });
        }
        assert_eq!(screen(&session).trim(), expected);
    }
}

#[test]
fn ca7_it_stops_with_what_it_started() {
    let mut terminal = sh("sleep 7341 & trap 'echo asked; exit 3' TERM; echo ready; wait");
    terminal.wait_for("ready");
    assert!(soon("sleep 7341", 2), "the shell, which says it, and the other one");
    let began = Instant::now();
    terminal.session.stopper().unwrap().stop(Duration::from_secs(5));
    assert!(began.elapsed() < Duration::from_secs(4), "it was asked");
    assert!(terminal.pump(TerminalSession::is_closed));
    assert_eq!(terminal.session.exit_code(), Some(3));
    assert!(screen(&terminal.session).contains("asked"));
    assert!(soon("sleep 7341", 0));
    // There is nobody to stop any more.
    terminal.session.stopper().unwrap().stop(Duration::from_secs(5));
}

#[test]
fn ca7_one_that_does_not_listen_is_ended_after_the_wait() {
    let mut terminal = sh("trap '' TERM; echo ready; while :; do sleep 0.0734; done");
    terminal.wait_for("ready");
    let (began, grace) = (Instant::now(), Duration::from_millis(600));
    terminal.session.stopper().unwrap().stop(grace);
    assert!((grace..Duration::from_secs(4)).contains(&began.elapsed()));
    assert!(terminal.pump(TerminalSession::is_closed));
    assert!(soon("sleep 0.0734", 0));
}
