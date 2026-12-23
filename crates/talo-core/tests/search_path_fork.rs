//! HU #37 CA3: nothing here forks. In a process with several threads, macOS's `fork` may crash the
//! child before it runs its program, and then it looks like a program that said nothing. One test:
//! the `PATH` is looked up once per process.
#![cfg(target_os = "macos")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use talo_core::agents::AgentAdapter;
use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::opencode::OpenCodeAdapter;
use talo_core::{git, github, search_path};
use tempfile::tempdir;

static FORKS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn count() {
    FORKS.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" {
    fn pthread_atfork(
        prepare: Option<extern "C" fn()>,
        parent: Option<extern "C" fn()>,
        child: Option<extern "C" fn()>,
    ) -> libc::c_int;
}

/// How many since the last time.
fn forks() -> usize {
    FORKS.swap(0, Ordering::SeqCst)
}

fn program(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn ca3_neither_the_shell_nor_the_commands_fork() {
    // SAFETY: `posix_spawn` does not call it, and `count` only touches an atomic.
    assert_eq!(unsafe { pthread_atfork(Some(count), None, None) }, 0);
    let folder = tempdir().unwrap();
    let bin = folder.path().join("bin");
    fs::create_dir(&bin).unwrap();
    for name in ["claude", "opencode"] {
        program(&bin.join(name), "echo 1.2.3");
    }
    program(&bin.join("git"), "echo https://github.com/a/b");
    program(&bin.join("gh"), "echo from gh >&2; exit 1");
    let shell = folder.path().join("shell");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    program(&shell, &format!("export PATH='{path}'\neval \"$3\""));
    let claude = ClaudeAdapter::new(folder.path().join("scratch"));
    // A port nobody listens on.
    let opencode =
        OpenCodeAdapter::with_endpoint(folder.path().into(), "http://127.0.0.1:9".into()).unwrap();
    let installed = async || claude.info().await.unwrap().version;

    // With the `PATH` of this process, as under `cargo run`.
    assert!(git::git_repository("/".into()).await.is_err());
    assert_eq!(forks(), 0, "before looking it up");

    search_path::look_up_in(shell.into(), Duration::from_secs(60));
    git::git_repository("/".into()).await.unwrap();
    assert_eq!(forks(), 0, "the shell and git");
    assert_eq!(installed().await.as_deref(), Some("1.2.3"));
    assert_eq!(forks(), 0, "claude");
    let info = opencode.info().await.unwrap();
    assert_eq!(info.version.as_deref(), Some("1.2.3"));
    // It ends instead of serving.
    assert!(opencode.ensure_available().await.is_err());
    assert_eq!(forks(), 0, "opencode");
    let error = github::github_open_entity("/".into(), "pr".into(), 1).await;
    assert!(error.unwrap_err().to_string().contains("from gh"));
    assert_eq!(forks(), 0, "gh");

    // Nor to find out that it is not there.
    fs::remove_file(bin.join("claude")).unwrap();
    assert_eq!(installed().await, None);
    fs::remove_file(bin.join("gh")).unwrap();
    let error = github::github_open_entity("/".into(), "pr".into(), 1).await;
    let error = error.unwrap_err().to_string();
    assert!(
        error.contains("No such file or directory (os error 2)"),
        "{error}"
    );
    assert_eq!(forks(), 0, "what is not installed");
}
