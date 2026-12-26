//! HU #36 CA1–CA5: settling, undoing and pinning threads, with events given by hand to runs that
//! were never started, or against talo-core's fake `claude`.

mod common;

use std::time::Duration;

use common::claude::{by_section, chats, finish, open, outputs, pull_until, start};
use common::window::Window;
use common::boot;
use iced::Size;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::widget::text_editor::{Binding, KeyPress, Status};
use iced::futures::StreamExt;
use iced_test::selector::id;
use talo_app::by_project::SETTLE_ALL_HERE;
use talo_app::popover::Key as Press;
use talo_app::thread_menu::{Event as Menu, SETTLE_OPEN};
use talo_app::sidebar::{PIN_ROW, SETTLE_ROW, UNPIN_ROW};
use talo_app::organize::{Event, MOVE_TO_ACTIVE, UNDO};
use talo_app::sidebar::ThreadRow;
use talo_app::{App, Message, composer_binding, load_sidebar, shortcut};
use talo_core::Core;
use talo_core::agents::{AgentEvent, Question};
use talo_core::models::Conversation;
use talo_core::services::agent::AgentNotification;
use tempfile::TempDir;

const LOGIN: &str = "Fix the login redirect";
const PRICING: &str = "Update the pricing page";
const SIZE: Size = Size::new(1100.0, 700.0);

/// `<section>: <title> | <state>` of each row, in order.
fn list(app: &App) -> Vec<String> {
    let threads = app.threads();
    let lines = |name: &'static str, rows: &[ThreadRow<'_>]| -> Vec<String> {
        let line = |row: &ThreadRow<'_>| {
            format!("{name}: {} | {}", row.conversation.title, row.label)
        };
        rows.iter().map(line).collect()
    };
    [
        lines("Pinned", &threads.pinned),
        lines("Active", &threads.active),
        lines("Working", &threads.working),
        lines("Settled", &threads.settled),
    ]
    .concat()
}

/// Updates the app and runs what it starts, but the time to undo.
async fn tell(app: &mut App, message: Message) {
    let mut pending = vec![outputs(app.update(message))];
    while let Some(mut messages) = pending.pop() {
        while let Ok(Some(message)) =
            tokio::time::timeout(Duration::from_millis(500), messages.next()).await
        {
            pending.push(outputs(app.update(message)));
        }
    }
}

async fn act(app: &mut App, event: Event) {
    tell(app, Message::Organize(event)).await;
}

async fn restarted(dir: &TempDir) -> App {
    boot(dir.path().to_path_buf()).await
}

/// The thread in the database. Not while its agent works: opening the data interrupts it.
async fn stored(dir: &TempDir, id: &str) -> Conversation {
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    core.get_conversation(id.into()).await.unwrap()
}

fn command(letter: &str, code: key::Code, modifiers: Modifiers) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Character(letter.into()),
        modified_key: Key::Character(letter.into()),
        physical_key: key::Physical::Code(code),
        location: Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    }
}

const COMMAND_SHIFT: Modifiers = Modifiers::COMMAND.union(Modifiers::SHIFT);

fn settle_key() -> keyboard::Event {
    command("s", key::Code::KeyS, COMMAND_SHIFT)
}

fn pin_key() -> keyboard::Event {
    command("p", key::Code::KeyP, COMMAND_SHIFT)
}

/// An event of a run of `id` that nobody started.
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

fn question() -> AgentEvent {
    AgentEvent::Question {
        id: "c".into(),
        questions: vec![Question {
            text: "Which plan?".into(),
            options: Vec::new(),
            multiple: false,
        }],
        subagent: None,
    }
}

