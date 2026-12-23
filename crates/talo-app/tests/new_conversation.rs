//! HU #18 (CA1–CA3, CA5, CA6): `New chat` opens a draft with the welcome screen; nothing is saved
//! until the first send, which needs OpenCode (`tests/agent.rs`). Through `App::update`, without
//! a window. The native dialog cannot run headless, so tests send its result
//! (`Message::FolderPicked`).

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use common::{boot, run};
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::widget::text_editor::{self, Binding, Edit, KeyPress, Status};
use talo_app::{
    App, ComposerAction, Message, NEW_CHAT, NO_REPOSITORY, WELCOME, composer_binding,
    conversation_title, greeting, repository_label, shortcut,
};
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

fn type_text(app: &mut App, value: &str) {
    let _ = app.update(Message::Edit(text_editor::Action::Edit(Edit::Paste(
        Arc::new(value.to_owned()),
    ))));
}

/// Whether `task` does anything (e.g. opens the folder picker); it is not run.
fn starts_something(task: iced::Task<Message>) -> bool {
    iced_runtime::task::into_stream(task).is_some()
}

#[tokio::test]
async fn ca1_new_chat_opens_a_draft_instead_of_the_folder_picker_and_saves_nothing() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Abierta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    send(&mut app, Message::Open(chat.id.clone())).await;
    assert!(app.draft().is_none());

    // The `New chat` row, Cmd+N and the folded sidebar's chat icon all send this message.
    let task = app.update(Message::NewConversation);

    assert!(!starts_something(task), "no folder picker, nothing saved");
    assert!(app.chat().is_none());
    assert_eq!(app.selected(), None);
    assert!(app.draft().is_some());
    assert_eq!(app.repository_label().as_deref(), Some(NO_REPOSITORY));
    assert!(app.composer_enabled());
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: true }
    );
    assert_eq!(core.list_conversations(None).await.unwrap().len(), 1);
    assert_eq!(NEW_CHAT, "New chat");

    // A click on a conversation leaves the draft.
    send(&mut app, Message::Open(chat.id.clone())).await;
    assert!(app.draft().is_none());
    assert_eq!(app.selected(), Some(chat.id.as_str()));
}

fn cmd_n() -> (Key, key::Physical, Modifiers) {
    (
        Key::Character("n".into()),
        key::Physical::Code(key::Code::KeyN),
        Modifiers::COMMAND,
    )
}

#[test]
fn ca1_cmd_n_opens_a_draft_from_anywhere_and_from_the_message_field() {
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
fn ca1_only_plain_cmd_n_without_repeat_is_the_shortcut() {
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
async fn ca2_the_app_starts_on_a_draft_with_the_greeting_of_the_local_hour() {
    let dir = tempdir().unwrap();
    for (hour, expected) in [
        (0, "Good morning"),
        (11, "Good morning"),
        (12, "Good afternoon"),
        (17, "Good afternoon"),
        (18, "Good evening"),
        (23, "Good evening"),
    ] {
        assert_eq!(greeting(hour), expected, "{hour}h");
        let clock: fn() -> u32 = match hour {
            0 => || 0,
            11 => || 11,
            12 => || 12,
            17 => || 17,
            18 => || 18,
            _ => || 23,
        };
        let app = boot(dir.path().to_path_buf()).await.with_clock(clock);
        assert!(app.chat().is_none());
        assert!(app.draft().is_some(), "the app starts on a draft");
        assert_eq!(app.greeting(), Some(expected), "{hour}h");
    }
    assert_eq!(WELCOME, ["Make room for", "what\u{2019}s next."]);
}

#[tokio::test]
async fn ca2_an_open_conversation_has_no_welcome_and_a_broken_data_dir_no_draft() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Abierta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await.with_clock(|| 9);
    send(&mut app, Message::Open(chat.id)).await;
    assert_eq!(app.greeting(), None);

    let (app, _) = App::without_agent_check(None);
    assert!(app.draft().is_none());
    assert_eq!(app.greeting(), None);
}

/// Since HU #22 the draft keeps its text and its repo, instead of being replaced.
#[tokio::test]
async fn hu22_ca3_ca4_leaving_a_draft_saves_nothing_and_new_chat_goes_back_to_it() {
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Abierta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    pick(&mut app, Some(repo.path())).await;
    type_text(&mut app, "borrador sin enviar");
    let label = app.repository_label();

    // On the draft, Cmd+N changes nothing.
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.composer_text(), "borrador sin enviar");
    assert_eq!(app.repository_label(), label);

    // Leaving it for a conversation saves nothing and does not carry its text along.
    send(&mut app, Message::Open(chat.id.clone())).await;
    assert!(app.draft().is_none());
    assert_eq!(app.repository_label(), None);
    assert_eq!(app.composer_text().trim(), "");
    let saved = core.list_conversations(None).await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, chat.id);

    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.composer_text().trim(), "borrador sin enviar");
    assert_eq!(app.repository_label(), label);
}

