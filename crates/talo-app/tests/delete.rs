//! HU #36 CA7 and CA8: deleting the open thread, with events given by hand to runs that were never
//! started, or against talo-core's fake `claude`.

mod common;

use common::boot;
use common::claude::{chats, finish, open, outputs, pull_until, start, type_text};
use common::window::Window;
use iced::Size;
use iced::futures::StreamExt;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced_test::selector::id;
use talo_app::thread_menu::MORE;
use talo_app::delete_dialog::{BLOCKED, CANCEL, DELETE, Event, TERMINAL, body, title};
use talo_app::{App, Message, load_sidebar, organize, rename};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::services::agent::AgentNotification;
use tempfile::TempDir;

const LOGIN: &str = "Fix the login redirect";
const QUESTION: &str = "Delete \"Fix the login redirect\"?";
const SIZE: Size = Size::new(1100.0, 700.0);

fn press(named: key::Named, code: key::Code, text: Option<&str>) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: key::Physical::Code(code),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: text.map(Into::into),
        repeat: false,
    }
}

fn enter() -> keyboard::Event {
    press(key::Named::Enter, key::Code::Enter, Some("\r"))
}

fn esc() -> keyboard::Event {
    press(key::Named::Escape, key::Code::Escape, None)
}

fn titles(app: &App) -> Vec<String> {
    let chats = app.sidebar().recent_chats();
    let mut titles: Vec<_> = chats.iter().map(|chat| chat.title.clone()).collect();
    titles.sort();
    titles
}

fn event_of(id: &str, number: u64, event: AgentEvent) -> Message {
    Message::Agent(AgentNotification {
        conversation_id: id.into(),
        message_id: "r".into(),
        number,
        part_id: None,
        event,
    })
}

fn approval() -> AgentEvent {
    AgentEvent::Approval {
        id: "a".into(),
        title: "Run this command?".into(),
        detail: "ls".into(),
        subagent: None,
    }
}

/// The window with the first thread open.
async fn window(titles: &[&str]) -> (TempDir, Window, Vec<String>) {
    let (dir, app, ids) = chats(titles).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    (dir, window, ids)
}

async fn ask(window: &mut Window) {
    window.send(Message::Delete(Event::Ask)).await;
}

async fn confirm(window: &mut Window) {
    window.send(Message::Delete(Event::Confirm)).await;
}

