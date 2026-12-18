//! S4/S7: Cmd+N → folder → `Nueva conversación`, through `App::update`, without a window. The
//! native dialog cannot run headless, so tests send its result (`Message::FolderPicked`).

mod common;

use std::path::Path;
use std::process::Command;

use common::{boot, run};
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::widget::text_editor::{Binding, KeyPress, Status};
use talo_app::{App, Message, composer_binding, location, shortcut};
use talo_core::Core;
use tempfile::{TempDir, tempdir};

/// A git repo on branch `main` with one commit.
fn git_repo() -> TempDir {
    let repo = tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(repo.path())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "inicio"]);
    repo
}

async fn pick(app: &mut App, folder: Option<&Path>) {
    let task = app.update(Message::FolderPicked(folder.map(Path::to_path_buf)));
    run(app, task).await;
}

async fn send(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

fn count(app: &App) -> usize {
    let sidebar = app.sidebar();
    sidebar.unassigned.len()
        + sidebar
            .projects
            .iter()
            .map(|entry| entry.conversations.len())
            .sum::<usize>()
}

#[tokio::test]
async fn s4_a_git_repo_creates_nueva_conversacion_in_the_project_of_the_open_conversation() {
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let _other = core.create_project("otro".into(), None).await.unwrap();
    let api = core.create_project("api".into(), None).await.unwrap();
    let existing = core
        .create_conversation(Some(api.id.clone()), "Vieja".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    send(&mut app, Message::Open(existing.id.clone())).await;
    assert_eq!(app.selected_project(), Some(api.id.as_str()));

    pick(&mut app, Some(repo.path())).await;

    assert_eq!(app.notice(), None);
    let chat = &app
        .chat()
        .expect("the new conversation is open")
        .conversation;
    assert_ne!(chat.id, existing.id);
    assert_eq!(chat.title, "Nueva conversación");
    assert_eq!(chat.project_id.as_deref(), Some(api.id.as_str()));
    assert_eq!(chat.branch.as_deref(), Some("main"));
    let root = chat.repository_path.clone().unwrap();
    assert_eq!(
        Path::new(&root).canonicalize().unwrap(),
        repo.path().canonicalize().unwrap()
    );
    assert_eq!(location(chat), Some(format!("{root} · main")));
    let api_entry = app
        .sidebar()
        .projects
        .iter()
        .find(|entry| entry.project.id == api.id)
        .unwrap();
    let titles: Vec<&str> = api_entry
        .conversations
        .iter()
        .map(|conversation| conversation.title.as_str())
        .collect();
    assert_eq!(titles, vec!["Vieja", "Nueva conversación"]);
    let saved = core.list_conversations(Some(api.id.clone())).await.unwrap();
    assert_eq!(saved.len(), 2);
}

#[tokio::test]
async fn s4_the_clicked_project_header_or_no_project_receives_the_conversation() {
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let web = core.create_project("web".into(), None).await.unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;

    // Nothing selected: no project.
    assert_eq!(app.selected_project(), None);
    pick(&mut app, Some(repo.path())).await;
    assert_eq!(app.chat().unwrap().conversation.project_id, None);
    assert_eq!(app.sidebar().unassigned.len(), 1);

    // A click on the project header selects it.
    send(&mut app, Message::SelectProject(Some(web.id.clone()))).await;
    assert_eq!(app.selected_project(), Some(web.id.as_str()));
    pick(&mut app, Some(repo.path())).await;
    assert_eq!(
        app.chat().unwrap().conversation.project_id.as_deref(),
        Some(web.id.as_str())
    );
    assert_eq!(app.sidebar().projects[0].conversations.len(), 1);

    // A click on `Sin proyecto` selects no project again.
    send(&mut app, Message::SelectProject(None)).await;
    pick(&mut app, Some(repo.path())).await;
    assert_eq!(app.chat().unwrap().conversation.project_id, None);
    assert_eq!(app.sidebar().unassigned.len(), 2);
}

#[tokio::test]
async fn s4_a_folder_that_is_not_a_git_repo_shows_talo_core_error_and_creates_nothing() {
    let dir = tempdir().unwrap();
    let plain = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Abierta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    send(&mut app, Message::Open(chat.id.clone())).await;
    // What talo-core itself answers for this folder (it creates nothing either).
    let expected = core
        .create_conversation(None, "x".into(), Some(plain.path().display().to_string()))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        expected.contains("not a git repository"),
        "talo-core said: {expected}"
    );

    pick(&mut app, Some(plain.path())).await;

    assert_eq!(app.notice(), Some(expected.as_str()));
    assert_eq!(count(&app), 1);
    assert_eq!(core.list_conversations(None).await.unwrap().len(), 1);
    assert_eq!(app.chat().unwrap().conversation.id, chat.id);
}

#[tokio::test]
async fn s4_cancelling_the_folder_dialog_changes_nothing() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Abierta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    send(&mut app, Message::Open(chat.id.clone())).await;

    pick(&mut app, None).await;

    assert_eq!(app.notice(), None);
    assert_eq!(count(&app), 1);
    assert_eq!(core.list_conversations(None).await.unwrap().len(), 1);
    assert_eq!(app.chat().unwrap().conversation.id, chat.id);
}

