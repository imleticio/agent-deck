//! HU #37 CA4: with a broken shell, commands are looked for in the usual folders too. One test: the
//! `PATH` is looked up once per process.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use talo_core::agents::AgentAdapter;
use talo_core::agents::claude::ClaudeAdapter;
use talo_core::search_path;
use tempfile::tempdir;

#[tokio::test]
async fn ca4_with_a_broken_shell_commands_are_found_in_the_usual_folders() {
    let home = tempdir().unwrap();
    let bin = home.path().join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    // A name of its own: a real `claude` may be in the folders before it.
    let claude = bin.join("claude-of-this-test");
    fs::write(&claude, "#!/bin/sh\necho \"$PATH\"\n").unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: the only test of this binary, before anything else runs.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("PATH", "/usr/bin:/bin");
    }

    search_path::look_up_in("/usr/bin/false".into(), Duration::from_secs(60));

    let scratch = home.path().join("scratch");
    let found = ClaudeAdapter::with_program(scratch.clone(), "claude-of-this-test".into());
    let expected = format!(
        "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin:{}",
        bin.display()
    );
    assert_eq!(found.info().await.unwrap().version, Some(expected));

    let missing = ClaudeAdapter::with_program(scratch, "no-claude-of-this-test".into());
    assert_eq!(
        missing.info().await.unwrap().problem.as_deref(),
        Some("Claude Code is not installed, or `claude` is not on PATH")
    );
}
