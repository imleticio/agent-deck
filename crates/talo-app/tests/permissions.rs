//! HU #34: choosing how much the agent of a thread may do without asking, under its message field
//! and in Settings, against the fake `claude` of `common/claude.rs`.

mod common;

use std::path::Path;

use common::claude::{chats, open, outputs, pull_until, send, start};
use common::window::Window;
use common::boot;
use iced::Size;
use iced::futures::StreamExt;
use iced::futures::stream::BoxStream;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use talo_app::choices::{Control, Event, Pick, RULES};
use talo_app::{ANSWER_PAUSE, App, Message, PERMISSION, background};
use talo_core::Core;
use talo_core::agents::PermissionLevel::{self, AcceptEdits, AskFirst, FullAccess};

const SIZE: Size = Size::new(1100.0, 700.0);
const DESCRIPTIONS: [&str; 3] = [
    "Asks before commands and file changes",
    "Edits files in this folder; asks before commands",
    "Runs commands and edits any file without asking",
];

fn press(named: key::Named) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    }
}

fn picked(level: PermissionLevel) -> Message {
    Message::Choices(Event::Pick(Pick::Permission(level)))
}

fn toggle() -> Message {
    Message::Choices(Event::Toggle(Control::Permission))
}

async fn approve(app: &mut App, conversation: &str, request: String) {
    // An answer too close to the last one is not taken.
    tokio::time::sleep(ANSWER_PAUSE).await;
    let answer = Message::Respond {
        conversation_id: conversation.to_owned(),
        request_id: request,
        allow: true,
    };
    send(app, answer).await;
}

/// Approves everything that `run` asks for, and gives it.
async fn finish(app: &mut App, mut run: BoxStream<'static, Message>) -> Vec<String> {
    let mut asked = Vec::new();
    while let Some(message) = run.next().await {
        // The run of a draft starts once its thread is created.
        if matches!(message, Message::ConversationCreated(_)) {
            run = outputs(app.update(message));
            continue;
        }
        send(app, message).await;
        let id = app.selected().unwrap().to_owned();
        for approval in app.approvals(&id) {
            asked.push(approval.detail.clone());
            approve(app, &id, approval.id).await;
        }
    }
    asked
}

/// Sends a message whose agent wants to run a command; whether it was asked.
async fn asks(app: &mut App) -> bool {
    let run = start(app, "permiso");
    !finish(app, run).await.is_empty()
}

fn preferences(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(background::FILE)).unwrap_or_default()
}

#[tokio::test]
async fn ca1_the_control_shows_the_level_and_its_menu_says_what_each_one_does() {
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    window.press("Accept edits".to_owned()).await;
    assert_eq!(window.app.open_menu(), Some(Control::Permission));
    assert_eq!(window.app.menu_options(), ["Ask first", "Accept edits", "Full access"]);
    assert_eq!(window.app.marked_option().as_deref(), Some("Accept edits"));
    for text in DESCRIPTIONS {
        assert!(window.visible(text.to_owned()).is_some(), "{text}");
    }
    assert_eq!(RULES, "Rules in your Claude Code settings still apply.");
    assert!(window.visible(RULES.to_owned()).is_some());

    window.press("Full access".to_owned()).await;
    assert_eq!(window.app.open_menu(), None);
    assert_eq!(window.app.permission(), Some(FullAccess));
    // With the keys too.
    window.press("Full access".to_owned()).await;
    window.key(press(key::Named::ArrowUp)).await;
    window.key(press(key::Named::ArrowUp)).await;
    window.key(press(key::Named::Enter)).await;
    assert_eq!(window.app.permission(), Some(AskFirst));
    assert!(window.visible("Ask first".to_owned()).is_some());
}

#[tokio::test]
async fn ca1_the_whole_menu_is_seen_in_a_small_window() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let mut window = Window::open(app, Size::new(720.0, 480.0)).await;
    window.send(toggle()).await;
    let menu = window.visible(iced::widget::Id::new("menu")).expect("it is seen");
    assert!(menu.x >= 0.0 && menu.x + menu.width <= 720.0, "{menu:?}");
    assert!(menu.y >= 0.0 && menu.y + menu.height <= 480.0, "{menu:?}");
    let note = window.visible(RULES.to_owned()).expect("it is seen");
    assert!(note.y + note.height <= menu.y + menu.height, "{note:?} {menu:?}");
}

#[tokio::test]
async fn ca2_ca3_ca4_what_is_asked_depends_on_the_level_of_the_thread() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    for (level, cards) in [(AskFirst, 2), (AcceptEdits, 1), (FullAccess, 0)] {
        send(&mut app, picked(level)).await;
        let run = start(&mut app, "ejemplo");
        let asked = finish(&mut app, run).await;
        assert_eq!(asked.len(), cards, "{level}: {asked:?}");
        let reply = &app.chat().unwrap().messages.last().unwrap().content;
        assert_eq!(reply, "permitido permitido");
    }
}

