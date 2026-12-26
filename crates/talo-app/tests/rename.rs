//! HU #36 CA6: renaming the open thread in the top bar, against talo-core's fake `claude`.

mod common;

use common::boot;
use common::claude::{chats, finish, outputs, pull_until, start, type_text};
use common::window::Window;
use iced::Size;
use iced::futures::StreamExt;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced_test::selector::id;
use talo_app::thread_menu::MORE;
use talo_app::rename::{EMPTY, Event, RENAME};
use talo_app::{App, Message, load_sidebar};
use talo_core::Core;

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

fn letter(letter: &str) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Character(letter.into()),
        modified_key: Key::Character(letter.into()),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: Some(letter.into()),
        repeat: false,
    }
}

fn titles(app: &App) -> Vec<&str> {
    let chats = app.sidebar().recent_chats();
    chats.iter().map(|chat| chat.title.as_str()).collect()
}

async fn window(titles: &[&str]) -> (tempfile::TempDir, Window, Vec<String>) {
    let (dir, app, ids) = chats(titles).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    (dir, window, ids)
}

async fn edit(window: &mut Window, text: &str) {
    window
        .send(Message::Rename(Event::Edit(text.into())))
        .await;
}

#[tokio::test]
async fn ca6_enter_saves_the_title_trimmed_without_moving_the_thread() {
    let (dir, mut window, ids) = window(&["Fix it", "Other"]).await;
    assert_eq!(titles(&window.app), ["Other", "Fix it"]);
    window.pick(RENAME).await;
    assert_eq!(window.app.title_field(), Some("Fix it"));
    // The field has the keyboard and all of the title selected.
    for key in [" ", "L", "o", "g", "i", "n", " "] {
        window.key(letter(key)).await;
    }
    assert_eq!(window.app.title_field(), Some(" Login "));
    edit(&mut window, "  Login redirect  ").await;
    window.key(enter()).await;
    assert_eq!(window.app.title_field(), None);
    assert_eq!(window.app.chat().unwrap().conversation.title, "Login redirect");
    assert_eq!(titles(&window.app), ["Other", "Login redirect"]);
    assert!(!window.app.is_busy());
    let Window { app, .. } = window;
    drop(app);
    let app = boot(dir.path().to_path_buf()).await;
    assert_eq!(titles(&app), ["Other", "Login redirect"]);
    assert_eq!(app.sidebar().recent_chats()[1].id, ids[0]);
}

#[tokio::test]
async fn ca6_an_empty_title_says_so_and_is_not_saved() {
    let (_dir, mut window, _ids) = window(&["Fix it"]).await;
    window.pick(RENAME).await;
    for nothing in ["   ", ""] {
        edit(&mut window, nothing).await;
        assert_eq!(window.app.title_error(), None);
        window.key(enter()).await;
        assert_eq!(EMPTY, "The title cannot be empty.");
        assert!(window.visible(EMPTY).is_some());
        assert_eq!(window.app.title_field(), Some(nothing));
        assert_eq!(titles(&window.app), ["Fix it"]);
    }
    // Writing clears it.
    edit(&mut window, "x").await;
    assert!(window.visible(EMPTY).is_none());
    window.key(enter()).await;
    assert_eq!(titles(&window.app), ["x"]);
}

#[tokio::test]
async fn ca6_esc_keeps_the_title_and_does_not_stop_the_agent_which_can_go_on_meanwhile() {
    let (_dir, app, ids) = chats(&["Fix it"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    let mut sending = start(&mut window.app, "lento");
    for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
        let _ = window.app.update(message);
    }
    window.pick(RENAME).await;
    edit(&mut window, "Nope").await;
    // The field takes it.
    window.key(esc()).await;
    assert_eq!(window.app.title_field(), None);
    assert_eq!(titles(&window.app), ["Fix it"]);
    // Also when nothing has the focus.
    let _ = window.app.update(Message::Rename(Event::Start));
    let esc = outputs(window.app.update(Message::Escape));
    assert_eq!(esc.count().await, 0);
    assert_eq!(window.app.title_field(), None);
    assert!(window.app.is_running());

    window.pick(RENAME).await;
    edit(&mut window, "Login redirect").await;
    window.key(enter()).await;
    assert_eq!(titles(&window.app), ["Login redirect"]);
    assert!(window.app.is_running());
    let label = |app: &App| app.threads().working[0].label.clone();
    assert!(label(&window.app).starts_with("Working "));

    // The next Esc is for the agent.
    window.key(self::esc()).await;
    window.finish(sending).await;
    assert!(!window.app.is_running());
}

#[tokio::test]
async fn ca6_opening_something_else_leaves_the_title_as_it_was() {
    let (_dir, mut window, ids) = window(&["A", "B"]).await;
    for leave in [
        Message::Open(ids[1].clone()),
        Message::NewConversation,
        Message::OpenSettings,
    ] {
        window.send(Message::Open(ids[0].clone())).await;
        window.pick(RENAME).await;
        edit(&mut window, "Nope").await;
        window.send(leave).await;
        assert_eq!(window.app.title_field(), None);
        let mut titles = titles(&window.app);
        titles.sort();
        assert_eq!(titles, ["A", "B"]);
    }
    // Neither a draft nor Settings have a thread to rename.
    assert!(window.visible(id(MORE)).is_none());
    window.send(Message::NewConversation).await;
    assert!(window.visible(id(MORE)).is_none());
}

#[tokio::test]
async fn ca6_an_error_shows_and_the_title_stays() {
    let (dir, mut window, _ids) = window(&["A"]).await;
    let connection = rusqlite::Connection::open(dir.path().join("talo.db")).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER fails BEFORE UPDATE ON conversations
             BEGIN SELECT RAISE(FAIL, 'no'); END;",
        )
        .unwrap();
    window.pick(RENAME).await;
    edit(&mut window, "B").await;
    window.key(enter()).await;
    let error = window.app.title_error().expect("it says why");
    assert!(error.starts_with("Could not rename the thread: "), "{error}");
    assert_eq!(window.app.title_field(), Some("B"));
    assert_eq!(titles(&window.app), ["A"]);
}

