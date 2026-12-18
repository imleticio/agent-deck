use std::process::Command;

use talo_core::Core;
use talo_core::models::{MessageRole, MessageStatus};
use tempfile::tempdir;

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