#[tokio::test]
async fn hu22_ca3_each_conversation_keeps_its_unsent_text() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut ids = Vec::new();
    for title in ["A", "B"] {
        let chat = core.create_conversation(None, title.into(), None).await;
        ids.push(chat.unwrap().id);
    }
    let mut app = boot(dir.path().to_path_buf()).await;

    send(&mut app, Message::Open(ids[0].clone())).await;
    type_text(&mut app, "para A\ncon dos líneas");
    send(&mut app, Message::Open(ids[1].clone())).await;
    assert_eq!(app.composer_text().trim(), "");
    type_text(&mut app, "para B");
    send(&mut app, Message::Open(ids[0].clone())).await;
    assert_eq!(app.composer_text().trim(), "para A\ncon dos líneas");
    // Opening the open conversation keeps it too.
    send(&mut app, Message::Open(ids[0].clone())).await;
    assert_eq!(app.composer_text().trim(), "para A\ncon dos líneas");
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.composer_text().trim(), "");
    send(&mut app, Message::Open(ids[1].clone())).await;
    assert_eq!(app.composer_text().trim(), "para B");
}

#[tokio::test]
async fn hu22_ca5_a_failed_creation_gives_the_text_back_to_the_draft_not_to_the_open_chat() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Abierta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    send(&mut app, Message::SelectProject(Some("no-es-un-id".into()))).await;
    type_text(&mut app, "hola");
    let creating = app.update(Message::Send);
    send(&mut app, Message::Open(chat.id.clone())).await;

    run(&mut app, creating).await;

    assert_eq!(app.selected(), Some(chat.id.as_str()));
    assert_eq!(app.composer_text().trim(), "");
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.composer_text().trim(), "hola");
}

#[tokio::test]
async fn hu22_ca3_text_typed_while_a_draft_is_created_goes_to_its_conversation() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let other = core
        .create_conversation(None, "Otra".into(), None)
        .await
        .unwrap();
    for leaves in [false, true] {
        let mut app = boot(dir.path().to_path_buf()).await;
        type_text(&mut app, "primero");
        let _creating = app.update(Message::Send);
        type_text(&mut app, "segundo");
        if leaves {
            send(&mut app, Message::Open(other.id.clone())).await;
            type_text(&mut app, "de la otra");
        }
        let created = core
            .create_conversation(None, "primero".into(), None)
            .await
            .unwrap();
        // The run it starts is not driven: it would need OpenCode.
        let _run = app.update(Message::ConversationCreated(Ok(created)));

        assert_eq!(app.composer_text().trim(), "segundo", "leaves: {leaves}");
        if leaves {
            send(&mut app, Message::Open(other.id.clone())).await;
            assert_eq!(app.composer_text().trim(), "de la otra");
        }
        send(&mut app, Message::NewConversation).await;
        assert_eq!(app.composer_text().trim(), "");
    }
}

#[tokio::test]
async fn hu22_ca5_a_folder_that_is_not_a_repo_does_not_show_its_error_in_another_chat() {
    let dir = tempdir().unwrap();
    let plain = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Abierta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let resolving = app.update(Message::FolderPicked(Some(plain.path().to_path_buf())));
    send(&mut app, Message::Open(chat.id)).await;

    run(&mut app, resolving).await;

    assert_eq!(app.notice(), None);
}

#[tokio::test]
async fn hu22_ca7_an_untouched_draft_suggests_the_last_used_repository_until_it_is_removed() {
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let path = repo.path().display().to_string();
    let with_repo = core
        .create_conversation(None, "Con repo".into(), Some(path))
        .await
        .unwrap();
    let plain = core
        .create_conversation(None, "Sin repo".into(), None)
        .await
        .unwrap();
    // The suggestion shows the branch of now, not the one saved in the conversation.
    let switched = Command::new("git")
        .args(["switch", "-q", "-c", "otra"])
        .current_dir(repo.path())
        .status()
        .unwrap();
    assert!(switched.success());
    let expected = format!("{} · otra", with_repo.repository_path.unwrap());

    // At startup and with `New chat`.
    let mut app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.repository_label(), Some(expected.clone()));
    send(&mut app, Message::Open(plain.id.clone())).await;
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.repository_label(), Some(expected));

    // Removed, it stays removed in this draft.
    send(&mut app, Message::ClearRepository).await;
    assert_eq!(app.repository_label().as_deref(), Some(NO_REPOSITORY));
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.repository_label().as_deref(), Some(NO_REPOSITORY));
    assert!(app.draft().unwrap().repository.is_none());
}

#[tokio::test]
async fn hu22_ca7_a_late_suggestion_does_not_replace_a_choice() {
    let dir = tempdir().unwrap();
    let (last, chosen) = (git_repo(), git_repo());
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let path = last.path().display().to_string();
    core.create_conversation(None, "Con repo".into(), Some(path))
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let suggestion = app.update(Message::NewConversation);
    assert!(app.draft().is_some());
    pick(&mut app, Some(chosen.path())).await;
    let label = app.repository_label();

    run(&mut app, suggestion).await;

    assert_eq!(app.repository_label(), label);
    let shown = &app.draft().unwrap().repository.as_ref().unwrap().path;
    assert_eq!(
        Path::new(shown).canonicalize().unwrap(),
        chosen.path().canonicalize().unwrap()
    );
}

