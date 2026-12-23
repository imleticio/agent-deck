//! HU #37 CA3 and CA4: the app opened from its bundle, with the `PATH` of the user's shell. One test
//! with the shell: the `PATH` is looked up once per process.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::claude::outputs;
use iced::futures::{FutureExt, StreamExt};
use talo_app::App;
use talo_app::startup::is_bundled;
use talo_core::search_path;
use tempfile::tempdir;

fn program(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn ca3_only_the_program_of_a_bundle_asks_the_shell() {
    let bundled = |path: &str| is_bundled(Path::new(path));
    assert!(bundled(
        "/Applications/agent-deck.app/Contents/MacOS/agent-deck"
    ));
    assert!(bundled("/tmp/My copy.app/Contents/MacOS/agent-deck"));
    for path in [
        "/src/target/debug/agent-deck",
        "/src/agent-deck.app/target/debug/agent-deck",
        "/src/Contents/MacOS/agent-deck",
        "/usr/local/bin/agent-deck",
        "agent-deck",
        "/",
    ] {
        assert!(!bundled(path), "{path}");
    }
}

#[tokio::test]
async fn ca3_ca4_the_window_does_not_wait_for_the_shell_and_the_check_does() {
    let root = tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    program(
        &bin.join("claude"),
        "case \"$1\" in --version) echo '2.0.0 (Claude Code)';; *) echo '{\"loggedIn\":true}';; esac",
    );
    let gate = root.path().join("gate");
    let made = Command::new("/usr/bin/mkfifo").arg(&gate).status();
    assert!(made.unwrap().success());
    let shell = root.path().join("shell");
    program(
        &shell,
        &format!(
            "read go < '{}'\nexport PATH='{}:/usr/bin:/bin'\neval \"$3\"",
            gate.display(),
            bin.display()
        ),
    );
    // SAFETY: the only test of this binary that reads it or runs anything.
    unsafe { std::env::set_var("PATH", "/usr/bin:/bin") };
    search_path::look_up_in(shell.into(), Duration::from_secs(60));

    // The shell has not answered: the app is there, and works.
    let (mut app, task) = App::new(Some(root.path().join("data")));
    let mut messages = outputs(task);
    assert_eq!(app.agent_label(), "Claude · checking");
    let sidebar = messages.next().await.unwrap();
    let _ = app.update(sidebar);
    assert!(messages.next().now_or_never().is_none());
    assert_eq!(app.agent_label(), "Claude · checking");
    assert!(app.draft().is_some());

    // Opening it waits for the shell: on its own thread, so without one the test fails.
    let (sender, opened) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || sender.send(fs::write(gate, "go\n")));
    let opened = tokio::time::timeout(Duration::from_secs(60), opened).await;
    opened.expect("the shell starts").unwrap().unwrap();

    while let Some(message) = messages.next().await {
        let _ = app.update(message);
    }
    assert_eq!(app.agent_error(), None);
    assert_eq!(app.agent_label(), "Claude · ready");
}
