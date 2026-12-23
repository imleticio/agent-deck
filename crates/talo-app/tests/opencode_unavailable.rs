//! S6/S7: OpenCode not available at startup.
//!
//! Its own binary because it sets `AGENT_DECK_OPENCODE_ENDPOINT` (to a closed port) and `PATH` (to an
//! empty folder, so no `opencode` binary is found) for the whole process.

mod common;

use common::{boot_with_agent_check, run};
use iced::widget::text_editor::{Action, Edit};
use std::sync::Arc;
use talo_app::Message;
use talo_core::Core;
use talo_core::models::{MessageRole, MessageStatus};
use tempfile::tempdir;

#[tokio::test]
async fn s6_without_opencode_the_banner_shows_and_sending_is_disabled_but_the_rest_works() {
    let empty_path = tempdir().unwrap();
    // SAFETY: the only test in this binary; set before any Core exists.
    unsafe {
        std::env::set_var("AGENT_DECK_AGENT", "opencode");
        std::env::set_var("AGENT_DECK_OPENCODE_ENDPOINT", "http://127.0.0.1:9");
        std::env::set_var("PATH", empty_path.path());
    }
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Guardada".into(), None)
        .await
        .unwrap();
    core.create_message(
        chat.id.clone(),
        MessageRole::User,
        "de antes".into(),
        MessageStatus::Completed,
    )
    .await
    .unwrap();

    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;

    assert_eq!(
        app.agent_error(),
        Some("OpenCode is not available: OpenCode is not available on PATH")
    );
    // The sidebar and the stored messages still load.
    assert_eq!(app.sidebar().unassigned[0].title, "Guardada");
    let open = app.update(Message::Open(chat.id.clone()));
    run(&mut app, open).await;
    let contents: Vec<&str> = app
        .chat()
        .unwrap()
        .messages
        .iter()
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(contents, vec!["de antes"]);

    // Sending is disabled: Send does nothing, in the app or in storage.
    assert!(!app.can_send());
    let _ = app.update(Message::Edit(Action::Edit(Edit::Paste(Arc::new(
        "hola".into(),
    )))));
    let send = app.update(Message::Send);
    run(&mut app, send).await;
    assert!(!app.is_running());
    let contents: Vec<&str> = app
        .chat()
        .unwrap()
        .messages
        .iter()
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(contents, vec!["de antes"]);
    assert_eq!(core.list_messages(chat.id.clone()).await.unwrap().len(), 1);

    // HU #18 CA6: a draft cannot be sent either, so no conversation is created.
    let new_chat = app.update(Message::NewConversation);
    run(&mut app, new_chat).await;
    assert!(app.draft().is_some());
    assert!(!app.can_send());
    assert!(!app.composer_enabled());
    let send = app.update(Message::Send);
    run(&mut app, send).await;
    assert!(app.draft().is_some());
    assert!(app.chat().is_none());
    assert_eq!(core.list_conversations(None).await.unwrap().len(), 1);
}
