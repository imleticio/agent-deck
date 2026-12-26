//! S2/S7: opening a conversation from the sidebar, through `App::update`, without a window.

mod common;

use std::process::Command;

use common::{boot, run};
use talo_app::{App, Message, MessageLayout, location, message_layout, status_label};
use talo_core::Core;
use talo_core::models::{Conversation, Message as ChatMessage, MessageRole, MessageStatus};
use tempfile::tempdir;

async fn add(
    core: &Core,
    chat: &Conversation,
    role: MessageRole,
    content: &str,
    status: MessageStatus,
) {
    core.create_message(chat.id.clone(), role, content.into(), status)
        .await
        .unwrap();
}

/// Opens `id` as a sidebar click would and runs the load.
async fn open(app: &mut App, id: &str) {
    let task = app.update(Message::Open(id.to_owned()));
    run(app, task).await;
}

fn shown(app: &App) -> Vec<(i64, MessageLayout, &str, Option<&'static str>)> {
    app.chat()
        .expect("a conversation is open")
        .messages
        .iter()
        .map(|message| {
            (
                message.sequence,
                message_layout(message.role),
                message.content.as_str(),
                status_label(message.status),
            )
        })
        .collect()
}

#[tokio::test]
async fn s2_opening_a_conversation_shows_its_messages_by_sequence_with_roles_and_interrumpido() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Charla".into(), None)
        .await
        .unwrap();
    let other = core
        .create_conversation(None, "Otra".into(), None)
        .await
        .unwrap();
    add(
        &core,
        &chat,
        MessageRole::User,
        "hola",
        MessageStatus::Completed,
    )
    .await;
    add(
        &core,
        &other,
        MessageRole::User,
        "no soy de Charla",
        MessageStatus::Completed,
    )
    .await;
    add(
        &core,
        &chat,
        MessageRole::Assistant,
        "buenas",
        MessageStatus::Completed,
    )
    .await;
    add(
        &core,
        &chat,
        MessageRole::User,
        "¿y?",
        MessageStatus::Completed,
    )
    .await;
    add(
        &core,
        &chat,
        MessageRole::Assistant,
        "a medias",
        MessageStatus::Streaming,
    )
    .await;
    // Reopening marks the streaming message as interrupted (as in talo-core/tests/core.rs).
    drop(core);

    let mut app = boot(dir.path().to_path_buf()).await;
    assert!(app.chat().is_none());
    open(&mut app, &chat.id).await;

    let open_chat = app.chat().unwrap();
    assert_eq!(open_chat.conversation.id, chat.id);
    assert_eq!(open_chat.conversation.title, "Charla");
    assert_eq!(open_chat.error, None);
    assert_eq!(location(&open_chat.conversation), None);
    assert_eq!(
        shown(&app),
        vec![
            (1, MessageLayout::Bubble, "hola", None),
            (2, MessageLayout::Prose, "buenas", None),
            (3, MessageLayout::Bubble, "¿y?", None),
            (4, MessageLayout::Prose, "a medias", Some("Interrupted")),
        ]
    );
    assert_eq!(app.selected(), Some(chat.id.as_str()));

    // Opening another conversation replaces the panel.
    open(&mut app, &other.id).await;
    assert_eq!(
        shown(&app),
        vec![(1, MessageLayout::Bubble, "no soy de Charla", None)]
    );
    assert_eq!(app.selected(), Some(other.id.as_str()));
}

fn message(sequence: i64, role: MessageRole, content: &str) -> ChatMessage {
    ChatMessage {
        id: format!("m{sequence}"),
        conversation_id: "c".into(),
        sequence,
        role,
        content: content.into(),
        status: MessageStatus::Completed,
        model_id: None,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

#[tokio::test]
async fn s2_messages_are_shown_by_sequence_whatever_order_they_arrive_in() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Charla".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let _load = app.update(Message::Open(chat.id.clone()));

    let _ = app.update(Message::MessagesLoaded {
        conversation_id: chat.id.clone(),
        result: Ok(vec![
            message(3, MessageRole::User, "tres"),
            message(1, MessageRole::User, "uno"),
            message(2, MessageRole::Assistant, "dos"),
        ]
        .into()),
    });

    let sequences: Vec<i64> = shown(&app).iter().map(|(sequence, ..)| *sequence).collect();
    assert_eq!(sequences, vec![1, 2, 3]);
}

#[tokio::test]
async fn s2_a_late_load_of_a_conversation_no_longer_open_is_ignored() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let first = core
        .create_conversation(None, "Primera".into(), None)
        .await
        .unwrap();
    let second = core
        .create_conversation(None, "Segunda".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let _ = app.update(Message::Open(first.id.clone()));
    let _ = app.update(Message::Open(second.id.clone()));

    let _ = app.update(Message::MessagesLoaded {
        conversation_id: first.id.clone(),
        result: Ok(vec![message(1, MessageRole::User, "de la primera")].into()),
    });

    assert_eq!(app.chat().unwrap().conversation.id, second.id);
    assert!(shown(&app).is_empty());
}

#[tokio::test]
async fn s2_the_header_shows_the_repo_and_branch() {
    let dir = tempdir().unwrap();
    let repo = tempdir().unwrap();
    let status = Command::new("git")
        .args(["init", "-q", "-b", "feat/api"])
        .current_dir(repo.path())
        .status()
        .unwrap();
    assert!(status.success());
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(
            None,
            "Con repo".into(),
            Some(repo.path().display().to_string()),
        )
        .await
        .unwrap();
    let root = chat
        .repository_path
        .clone()
        .expect("talo-core resolved the repo");

    let mut app = boot(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;

    let open_chat = app.chat().unwrap();
    assert_eq!(open_chat.conversation.title, "Con repo");
    // The temp repo is not under $HOME, so the path is shown as is.
    assert_eq!(
        location(&open_chat.conversation),
        Some(format!("{root} · feat/api"))
    );
}

#[test]
fn s2_a_repo_under_home_is_shown_with_a_tilde() {
    let home = std::env::var("HOME").expect("HOME is set");
    let conversation = Conversation {
        id: "c".into(),
        project_id: None,
        title: "api".into(),
        created_at: String::new(),
        updated_at: String::new(),
        last_provider_id: None,
        last_model_id: None,
        repository_path: Some(format!("{home}/dev/api")),
        branch: Some("main".into()),
        agent_id: None,
        unseen: None,
        pinned_at: None,
        settled_at: None,
        model: None,
        permission: Default::default(),
        terminal: None,
    };
    assert_eq!(location(&conversation), Some("~/dev/api · main".into()));
}

#[tokio::test]
async fn s2_a_conversation_that_cannot_be_loaded_shows_the_error() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Borrada".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;

    let load = app.update(Message::Open(chat.id.clone()));
    core.delete_conversation(chat.id.clone()).await.unwrap();
    run(&mut app, load).await;

    let open_chat = app.chat().unwrap();
    let error = open_chat
        .error
        .as_deref()
        .expect("the panel shows an error");
    assert!(
        error.starts_with("Could not load the messages: "),
        "error: {error}"
    );
    assert!(open_chat.messages.is_empty());
}
