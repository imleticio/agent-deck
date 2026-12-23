//! HU #37 CA4 and CA6: quitting while the shell has not said its `PATH`. Its own binary: the `PATH` is
//! looked up once per process.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use common::claude::{outputs, send};
use iced::futures::FutureExt;
use iced::window::Id;
use talo_app::{App, Message};
use talo_core::{git, search_path};
use tempfile::tempdir;

#[tokio::test]
async fn ca6_quitting_does_not_wait_for_a_slow_shell() {
    let root = tempdir().unwrap();
    let shell = root.path().join("shell");
    std::fs::write(&shell, "#!/bin/sh\nsleep 300\n").unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    search_path::look_up_in(shell.into(), Duration::from_secs(300));

    let (mut app, task) = App::new(Some(root.path().join("data")));
    let _messages = outputs(task);
    // The runtime waits for what is blocked, as this is, before the process ends.
    let mut waiting = Box::pin(git::git_repository("/".into()));
    assert!((&mut waiting).now_or_never().is_none());

    send(&mut app, Message::CloseRequested(Id::unique())).await;
    assert!(app.exiting());
    let waited = tokio::time::timeout(Duration::from_secs(20), waiting).await;
    if waited.is_err() {
        // Otherwise the test would wait too.
        search_path::stop();
        panic!("it still waits for the shell");
    }
}