#[tokio::test]
async fn ca6_closing_waits_for_the_title_and_an_old_list_does_not_bring_the_previous_one_back() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    common::claude::open(&mut app, &ids[0]).await;
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let old = load_sidebar(core).await;
    type_text(&mut app, "typed");
    let _ = app.update(Message::Rename(Event::Start));
    let _ = app.update(Message::Rename(Event::Edit("B".into())));
    let mut saving = outputs(app.update(Message::Rename(Event::Save)));
    // A second Enter does not save it twice, and Esc is too late.
    assert_eq!(outputs(app.update(Message::Rename(Event::Save))).count().await, 0);
    let _ = app.update(Message::Rename(Event::Cancel));
    assert!(app.is_busy());
    let _ = app.update(Message::CloseRequested(iced::window::Id::unique()));
    assert!(!app.exiting());
    let saved = saving.next().await.unwrap();
    let _ = app.update(saved);
    assert!(app.exiting());
    let _ = app.update(Message::SidebarLoaded(old));
    assert_eq!(titles(&app), ["B"]);
    assert_eq!(app.composer_text().trim_end(), "typed");
}

fn command(letter: &str, code: key::Code, modifiers: Modifiers) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Character(letter.into()),
        modified_key: Key::Character(letter.into()),
        physical_key: key::Physical::Code(code),
        location: Location::Standard,
        modifiers,
        text: Some(letter.into()),
        repeat: false,
    }
}

/// `Rename` selects the title: a shortcut that wrote its letter would replace it.
#[tokio::test]
async fn ca6_the_shortcuts_work_in_the_field_and_write_nothing() {
    let (_dir, mut window, _ids) = window(&["A"]).await;
    window.pick(RENAME).await;
    let both = Modifiers::COMMAND | Modifiers::SHIFT;
    for (letter, code, modifiers) in [
        ("b", key::Code::KeyB, Modifiers::COMMAND),
        ("p", key::Code::KeyP, both),
        ("s", key::Code::KeyS, both),
        ("k", key::Code::KeyK, Modifiers::COMMAND),
        // The field's own.
        ("a", key::Code::KeyA, Modifiers::COMMAND),
        ("c", key::Code::KeyC, Modifiers::COMMAND),
    ] {
        window.key(command(letter, code, modifiers)).await;
        assert_eq!(window.app.title_field(), Some("A"), "{letter}");
    }
    assert_eq!(window.app.threads().settled.len(), 1);

    window.key(command("n", key::Code::KeyN, Modifiers::COMMAND)).await;
    assert_eq!(window.app.title_field(), None);
    assert!(window.app.chat().is_none(), "a new thread is open");
}

/// Esc held a moment too long repeats after the field is gone.
#[tokio::test]
async fn ca6_holding_esc_does_not_stop_the_agent() {
    let (_dir, mut window, _ids) = window(&["A"]).await;
    let mut sending = start(&mut window.app, "lento");
    for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
        let _ = window.app.update(message);
    }
    window.pick(RENAME).await;
    window.key(esc()).await;
    assert_eq!(window.app.title_field(), None);
    let mut held = esc();
    if let keyboard::Event::KeyPressed { repeat, .. } = &mut held {
        *repeat = true;
    }
    assert!(talo_app::shortcut(held).is_none());
    assert!(talo_app::shortcut(esc()).is_some());
    let stop = window.app.update(Message::Stop);
    outputs(stop).collect::<Vec<_>>().await;
    finish(&mut window.app, sending).await;
}
