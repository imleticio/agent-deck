use std::process::Command;
use std::sync::Mutex;

use axum::Router;
use axum::response::sse::{Event, Sse};
use axum::routing::{get, post};
use serde_json::json;
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{MessageRole, MessageStatus};
use tempfile::tempdir;
use tokio::sync::broadcast;

#[tokio::test]
async fn initialize_persists_projects_conversations_and_messages_in_data_dir() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    assert_eq!(core.data_dir(), dir.path());

    let project = core
        .create_project("Talo".into(), Some("native".into()))
        .await
        .unwrap();
    let chat = core
        .create_conversation(Some(project.id.clone()), "First".into(), None)
        .await
        .unwrap();
    assert_eq!(chat.repository_path, None);
    assert_eq!(chat.branch, None);
    let message = core
        .create_message(
            chat.id.clone(),
            MessageRole::User,
            "hello".into(),
            MessageStatus::Completed,
        )
        .await
        .unwrap();

    // A clone shares the same storage, and a fresh Core reopens the same data.
    let reopened = Core::initialize(dir.path().to_path_buf()).unwrap();
    let projects = reopened.list_projects().await.unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].name, "Talo");
    let chats = core
        .clone()
        .list_conversations(Some(project.id.clone()))
        .await
        .unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].id, chat.id);
    let messages = reopened.list_messages(chat.id.clone()).await.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].id, message.id);
    assert_eq!(messages[0].content, "hello");
}

#[tokio::test]
async fn project_and_conversation_lifecycle_matches_persistence_commands() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();

    let project = core.create_project("Old".into(), None).await.unwrap();
    let updated = core
        .update_project(project.id.clone(), "New".into(), Some("desc".into()))
        .await
        .unwrap();
    assert_eq!(updated.name, "New");
    assert_eq!(
        core.get_project(project.id.clone()).await.unwrap().name,
        "New"
    );

    let chat = core
        .create_conversation(None, "Chat".into(), None)
        .await
        .unwrap();
    let renamed = core
        .rename_conversation(chat.id.clone(), "Renamed".into())
        .await
        .unwrap();
    assert_eq!(renamed.title, "Renamed");
    assert_eq!(
        core.get_conversation(chat.id.clone()).await.unwrap().title,
        "Renamed"
    );

    let message = core
        .create_message(
            chat.id.clone(),
            MessageRole::Assistant,
            "partial".into(),
            MessageStatus::Streaming,
        )
        .await
        .unwrap();
    let message = core
        .update_message(message.id.clone(), "done".into(), MessageStatus::Completed)
        .await
        .unwrap();
    assert_eq!(message.content, "done");
    assert_eq!(message.status, MessageStatus::Completed);

    core.delete_conversation(chat.id.clone()).await.unwrap();
    assert!(core.get_conversation(chat.id.clone()).await.is_err());
    core.delete_project(project.id.clone()).await.unwrap();
    assert!(core.list_projects().await.unwrap().is_empty());
}

#[tokio::test]
async fn create_conversation_resolves_repository_root_and_branch() {
    let dir = tempdir().unwrap();
    let repo = tempdir().unwrap();
    let status = Command::new("git")
        .args(["init", "-q", "-b", "feat/core"])
        .current_dir(repo.path())
        .status()
        .unwrap();
    assert!(status.success());
    let nested = repo.path().join("nested");
    std::fs::create_dir(&nested).unwrap();

    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(
            None,
            "Repo chat".into(),
            Some(nested.to_string_lossy().into_owned()),
        )
        .await
        .unwrap();

    let root = std::fs::canonicalize(repo.path()).unwrap();
    assert_eq!(
        chat.repository_path.as_deref().map(std::path::Path::new),
        Some(root.as_path())
    );
    assert_eq!(chat.branch.as_deref(), Some("feat/core"));
}

#[tokio::test]
async fn create_conversation_rejects_missing_repository_without_storing() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let missing = dir.path().join("does-not-exist");

    let error = core
        .create_conversation(
            None,
            "Orphan".into(),
            Some(missing.to_string_lossy().into_owned()),
        )
        .await
        .unwrap_err();

    assert_eq!(error.kind, "git");
    assert_eq!(
        error.message,
        "The repository folder is no longer available."
    );
    assert!(core.list_conversations(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn recover_interrupted_message_completes_message_interrupted_by_restart() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Recover".into(), None)
        .await
        .unwrap();
    let message = core
        .create_message(
            chat.id.clone(),
            MessageRole::Assistant,
            "partial".into(),
            MessageStatus::Streaming,
        )
        .await
        .unwrap();
    drop(core);

    // Reopening marks the streaming message as interrupted, which is what recovery accepts.
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let interrupted = core.list_messages(chat.id.clone()).await.unwrap();
    assert_eq!(interrupted[0].content, "partial");
    assert_eq!(interrupted[0].status, MessageStatus::Interrupted);
    assert_eq!(
        core.recover_interrupted_message(message.id.clone(), String::new())
            .await
            .unwrap_err()
            .kind,
        "validation"
    );

    let recovered = core
        .recover_interrupted_message(message.id.clone(), "Final".into())
        .await
        .unwrap();

    assert_eq!(recovered.id, message.id);
    assert_eq!(recovered.content, "Final");
    assert_eq!(recovered.status, MessageStatus::Completed);
    let stored = core.list_messages(chat.id).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].content, "Final");
    assert_eq!(stored[0].status, MessageStatus::Completed);
}

