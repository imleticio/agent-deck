//! HU #37 CA3: every command waits for the shell's `PATH`, and gets it. One test: the `PATH` is
//! looked up once per process.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use futures_util::poll;
use talo_core::agents::AgentAdapter;
use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::opencode::OpenCodeAdapter;
use talo_core::{git, github, search_path};
use tempfile::tempdir;

fn program(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn ca3_commands_wait_for_the_path_and_get_it() {
    let folder = tempdir().unwrap();
    let bin = folder.path().join("bin");
    fs::create_dir(&bin).unwrap();
    // Each one says the PATH it got, as what the agent runs would.
    program(&bin.join("claude"), "echo \"$PATH\"");
    program(&bin.join("opencode"), "echo \"$PATH\"");
    program(&bin.join("gh"), "echo \"$PATH\" >&2; exit 1");
    program(
        &bin.join("git"),
        "case \"$*\" in *'remote get-url'*) echo https://github.com/a/b;; *) echo \"$PATH\";; esac",
    );
    let gate = folder.path().join("gate");
    let made = Command::new("/usr/bin/mkfifo").arg(&gate).status();
    assert!(made.unwrap().success());
    let asked = folder.path().join("asked");
    let shell = folder.path().join("shell");
    program(
        &shell,
        &format!(
            "echo once >> '{}'\nread go < '{}'\nexport PATH='{}:/usr/bin:/bin'\neval \"$3\"",
            asked.display(),
            gate.display(),
            bin.display()
        ),
    );
    let path = format!("{}:/usr/bin:/bin", bin.display());

    search_path::look_up_in(shell.clone().into(), Duration::from_secs(60));
    search_path::look_up_in(shell.into(), Duration::from_secs(60));

    let claude = ClaudeAdapter::new(folder.path().join("scratch"));
    // A port nobody listens on.
    let opencode =
        OpenCodeAdapter::with_endpoint(folder.path().into(), "http://127.0.0.1:9".into()).unwrap();
    let mut claude = Box::pin(claude.info());
    let mut opencode = Box::pin(opencode.info());
    let mut git = Box::pin(git::git_repository("/".into()));
    let mut gh = Box::pin(github::github_open_entity("/".into(), "pr".into(), 1));
    assert!(poll!(&mut claude).is_pending());
    assert!(poll!(&mut opencode).is_pending());
    assert!(poll!(&mut git).is_pending());
    assert!(poll!(&mut gh).is_pending());

    // Opening it waits for the shell: on its own thread, so without one the test fails.
    let (sender, opened) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || sender.send(fs::write(gate, "go\n")));
    let opened = tokio::time::timeout(Duration::from_secs(60), opened).await;
    opened.expect("the shell starts").unwrap().unwrap();

    assert_eq!(claude.await.unwrap().version.as_deref(), Some(&*path));
    assert_eq!(opencode.await.unwrap().version.as_deref(), Some(&*path));
    assert_eq!(git.await.unwrap().path, path);
    assert!(gh.await.unwrap_err().to_string().contains(&path));
    assert_eq!(fs::read_to_string(asked).unwrap(), "once\n");
    // This process keeps its own.
    assert_ne!(std::env::var("PATH").unwrap(), path);
}
