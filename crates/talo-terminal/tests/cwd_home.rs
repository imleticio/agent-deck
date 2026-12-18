//! S3, the issue's example: `cwd = ~/dev/api` starts the shell in
//! `$HOME/dev/api`. Its own test binary because it sets `HOME` for the
//! process (a temp home; the real one is never touched).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use talo_terminal::{Event, EventKind, SessionOptions, TerminalSession};

#[test]
fn s3_cwd_with_a_leading_tilde_starts_in_home() {
    let home = std::env::temp_dir().join(format!("talo-terminal-home-{}", std::process::id()));
    std::fs::create_dir_all(home.join("dev/api")).unwrap();
    // SAFETY: the only test in this binary; no other thread reads the env.
    unsafe { std::env::set_var("HOME", &home) };

    let (mut s, _wake) = TerminalSession::spawn(SessionOptions {
        shell: "/usr/bin/env".to_string(),
        args: ["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"].map(String::from).to_vec(),
        cwd: Some(PathBuf::from("~/dev/api")),
        cols: 200,
        ..SessionOptions::default()
    });
    let end = Instant::now() + Duration::from_secs(5);
    let pump = |s: &mut TerminalSession, done: &dyn Fn(&TerminalSession) -> bool| {
        while !done(s) && Instant::now() < end {
            let _ = s.update(Event { id: s.id(), kind: EventKind::Output });
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    pump(&mut s, &|s| s.grid().row_text(0) == "$");
    s.input(b"pwd\r");
    pump(&mut s, &|s| s.grid().row_text(2) == "$");
    let pwd = s.grid().row_text(1);
    let expected = std::fs::canonicalize(home.join("dev/api")).unwrap();
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(pwd, expected.to_str().unwrap());
}