#[tokio::test]
async fn ca6_a_change_counts_from_the_next_message_in_that_thread_and_after_a_restart() {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let mut run = start(&mut app, "permiso");
    for message in pull_until(&mut run, |text| text.contains("event: Approval")).await {
        send(&mut app, message).await;
    }
    send(&mut app, picked(FullAccess)).await;
    // Its card still waits.
    let approval = app.approvals(&ids[0]).pop().expect("it still waits");
    assert!(app.is_running());
    approve(&mut app, &ids[0], approval.id).await;
    finish(&mut app, run).await;

    assert!(!asks(&mut app).await);
    open(&mut app, &ids[1]).await;
    assert_eq!(app.permission(), Some(AcceptEdits));
    assert!(asks(&mut app).await);
    drop(app);

    let mut app = boot(dir.path().into()).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(app.permission(), Some(FullAccess));
    assert!(!asks(&mut app).await);
}

#[tokio::test]
async fn ca6_quick_changes_are_stored_in_order_and_an_older_list_does_not_undo_them() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    let old = app.sidebar().clone();
    open(&mut app, &ids[0]).await;
    let first = app.update(picked(FullAccess));
    let second = app.update(picked(AskFirst));
    assert!(app.is_busy(), "closing waits for it");
    // The message goes with what is on screen, whatever is stored.
    assert!(asks(&mut app).await);
    common::run(&mut app, second).await;
    common::run(&mut app, first).await;
    let core = Core::initialize(dir.path().into()).unwrap();
    let stored = core.get_conversation(ids[0].clone()).await.unwrap();
    assert_eq!((stored.permission, stored.model), (AskFirst, None));

    send(&mut app, Message::SidebarLoaded(Ok(old))).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(app.permission(), Some(AskFirst));
}

#[tokio::test]
async fn ca7_settings_chooses_the_level_of_the_threads_created_later() {
    let (dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, Size::new(1100.0, 1200.0)).await;
    assert_eq!(PERMISSION, "Default permission level");
    window.send(Message::OpenSettings).await;
    assert!(window.visible(PERMISSION.to_owned()).is_some());
    assert!(window.visible(DESCRIPTIONS[1].to_owned()).is_some());
    window.send(Message::DefaultPermission(AskFirst)).await;
    assert!(window.visible(DESCRIPTIONS[0].to_owned()).is_some());
    window.send(Message::CloseSettings).await;
    let mut app = window.app;

    assert!(preferences(dir.path()).contains(r#""permissionLevel":"ask_first""#));
    open(&mut app, &ids[0]).await;
    assert_eq!(app.permission(), Some(AcceptEdits));
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.permission(), Some(AskFirst));
    assert!(asks(&mut app).await);
    let made = app.selected().unwrap().to_owned();

    // One picked in the draft is only its own.
    send(&mut app, Message::NewConversation).await;
    send(&mut app, picked(FullAccess)).await;
    assert!(!asks(&mut app).await);
    assert_eq!(app.permission(), Some(FullAccess));
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.permission(), Some(AskFirst));
    // What was created keeps its own.
    send(&mut app, Message::DefaultPermission(FullAccess)).await;
    open(&mut app, &made).await;
    assert_eq!(app.permission(), Some(AskFirst));
    drop(app);

    let app = boot(dir.path().into()).await;
    assert_eq!(app.permission(), Some(FullAccess));
}

#[test]
fn ca7_ca8_a_default_level_that_cannot_be_read_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(background::load(dir.path()).permission, AcceptEdits);
    for (stored, level) in [
        (r#"{"haze":true}"#, AcceptEdits),
        (r#"{"permissionLevel":"full_access"}"#, FullAccess),
        (r#"{"permissionLevel":"plan"}"#, AskFirst),
        (r#"{"permissionLevel":7}"#, AskFirst),
        (r#"{"permissionLevel":null}"#, AskFirst),
        ("{", AskFirst),
        ("", AskFirst),
    ] {
        std::fs::write(background::path(dir.path()), stored).unwrap();
        let read = background::load(dir.path());
        assert_eq!(read.permission, level, "{stored}");
        // What was read stays as it is when something else changes.
        background::save(dir.path(), &read).unwrap();
        assert_eq!(background::load(dir.path()).permission, level, "{stored}");
    }
}

#[tokio::test]
async fn ca8_a_thread_whose_agent_has_no_levels_has_no_control() {
    let (dir, app, ids) = chats(&["A"]).await;
    drop(app);
    let path = dir.path().join("talo.db");
    let connection = rusqlite::Connection::open(path).unwrap();
    connection
        .execute(
            "INSERT INTO external_sessions (id, conversation_id, provider, external_id, created_at)
             VALUES ('s', ?1, 'opencode', 'x', 'a')",
            [&ids[0]],
        )
        .unwrap();
    let mut app = boot(dir.path().into()).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(app.permission(), None);
    send(&mut app, toggle()).await;
    assert_eq!(app.open_menu(), None);
    send(&mut app, picked(FullAccess)).await;
    assert_eq!(app.chat().unwrap().conversation.permission, AcceptEdits);
}