#[tokio::test]
async fn hu22_ca7_a_last_repository_that_is_gone_leaves_the_draft_without_one_and_no_error() {
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let path = repo.path().display().to_string();
    core.create_conversation(None, "Con repo".into(), Some(path))
        .await
        .unwrap();
    drop(repo);

    let app = boot(dir.path().to_path_buf()).await;

    assert_eq!(app.repository_label().as_deref(), Some(NO_REPOSITORY));
    assert_eq!(app.notice(), None);
    assert!(app.composer_enabled());
}

#[tokio::test]
async fn ca3_an_empty_message_in_a_draft_is_not_sent() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;

    type_text(&mut app, "   ");
    let task = app.update(Message::Send);

    assert!(!starts_something(task));
    assert!(app.draft().is_some());
    assert_eq!(app.composer_text(), "   ");
    assert!(core.list_conversations(None).await.unwrap().is_empty());
}

#[test]
fn ca4_the_title_is_the_first_line_trimmed_and_cut_at_72_characters() {
    assert_eq!(
        conversation_title("  Armá un README\ncon ejemplos"),
        "Armá un README"
    );
    let long = "a".repeat(100);
    assert_eq!(conversation_title(&long), "a".repeat(72));
    let accented = "á".repeat(100);
    assert_eq!(conversation_title(&accented), "á".repeat(72));
    assert_eq!(conversation_title("   "), "New chat");
    assert_eq!(conversation_title("  \nsegunda"), "New chat");
}

#[tokio::test]
async fn ca5_a_git_repo_shows_its_path_and_branch_in_the_draft() {
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let mut app = boot(dir.path().to_path_buf()).await;

    // The control opens the picker; a second click while it is open does nothing.
    assert!(starts_something(app.update(Message::PickRepository)));
    assert!(!starts_something(app.update(Message::PickRepository)));
    pick(&mut app, Some(repo.path())).await;

    assert_eq!(app.notice(), None);
    let chosen = app.draft().unwrap().repository.clone().unwrap();
    assert_eq!(
        Path::new(&chosen.path).canonicalize().unwrap(),
        repo.path().canonicalize().unwrap()
    );
    assert_eq!(chosen.branch, "main");
    // The temp repo is not under $HOME, so the path is shown as is.
    assert_eq!(
        app.repository_label(),
        Some(format!("{} · main", chosen.path))
    );
    // The picker closed, so the control opens it again.
    assert!(starts_something(app.update(Message::PickRepository)));
}

#[test]
fn ca5_a_repo_under_home_is_shown_with_a_tilde() {
    let home = std::env::var("HOME").expect("HOME is set");
    assert_eq!(
        repository_label(&format!("{home}/dev/api"), Some("main")),
        "~/dev/api · main"
    );
}

#[tokio::test]
async fn ca5_a_folder_that_is_not_a_git_repo_shows_talo_core_error_and_leaves_no_repo() {
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let plain = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    // What talo-core itself answers for this folder.
    let expected = core
        .create_conversation(None, "x".into(), Some(plain.path().display().to_string()))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        expected.contains("not a git repository"),
        "talo-core said: {expected}"
    );
    pick(&mut app, Some(repo.path())).await;
    assert!(app.draft().unwrap().repository.is_some());

    pick(&mut app, Some(plain.path())).await;

    assert_eq!(app.notice(), Some(expected.as_str()));
    assert!(app.draft().unwrap().repository.is_none());
    assert_eq!(app.repository_label().as_deref(), Some(NO_REPOSITORY));
    assert!(core.list_conversations(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn ca5_cancelling_the_folder_dialog_changes_nothing() {
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    pick(&mut app, Some(repo.path())).await;
    let before = app.repository_label();

    let _ = app.update(Message::PickRepository);
    pick(&mut app, None).await;

    assert_eq!(app.notice(), None);
    assert_eq!(app.repository_label(), before);
    assert!(app.draft().unwrap().repository.is_some());
    assert!(core.list_conversations(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn ca6_a_failed_creation_shows_the_error_gives_the_text_back_and_keeps_the_draft() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    // A project id talo-core rejects makes `create_conversation` fail.
    let error = core
        .create_conversation(Some("no-es-un-id".into()), "x".into(), None)
        .await
        .unwrap_err()
        .to_string();
    send(&mut app, Message::SelectProject(Some("no-es-un-id".into()))).await;

    type_text(&mut app, "hola");
    send(&mut app, Message::Send).await;

    assert_eq!(
        app.notice(),
        Some(format!("No se pudo crear la conversación: {error}").as_str())
    );
    assert_eq!(app.composer_text(), "hola");
    assert!(app.draft().is_some());
    assert!(app.chat().is_none());
    assert!(!app.is_running());
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: true }
    );
    assert!(core.list_conversations(None).await.unwrap().is_empty());
}
