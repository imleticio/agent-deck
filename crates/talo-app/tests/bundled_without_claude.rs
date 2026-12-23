//! HU #37 CA4: the app opened from its bundle, with a shell whose `PATH` has no `claude`. Its own
//! binary: the `PATH` is looked up once per process.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use common::boot_with_agent_check;
use talo_core::search_path;
use tempfile::tempdir;

#[tokio::test]
async fn ca4_without_claude_it_says_so_and_the_rest_works() {
    let root = tempdir().unwrap();
    let shell = root.path().join("shell");
    std::fs::write(
        &shell,
        "#!/bin/sh\nexport PATH=/usr/bin:/bin\neval \"$3\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    search_path::look_up_in(shell.into(), Duration::from_secs(60));

    let app = boot_with_agent_check(root.path().join("data")).await;

    assert_eq!(
        app.agent_error(),
        Some("Claude is not available: Claude Code is not installed, or `claude` is not on PATH")
    );
    assert_eq!(app.agent_label(), "Claude · error");
    assert_eq!(app.error(), None);
    assert!(app.draft().is_some());
}