fn cmd_n() -> (Key, key::Physical, Modifiers) {
    (
        Key::Character("n".into()),
        key::Physical::Code(key::Code::KeyN),
        Modifiers::COMMAND,
    )
}

#[test]
fn s4_cmd_n_opens_the_folder_picker_from_anywhere_and_from_the_message_field() {
    let (key, physical_key, modifiers) = cmd_n();
    let pressed = keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key.clone(),
        physical_key,
        location: Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    };
    assert!(matches!(shortcut(pressed), Some(Message::NewConversation)));

    let in_field = KeyPress {
        key: key.clone(),
        modified_key: key.clone(),
        physical_key,
        modifiers,
        text: Some("n".into()),
        status: Status::Focused { is_hovered: false },
    };
    assert!(matches!(
        composer_binding(in_field),
        Some(Binding::Custom(Message::NewConversation))
    ));

    // A plain `n` is not the shortcut.
    let plain = keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key,
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: Some("n".into()),
        repeat: false,
    };
    assert!(shortcut(plain).is_none());

    // Esc still stops the run.
    let escape = keyboard::Event::KeyPressed {
        key: Key::Named(key::Named::Escape),
        modified_key: Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    };
    assert!(matches!(shortcut(escape), Some(Message::Stop)));
}

fn cmd_n_event(modifiers: Modifiers, repeat: bool) -> keyboard::Event {
    let (key, physical_key, _) = cmd_n();
    keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key,
        location: Location::Standard,
        modifiers,
        text: None,
        repeat,
    }
}

#[test]
fn s4_only_plain_cmd_n_without_repeat_is_the_shortcut() {
    assert!(matches!(
        shortcut(cmd_n_event(Modifiers::COMMAND, false)),
        Some(Message::NewConversation)
    ));
    assert!(shortcut(cmd_n_event(Modifiers::COMMAND, true)).is_none());
    for extra in [Modifiers::SHIFT, Modifiers::ALT, Modifiers::CTRL] {
        let modifiers = Modifiers::COMMAND | extra;
        assert!(
            shortcut(cmd_n_event(modifiers, false)).is_none(),
            "{modifiers:?}"
        );
        let (key, physical_key, _) = cmd_n();
        let in_field = KeyPress {
            key: key.clone(),
            modified_key: key,
            physical_key,
            modifiers,
            text: None,
            status: Status::Focused { is_hovered: false },
        };
        assert!(
            !matches!(
                composer_binding(in_field),
                Some(Binding::Custom(Message::NewConversation))
            ),
            "{modifiers:?}"
        );
    }
}

#[tokio::test]
async fn s4_a_second_cmd_n_while_the_picker_is_open_does_nothing() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;

    // The picker task is not run here (it would open the native dialog); only whether one is
    // started is checked.
    let first = app.update(Message::NewConversation);
    assert!(iced_runtime::task::into_stream(first).is_some());
    let second = app.update(Message::NewConversation);
    assert!(iced_runtime::task::into_stream(second).is_none());

    pick(&mut app, None).await;
    let again = app.update(Message::NewConversation);
    assert!(iced_runtime::task::into_stream(again).is_some());
}