/// The messages stored in all the threads.
fn stored_messages(dir: &TempDir) -> i64 {
    rusqlite::Connection::open(dir.path().join("talo.db"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn ca7_the_question_names_the_thread_and_its_agent() {
    assert_eq!(title(LOGIN), QUESTION);
    assert_eq!(
        body("Claude"),
        "Its messages are deleted from Talo and cannot be recovered. Your files, branches \
         and Claude's own session stay on this Mac."
    );
    assert!(body("OpenCode").contains("and OpenCode's own session stay on this Mac."));
    assert_eq!(TERMINAL, "Its terminal will be closed.");
    assert_eq!(BLOCKED, "Stop the agent before deleting this thread.");
}

#[tokio::test]
async fn ca7_only_the_delete_button_deletes_and_a_new_thread_opens() {
    let (dir, mut app, ids) = chats(&[LOGIN, "Other"]).await;
    for id in [&ids[1], &ids[0]] {
        open(&mut app, id).await;
        let sending = start(&mut app, "hola");
        finish(&mut app, sending).await;
    }
    assert_eq!(stored_messages(&dir), 4);
    type_text(&mut app, "not sent");
    let mut window = Window::open(app, SIZE).await;
    window.pick(DELETE).await;
    assert_eq!(window.app.delete_question().as_deref(), Some(QUESTION));
    assert!(window.visible(QUESTION).is_some());
    assert!(window.visible(body("Claude").as_str()).is_some());
    assert!(window.visible(TERMINAL).is_none());

    // Enter neither deletes nor sends, and the shortcuts of what is behind do nothing.
    window.key(enter()).await;
    for behind in [
        Message::NewConversation,
        Message::ToggleTerminal,
        Message::ToggleSidebar,
        Message::Organize(organize::Event::SettleOpen),
    ] {
        window.send(behind).await;
    }
    assert!(window.app.delete_question().is_some());
    assert_eq!(window.app.selected(), Some(ids[0].as_str()));
    assert!(window.app.terminal(&ids[0]).is_none());
    assert!(window.app.threads().settled.is_empty());
    window.key(esc()).await;
    assert_eq!(window.app.delete_question(), None);
    ask(&mut window).await;
    window.press(CANCEL).await;
    assert_eq!(window.app.delete_question(), None);
    assert_eq!(titles(&window.app), [LOGIN, "Other"]);
    assert_eq!(window.app.composer_text().trim_end(), "not sent");
    assert_eq!(stored_messages(&dir), 4);

    ask(&mut window).await;
    // The one of the question: the one of the top bar is under it.
    let button = window.visible(CANCEL).unwrap();
    let delete = iced::Point::new(button.x + button.width + 50.0, button.center_y());
    window.click(delete).await;
    assert_eq!(window.app.delete_question(), None);
    assert_eq!(titles(&window.app), ["Other"]);
    assert_eq!(window.app.selected(), None);
    assert!(window.app.draft().is_some());
    assert_eq!(window.app.composer_text().trim_end(), "");
    assert!(window.visible(id(MORE)).is_none(), "a draft has nothing to delete");
    assert!(!window.app.is_busy());
    assert_eq!(stored_messages(&dir), 2);

    // The other one is whole, also after a restart.
    let Window { app, .. } = window;
    drop(app);
    let mut app = boot(dir.path().to_path_buf()).await;
    assert_eq!(titles(&app), ["Other"]);
    open(&mut app, &ids[1]).await;
    assert_eq!(app.chat().unwrap().messages.len(), 2);
}

#[tokio::test]
async fn ca7_a_draft_with_text_is_not_lost() {
    let (_dir, mut window, ids) = window(&["A"]).await;
    window.send(Message::NewConversation).await;
    type_text(&mut window.app, "an idea");
    window.send(Message::Open(ids[0].clone())).await;
    ask(&mut window).await;
    confirm(&mut window).await;
    assert_eq!(window.app.composer_text().trim_end(), "an idea");
}

#[tokio::test]
async fn ca8_delete_is_disabled_while_the_agent_works_or_waits() {
    for asks in [None, Some(approval())] {
        let (_dir, mut app, ids) = chats(&["A"]).await;
        open(&mut app, &ids[0]).await;
        assert!(app.can_delete());
        drop(start(&mut app, "go"));
        let _ = app.update(event_of(&ids[0], 1, AgentEvent::Started));
        if let Some(event) = asks {
            let _ = app.update(event_of(&ids[0], 2, event));
        }
        assert!(!app.can_delete());
        let mut window = Window::open(app, SIZE).await;
        window.pick(DELETE).await;
        ask(&mut window).await;
        assert_eq!(window.app.delete_question(), None);
        assert_eq!(titles(&window.app), ["A"]);
    }
}

#[tokio::test]
async fn ca8_an_agent_that_starts_with_the_question_open_blocks_it() {
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    ask(&mut window).await;
    let mut sending = start(&mut window.app, "lento");
    for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
        let _ = window.app.update(message);
    }
    confirm(&mut window).await;
    assert_eq!(window.app.delete_error(), Some(BLOCKED));
    assert!(window.visible(BLOCKED).is_some());
    assert_eq!(titles(&window.app), ["A"]);
    assert!(window.app.is_running());
    // Esc is for the question, then for the agent; and then it can go.
    window.key(esc()).await;
    assert_eq!(window.app.delete_question(), None);
    assert!(window.app.is_running());
    window.key(esc()).await;
    window.finish(sending).await;
    ask(&mut window).await;
    assert_eq!(window.app.delete_error(), None);
    confirm(&mut window).await;
    assert!(titles(&window.app).is_empty());
}

#[tokio::test]
async fn ca8_talo_core_refuses_it_too_when_the_app_does_not_know_yet() {
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    let busy = Event::Deleted {
        conversation_id: ids[0].clone(),
        result: Err(BLOCKED.into()),
    };
    ask(&mut window).await;
    window.send(Message::Delete(busy)).await;
    assert_eq!(window.app.delete_error(), Some(BLOCKED));
    assert_eq!(titles(&window.app), ["A"]);
}

#[tokio::test]
async fn ca8_another_error_shows_and_the_thread_stays() {
    let (dir, mut window, ids) = window(&["A"]).await;
    let connection = rusqlite::Connection::open(dir.path().join("talo.db")).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER fails BEFORE DELETE ON conversations
             BEGIN SELECT RAISE(FAIL, 'no'); END;",
        )
        .unwrap();
    ask(&mut window).await;
    confirm(&mut window).await;
    let error = window.app.delete_error().expect("it says why").to_owned();
    assert!(error.starts_with("Could not delete the thread: "), "{error}");
    assert!(window.visible(error.as_str()).is_some());
    assert_eq!(titles(&window.app), ["A"]);
    assert_eq!(window.app.selected(), Some(ids[0].as_str()));
    // It can be tried again.
    connection.execute_batch("DROP TRIGGER fails").unwrap();
    confirm(&mut window).await;
    assert!(titles(&window.app).is_empty());
}

#[tokio::test]
async fn what_comes_late_of_a_deleted_thread_does_not_bring_it_back() {
    let (dir, mut window, ids) = window(&["A", "B"]).await;
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let old = load_sidebar(core.clone()).await;
    let thread = core.agents().thread(ids[0].clone()).await.unwrap();
    window
        .send(Message::Organize(organize::Event::Settle(ids[0].clone())))
        .await;
    ask(&mut window).await;
    confirm(&mut window).await;
    assert_eq!(window.app.settled_notice(), None, "there is nothing to undo");

    let id = || ids[0].clone();
    let failed = || Some("it failed".to_owned());
    for late in [
        Message::SidebarLoaded(old),
        Message::MessagesLoaded {
            conversation_id: id(),
            result: Ok(thread),
        },
        event_of(&ids[0], 1, AgentEvent::Started),
        event_of(&ids[0], 2, approval()),
        event_of(&ids[0], 3, AgentEvent::Delta { text: "x".into() }),
        Message::Finished {
            conversation_id: id(),
            error: failed(),
        },
        Message::Cancelled {
            conversation_id: id(),
            error: failed(),
        },
        Message::Responded {
            conversation_id: id(),
            request_id: "a".into(),
            error: failed(),
        },
        Message::Rename(rename::Event::Saved {
            conversation_id: id(),
            result: Err("no".into()),
        }),
        Message::Organize(organize::Event::Undo),
        Message::Organize(organize::Event::Pin(id())),
        Message::Open(id()),
    ] {
        let name = format!("{late:?}");
        window.send(late).await;
        assert_eq!(titles(&window.app), ["B"], "{name}");
        assert_eq!(window.app.selected(), None, "{name}");
    }
    // Nothing works, so closing does not ask.
    window
        .send(Message::CloseRequested(iced::window::Id::unique()))
        .await;
    assert!(window.app.exiting());
}

#[tokio::test]
async fn closing_waits_for_the_deletion() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let _ = app.update(Message::Delete(Event::Ask));
    let mut deleting = outputs(app.update(Message::Delete(Event::Confirm)));
    // It is answered: neither twice nor back.
    assert_eq!(outputs(app.update(Message::Delete(Event::Confirm))).count().await, 0);
    let _ = app.update(Message::Escape);
    assert!(app.delete_question().is_some());
    let _ = app.update(Message::CloseRequested(iced::window::Id::unique()));
    assert!(!app.exiting());
    let deleted = deleting.next().await.unwrap();
    let _ = app.update(deleted);
    assert!(app.exiting());
    drop(app);
    assert!(titles(&boot(dir.path().to_path_buf()).await).is_empty());
}