#[tokio::test]
async fn ca1_ca2_the_issues_example() {
    let (dir, mut app, ids) = chats(&[PRICING, LOGIN]).await;
    by_section(&mut app).await;
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("Active 2").is_some());
    // The first row is the login one.
    window.press(id(SETTLE_ROW)).await;
    assert!(window.visible("Active 1").is_some());
    assert!(window.visible("Settled 1").is_some());
    assert_eq!(
        list(&window.app),
        [
            "Active: Update the pricing page | now",
            "Settled: Fix the login redirect | now"
        ]
    );
    assert!(window.app.settled_folded());
    assert!(window.visible(LOGIN).is_none());
    let notice = "Settled \"Fix the login redirect\"";
    assert_eq!(window.app.settled_notice().as_deref(), Some(notice));
    assert!(window.visible(notice).is_some());
    assert!(stored(&dir, &ids[1]).await.settled_at.is_some());

    // It opens and folds; a row is one line, and opening it to read does not move it.
    window.press("Settled 1").await;
    let row = window.visible(LOGIN).expect("its row");
    assert!(window.visible(MOVE_TO_ACTIVE).is_some());
    window.click(row.center()).await;
    assert_eq!(window.app.selected(), Some(ids[1].as_str()));
    assert_eq!(window.app.threads().settled.len(), 1);
    window.press("Settled 1").await;
    assert!(window.app.settled_folded());

    window.press(UNDO).await;
    assert!(window.visible("Active 2").is_some());
    assert!(window.visible("Settled 1").is_none());
    assert!(window.visible(UNDO).is_none());
    assert_eq!(
        list(&window.app),
        [
            "Active: Fix the login redirect | now",
            "Active: Update the pricing page | now"
        ]
    );
    assert_eq!(stored(&dir, &ids[1]).await.settled_at, None);
}

#[tokio::test]
async fn ca1_settled_has_the_last_one_settled_first_folded_again_after_a_restart() {
    let (dir, mut app, ids) = chats(&["A", "B", "C"]).await;
    for id in [&ids[2], &ids[0], &ids[1]] {
        act(&mut app, Event::Settle(id.clone())).await;
    }
    act(&mut app, Event::ToggleSettled).await;
    assert!(!app.settled_folded());
    let expected = ["Settled: B | now", "Settled: A | now", "Settled: C | now"];
    assert_eq!(list(&app), expected);
    drop(app);
    let app = restarted(&dir).await;
    assert_eq!(list(&app), expected);
    assert!(app.settled_folded());
}

#[tokio::test]
async fn ca1_cmd_shift_s_settles_the_open_thread_from_the_window_and_the_message_field() {
    let settles = |message: Option<Message>| {
        matches!(message, Some(Message::Organize(Event::SettleOpen)))
    };
    let pins =
        |message: Option<Message>| matches!(message, Some(Message::Organize(Event::PinOpen)));
    assert!(settles(shortcut(settle_key())));
    assert!(settles(shortcut(command("S", key::Code::KeyS, COMMAND_SHIFT))));
    assert!(pins(shortcut(pin_key())));
    for modifiers in [
        Modifiers::COMMAND,
        Modifiers::SHIFT,
        COMMAND_SHIFT | Modifiers::ALT,
        COMMAND_SHIFT | Modifiers::CTRL,
    ] {
        assert!(shortcut(command("s", key::Code::KeyS, modifiers)).is_none());
        assert!(shortcut(command("p", key::Code::KeyP, modifiers)).is_none());
    }
    // The ones there were take no Shift.
    for (letter, code) in [("n", key::Code::KeyN), ("j", key::Code::KeyJ), ("b", key::Code::KeyB)] {
        assert!(shortcut(command(letter, code, Modifiers::COMMAND)).is_some());
        assert!(shortcut(command(letter, code, COMMAND_SHIFT)).is_none());
    }
    let in_field = composer_binding(KeyPress {
        key: Key::Character("s".into()),
        modified_key: Key::Character("S".into()),
        physical_key: key::Physical::Code(key::Code::KeyS),
        modifiers: COMMAND_SHIFT,
        text: Some("s".into()),
        status: Status::Focused { is_hovered: false },
    });
    assert!(matches!(
        in_field,
        Some(Binding::Custom(Message::Organize(Event::SettleOpen)))
    ));

    let (_dir, app, ids) = chats(&["A", "B"]).await;
    let mut window = Window::open(app, SIZE).await;
    // Nothing is open.
    window.key(settle_key()).await;
    assert_eq!(window.app.threads().active.len(), 2);
    window.send(Message::Open(ids[0].clone())).await;
    // Settings is over it.
    window.send(Message::OpenSettings).await;
    window.key(settle_key()).await;
    assert_eq!(window.app.threads().active.len(), 2);
    window.send(Message::CloseSettings).await;
    window.key(settle_key()).await;
    assert_eq!(list(&window.app), ["Active: B | now", "Settled: A | now"]);
    // It is still open, and settling it again changes nothing.
    assert_eq!(window.app.selected(), Some(ids[0].as_str()));
    window.press(UNDO).await;
    window.key(settle_key()).await;
    window.key(settle_key()).await;
    assert_eq!(window.app.threads().settled.len(), 1);
}

