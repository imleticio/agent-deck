//! The `boot` helper of `tests/common` (used by the `sidebar`, `conversation` and
//! `new_conversation` binaries) never runs `opencode` nor contacts an OpenCode server, so those
//! tests do not depend on whether OpenCode is installed or running here.
//!
//! Its own binary because it sets `PATH` and `TALO_OPENCODE_ENDPOINT` for the whole process.

mod common;

use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{boot, boot_with_agent_check};
use tempfile::tempdir;

#[tokio::test]
async fn boot_does_not_run_opencode_nor_contact_its_server() {
    // A fake `opencode` that leaves a mark when run, first on PATH (git stays reachable).
    let bin = tempdir().unwrap();
    let mark = bin.path().join("ran");
    let script = bin.path().join("opencode");
    std::fs::write(&script, format!("#!/bin/sh\ntouch '{}'\n", mark.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A local server that counts connections and closes them.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let counted = connections.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            counted.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        }
    });
    let path = format!("{}:/usr/bin:/bin", bin.path().display());
    // SAFETY: the only test in this binary; set before any Core exists.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("TALO_OPENCODE_ENDPOINT", &endpoint);
    }
    let dir = tempdir().unwrap();

    let app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.agent_error(), None);
    assert!(!mark.exists(), "boot ran opencode");
    assert_eq!(
        connections.load(Ordering::SeqCst),
        0,
        "boot contacted OpenCode"
    );

    // Control: the check that `App::new` runs is caught by both probes.
    let app = boot_with_agent_check(dir.path().to_path_buf()).await;
    assert!(app.agent_error().is_some());
    assert!(mark.exists());
    assert!(connections.load(Ordering::SeqCst) > 0);
}
