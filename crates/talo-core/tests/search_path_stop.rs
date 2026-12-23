//! HU #37 CA4: the app may exit while the shell still starts. One test: the `PATH` is looked up once
//! per process.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use talo_core::{git, search_path};
use tempfile::tempdir;

#[tokio::test]
async fn ca4_stopping_ends_the_shell_and_nothing_waits_for_it() {
    let folder = tempdir().unwrap();
    let started = folder.path().join("started");
    let made = Command::new("/usr/bin/mkfifo").arg(&started).status();
    assert!(made.unwrap().success());
    let shell = folder.path().join("shell");
    let script = format!(
        "#!/bin/sh\nsleep 300 &\necho $$ $! > '{}'\nwait\n",
        started.display()
    );
    fs::write(&shell, script).unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();

    search_path::look_up_in(shell.into(), Duration::from_secs(120));
    // Opening it waits for the shell: on its own thread, so without one the test fails.
    let (sender, pids) = mpsc::channel();
    std::thread::spawn(move || sender.send(fs::read_to_string(started)));
    let pids = pids.recv_timeout(Duration::from_secs(60));
    let pids = pids.expect("the shell starts").unwrap();
    search_path::stop();

    // It ran with the usual folders, long before the limit.
    let status = git::git_repository("/".into());
    let status = tokio::time::timeout(Duration::from_secs(60), status).await;
    assert!(status.unwrap().is_err());
    for pid in pids.split_whitespace() {
        let mut ps = Command::new("/bin/ps");
        ps.args(["-o", "stat=", "-p", pid]);
        let state = String::from_utf8(ps.output().unwrap().stdout).unwrap();
        assert!(
            state.trim().is_empty() || state.trim().starts_with('Z'),
            "{pid} is still there: {state}"
        );
    }
    // Nothing to end any more.
    search_path::stop();
}