#[tokio::test]
async fn ca1_ca2_a_result_not_seen_and_a_pin_come_back_with_undo_and_are_gone_without_it() {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "muere");
    finish(&mut app, sending).await;
    act(&mut app, Event::Pin(ids[0].clone())).await;
    tell(&mut app, Message::NewConversation).await;
    let failed = "Claude Code ended early (exit status: 3): se rompió algo";
    let before = ["Pinned: A | Failed", "Active: B | now"];
    assert_eq!(list(&app), before);

    act(&mut app, Event::Settle(ids[0].clone())).await;
    let settled = ["Active: B | now", "Settled: A | now"];
    assert_eq!(list(&app), settled);
    assert_eq!(stored(&dir, &ids[0]).await.unseen, None);
    act(&mut app, Event::Undo).await;
    assert_eq!(list(&app), before);
    assert_eq!(app.threads().pinned[0].detail.as_deref(), Some(failed));
    drop(app);
    let mut app = restarted(&dir).await;
    assert_eq!(list(&app), before);

    act(&mut app, Event::Settle(ids[0].clone())).await;
    drop(app);
    let mut app = restarted(&dir).await;
    assert_eq!(list(&app), settled);
    // It was seen, and the pin is lost.
    act(&mut app, Event::MoveToActive(ids[0].clone())).await;
    let back = ["Active: B | now", "Active: A | now"];
    let mut rows = list(&app);
    rows.sort_by_key(|row| back.iter().position(|back| back == row));
    assert_eq!(rows, back);
    drop(app);
    assert!(!list(&restarted(&dir).await).iter().any(|row| row.contains("Failed")));
}

#[tokio::test]
async fn ca2_the_notice_lasts_5_seconds_and_another_one_replaces_it() {
    assert_eq!(talo_app::organize::UNDO_FOR, Duration::from_secs(5));
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    let mut first = outputs(app.update(Message::Organize(Event::Settle(ids[0].clone()))));
    tokio::time::sleep(Duration::from_millis(100)).await;
    act(&mut app, Event::Settle(ids[1].clone())).await;
    let second = Some("Settled \"B\"");
    assert_eq!(app.settled_notice().as_deref(), second);
    // The time of the first one ends: the second one stays.
    let mut ended = 0;
    while let Some(message) = first.next().await {
        ended += usize::from(matches!(message, Message::Organize(Event::UndoEnded(1))));
        let _ = app.update(message);
    }
    assert_eq!(ended, 1);
    assert_eq!(app.settled_notice().as_deref(), second);
    act(&mut app, Event::UndoEnded(2)).await;
    assert_eq!(app.settled_notice(), None);
    // Too late, nothing to undo.
    act(&mut app, Event::Undo).await;
    assert_eq!(app.threads().settled.len(), 2);
}

#[tokio::test]
async fn ca3_what_works_or_waits_for_me_cannot_be_settled() {
    let attention = AgentEvent::Attention {
        id: "q".into(),
        title: "Which plan?".into(),
        detail: None,
    };
    for asks in [None, Some(approval()), Some(attention), Some(question())] {
        let (_dir, mut app, ids) = chats(&["A"]).await;
        open(&mut app, &ids[0]).await;
        drop(start(&mut app, "go"));
        tell(&mut app, event_of(&ids[0], 1, AgentEvent::Started)).await;
        if let Some(event) = asks {
            tell(&mut app, event_of(&ids[0], 2, event)).await;
        }
        let mut window = Window::open(app, SIZE).await;
        let before = list(&window.app);
        assert!(window.visible(id(SETTLE_ROW)).is_none(), "{before:?}");
        assert!(window.visible(id(PIN_ROW)).is_some());
        window.key(settle_key()).await;
        window
            .send(Message::Organize(Event::Settle(ids[0].clone())))
            .await;
        assert_eq!(list(&window.app), before);
        assert_eq!(window.app.settled_notice(), None);
    }
}

#[tokio::test]
async fn ca4_a_message_puts_it_back_also_after_a_restart() {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    act(&mut app, Event::SettleOpen).await;
    let mut sending = start(&mut app, "lento");
    assert_eq!(app.settled_notice(), None, "there is nothing to undo");
    assert!(list(&app).iter().any(|row| row.starts_with("Working: A")));
    for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
        tell(&mut app, message).await;
    }
    tell(&mut app, Message::Stop).await;
    finish(&mut app, sending).await;
    assert_eq!(stored(&dir, &ids[0]).await.settled_at, None);
    assert_eq!(list(&app), ["Active: A | now", "Active: B | now"]);
    drop(app);
    assert_eq!(restarted(&dir).await.threads().settled.len(), 0);
}