/// Minimal fake OpenCode server: one session whose prompt streams a text reply and goes idle.
async fn fake_opencode() -> (String, tokio::task::JoinHandle<()>) {
    let (events, _) = broadcast::channel::<String>(16);
    let prompt_events = events.clone();
    let router = Router::new()
        .route(
            "/global/health",
            get(|| async { axum::Json(json!({"healthy": true, "version": "test"})) }),
        )
        .route(
            "/session",
            post(|| async { axum::Json(json!({"id": "ses_core"})) }),
        )
        .route(
            "/session/{id}",
            get(|axum::extract::Path(id): axum::extract::Path<String>| async move {
                axum::Json(json!({"id": id}))
            }),
        )
        .route(
            "/session/{id}/prompt_async",
            post(move || async move {
                let info = json!({"id":"msg_core","sessionID":"ses_core","role":"assistant"});
                for event in [
                    json!({"type":"message.updated","properties":{"info":info}}),
                    json!({"type":"message.part.delta","properties":{"sessionID":"ses_core","messageID":"msg_core","partID":"part_1","field":"text","delta":"Hi"}}),
                    json!({"type":"message.part.updated","properties":{"part":{"id":"part_1","sessionID":"ses_core","messageID":"msg_core","type":"text","text":"Hi from core"}}}),
                    json!({"type":"session.idle","properties":{"sessionID":"ses_core"}}),
                ] {
                    let _ = prompt_events.send(event.to_string());
                }
                axum::http::StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/event",
            get(move || {
                let mut receiver = events.subscribe();
                async move {
                    Sse::new(async_stream::stream! {
                        yield Ok::<_, std::convert::Infallible>(Event::default().data(json!({"type":"server.connected","properties":{}}).to_string()));
                        while let Ok(event) = receiver.recv().await {
                            yield Ok(Event::default().data(event));
                        }
                    })
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (url, task)
}

#[tokio::test]
async fn agents_deliver_notifications_to_callback_and_are_shared_by_clones() {
    let (url, server) = fake_opencode().await;
    // SAFETY: Rust's std serializes environment access, and this is the only test in this binary
    // that talks to OpenCode; the other tests never reach the endpoint the adapter reads here.
    unsafe {
        std::env::set_var("TALO_OPENCODE_ENDPOINT", &url);
        std::env::set_var("TALO_AGENT", "opencode");
    }
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let clone = core.clone();
    assert!(std::ptr::eq(core.agents(), clone.agents()));

    let chat = core
        .create_conversation(None, "Agent".into(), None)
        .await
        .unwrap();
    let session = core.agents().create_session(chat.id.clone()).await.unwrap();
    assert_eq!(session.external_id, "ses_core");

    let notifications = Mutex::new(Vec::new());
    let reply = clone
        .agents()
        .send_with_context(chat.id.clone(), "hello".into(), None, None, |update| {
            notifications.lock().unwrap().push(update);
        })
        .await
        .unwrap();
    let notifications = notifications.into_inner().unwrap();

    assert_eq!(reply.content, "Hi from core");
    assert_eq!(reply.status, MessageStatus::Completed);
    assert!(!notifications.is_empty());
    assert!(
        notifications
            .iter()
            .all(|update| update.conversation_id == chat.id && update.message_id == reply.id)
    );
    assert!(
        notifications
            .iter()
            .any(|update| matches!(&update.event, AgentEvent::Delta { text } if text == "Hi"))
    );
    assert!(matches!(
        notifications.last().unwrap().event,
        AgentEvent::Completed
    ));
    let messages = core.list_messages(chat.id).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].content, "hello");
    assert_eq!(messages[1].content, "Hi from core");
    server.abort();
}

#[tokio::test]
async fn save_chat_background_stores_image_under_data_dir() {
    let dir = tempdir().unwrap();
    let source_dir = tempdir().unwrap();
    let source = source_dir.path().join("haze.gif");
    std::fs::write(&source, b"GIF89a-rest").unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();

    let saved = std::path::PathBuf::from(core.save_chat_background(source).await.unwrap());

    assert_eq!(
        saved.parent(),
        Some(dir.path().join("backgrounds").as_path())
    );
    assert_eq!(std::fs::read(saved).unwrap(), b"GIF89a-rest");
}

#[test]
fn default_data_dir_uses_the_desktop_app_identifier() {
    let path = talo_core::default_data_dir().unwrap();
    assert!(path.ends_with("app.talo.desktop"));
    assert_eq!(path.parent(), dirs::data_dir().as_deref());
}
