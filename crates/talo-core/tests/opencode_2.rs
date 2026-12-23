//! HU #25, CA10: a chat of OpenCode with OpenCode 2 installed, which this app does not support yet.
//!
//! Its own binary because it sets `PATH` for the whole process.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::opencode::OpenCodeAdapter;
use talo_core::database::Database;
use talo_core::services::agent::AgentService;
use talo_core::services::persistence;
use tempfile::tempdir;

#[tokio::test]
async fn ca10_an_opencode_chat_stays_with_opencode_and_says_that_version_2_is_not_supported() {
    let (bin, data) = (tempdir().unwrap(), tempdir().unwrap());
    for (name, body) in [
        ("opencode", "echo 'opencode v2.2.5'"),
        ("claude", "touch \"$0.ran\"; echo 2.1.352"),
    ] {
        let script = bin.path().join(name);
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = std::env::var("PATH").unwrap();
    // SAFETY: the only test in this binary; set before anything else runs.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", bin.path().display())) };
    let db = Database::initialize(data.path()).unwrap();
    let chat = persistence::create_conversation(&db, None, "Vieja".into()).unwrap();
    db.link_session(&chat.id, "opencode", "ses_1").unwrap();
    // Nothing listens there.
    let opencode =
        OpenCodeAdapter::with_endpoint(data.path().to_path_buf(), "http://127.0.0.1:9".into())
            .unwrap();
    let service = AgentService::with_agents(
        db.clone(),
        Arc::new(ClaudeAdapter::new(data.path().join("scratch"))),
        vec![Arc::new(opencode)],
    );

    assert_eq!(service.name(), "Claude");
    let error = service.create_session(chat.id.clone()).await.unwrap_err();
    assert_eq!(error.kind, "constraint");
    let error = service
        .send(chat.id.clone(), "hola".into(), None, |_| {})
        .await
        .unwrap_err();

    assert_eq!(error.kind, "unsupported", "{error}");
    assert!(error.message.contains("Start a new thread"), "{error}");
    assert!(db.list_messages(&chat.id).unwrap().is_empty());
    assert!(!bin.path().join("claude.ran").exists());
}