/// The write of settling it is still running when a message is sent: the message wins.
#[tokio::test]
async fn ca4_a_message_sent_while_it_is_being_settled_wins() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let settling = outputs(app.update(Message::Organize(Event::SettleOpen)));
    let sending = start(&mut app, "hola");
    finish(&mut app, sending).await;
    assert!(app.is_busy(), "closing waits for it");
    // Only now it is stored that it is settled, then that it is not.
    let mut settling = settling.take(1);
    while let Some(message) = settling.next().await {
        tell(&mut app, message).await;
    }
    assert!(!app.is_busy());
    assert_eq!(app.threads().settled.len(), 0);
    assert_eq!(stored(&dir, &ids[0]).await.settled_at, None);
}

#[tokio::test]
async fn ca4_an_agent_that_asks_puts_it_back() {
    let attention = AgentEvent::Attention {
        id: "q".into(),
        title: "Which plan?".into(),
        detail: None,
    };
    for asks in [attention, approval(), question()] {
        let (dir, mut app, ids) = chats(&["A", "B"]).await;
        act(&mut app, Event::Settle(ids[0].clone())).await;
        assert_eq!(app.threads().settled.len(), 1);
        tell(&mut app, event_of(&ids[0], 1, asks.clone())).await;
        assert!(list(&app)[0].starts_with("Active: A | "), "{asks:?}");
        assert_eq!(app.settled_notice(), None);
        assert_eq!(stored(&dir, &ids[0]).await.settled_at, None);
    }
}

#[tokio::test]
async fn ca4_move_to_active_puts_it_back() {
    let (dir, app, _ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.press(id(SETTLE_ROW)).await;
    // `Active 0` is not there.
    assert!(window.visible("Active 0").is_none());
    window.press("Settled 1").await;
    // It unfolds.
    let now = std::time::Instant::now();
    window.next_frame(now);
    window.next_frame(now + std::time::Duration::from_secs(1));
    window.press(MOVE_TO_ACTIVE).await;
    assert_eq!(list(&window.app), ["Active: A | now"]);
    assert_eq!(window.app.settled_notice(), None);
    let Window { app, .. } = window;
    drop(app);
    assert_eq!(list(&restarted(&dir).await), ["Active: A | now"]);
}

#[tokio::test]
async fn ca5_a_pinned_thread_goes_first_with_any_state_until_it_is_unpinned() {
    let (dir, mut app, ids) = chats(&["A", "B", "C"]).await;
    by_section(&mut app).await;
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("Pinned 0").is_none());
    // The first row is C.
    window.press(id(PIN_ROW)).await;
    assert!(window.visible("Pinned 1").is_some());
    window.send(Message::Open(ids[0].clone())).await;
    window.key(pin_key()).await;
    let rows = ["Pinned: A | now", "Pinned: C | now", "Active: B | now"];
    assert_eq!(list(&window.app), rows);
    let pinned = window.visible("Pinned 2").unwrap().y;
    assert!(pinned < window.visible("Active 1").unwrap().y);
    let app = window.app;
    drop(app);

    let mut app = restarted(&dir).await;
    assert_eq!(list(&app), rows);
    // C works, then asks: it stays, and goes first.
    open(&mut app, &ids[2]).await;
    drop(start(&mut app, "go"));
    tell(&mut app, event_of(&ids[2], 1, AgentEvent::Started)).await;
    assert_eq!(list(&app)[..2], ["Pinned: A | now", "Pinned: C | Working 0s"]);
    tell(&mut app, event_of(&ids[2], 2, approval())).await;
    assert_eq!(list(&app)[..2], ["Pinned: C | Approval", "Pinned: A | now"]);

    // Settling a pinned one takes the pin away; the shortcut unpins too.
    act(&mut app, Event::Settle(ids[0].clone())).await;
    act(&mut app, Event::MoveToActive(ids[0].clone())).await;
    act(&mut app, Event::PinOpen).await;
    assert_eq!(app.threads().pinned.len(), 0);
    assert_eq!(app.threads().active.len(), 3);
    drop(app);
    assert_eq!(restarted(&dir).await.threads().pinned.len(), 0);
}

#[tokio::test]
async fn ca5_unpin_is_in_the_row_and_pinning_a_settled_thread_takes_it_out() {
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.press(id(PIN_ROW)).await;
    assert!(window.visible(id(PIN_ROW)).is_none());
    window.press(id(UNPIN_ROW)).await;
    assert_eq!(list(&window.app), ["Active: A | now"]);
    window.send(Message::Open(ids[0].clone())).await;
    window.key(settle_key()).await;
    window.key(pin_key()).await;
    assert_eq!(list(&window.app), ["Pinned: A | now"]);
    assert_eq!(window.app.settled_notice(), None);
}

/// A list read before a thread was moved does not move it back.
#[tokio::test]
async fn ca5_an_old_list_does_not_undo_what_was_done() {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let old = load_sidebar(core).await;
    act(&mut app, Event::Pin(ids[0].clone())).await;
    act(&mut app, Event::Settle(ids[1].clone())).await;
    let rows = list(&app);
    tell(&mut app, Message::SidebarLoaded(old)).await;
    assert_eq!(list(&app), rows);
}

#[tokio::test]
async fn ca5_what_cannot_be_stored_says_so_and_stays_until_the_app_closes() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    let connection = rusqlite::Connection::open(dir.path().join("talo.db")).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER fails BEFORE UPDATE ON conversations
             BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .unwrap();
    act(&mut app, Event::Pin(ids[0].clone())).await;
    assert_eq!(list(&app), ["Pinned: A | now"]);
    assert_eq!(app.sidebar_error(), Some(talo_app::background::NOT_SAVED));
    assert!(!app.is_busy());
}

/// What ended goes away at once, by project; what somebody has to look at stays.
#[tokio::test]
async fn s20_settle_all_puts_away_what_ended_and_can_be_undone() {
    let (dir, mut app, ids) = chats(&["A", "B", "C", "Failed", "Pinned", "Open"]).await;
    act(&mut app, Event::Pin(ids[4].clone())).await;
    open(&mut app, &ids[3]).await;
    drop(start(&mut app, "go"));
    open(&mut app, &ids[5]).await;
    let failed = Message::Finished { conversation_id: ids[3].clone(), error: Some("no".into()) };
    let _ = app.update(failed);
    let before = list(&app);
    let mut window = Window::open(app, SIZE).await;
    window.press(id(SETTLE_ALL_HERE)).await;
    let mut settled: Vec<_> = window.app.threads().settled.iter().map(|row| row.conversation.title.clone()).collect();
    settled.sort();
    assert_eq!(settled, ["A", "B", "C"]);
    assert_eq!(window.app.settled_notice().as_deref(), Some("Settled 3 threads"));
    assert!(window.visible(id(SETTLE_ALL_HERE)).is_none(), "nothing else ended");
    for id in &ids[..3] {
        assert!(stored(&dir, id).await.settled_at.is_some());
    }
    window.press(UNDO).await;
    assert_eq!(list(&window.app), before);
    assert_eq!(stored(&dir, &ids[0]).await.settled_at, None);
}

#[tokio::test]
async fn s20_the_open_thread_is_settled_and_put_back_from_the_bar() {
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible(id(SETTLE_OPEN)).is_none(), "a new one has nothing to settle");
    window.send(Message::Open(ids[0].clone())).await;
    window.press(id(SETTLE_OPEN)).await;
    assert_eq!(list(&window.app), ["Settled: A | now"]);
    window.press(id(SETTLE_OPEN)).await;
    assert_eq!(list(&window.app), ["Active: A | now"]);
    window.pick("Pin").await;
    assert_eq!(list(&window.app), ["Pinned: A | now"]);
    window.pick("Unpin").await;
    assert_eq!(list(&window.app), ["Active: A | now"]);
}

#[tokio::test]
async fn s20_the_menu_goes_with_the_keyboard_and_closes_with_its_thread() {
    let (_dir, app, ids) = chats(&["A", "B"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    let menu = |event| Message::ThreadMenu(event);
    window.send(menu(Menu::Toggle)).await;
    assert!(window.visible("Rename").is_some());
    window.send(menu(Menu::Key(Press::Escape))).await;
    assert!(window.visible("Rename").is_none());
    window.send(menu(Menu::Toggle)).await;
    window.send(Message::Open(ids[1].clone())).await;
    assert!(window.visible("Rename").is_none());
    window.send(menu(Menu::Toggle)).await;
    // From the first to the last one.
    window.send(menu(Menu::Key(Press::Up))).await;
    window.send(menu(Menu::Key(Press::Enter))).await;
    assert!(window.app.delete_question().is_some());
}
