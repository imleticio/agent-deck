//! HU #37 CA5, CA6 and CA7: what the menu's items are and what they do in the app. The menu bar
//! itself is in `menu_bar.rs`.

mod common;

use std::fs;

use common::claude::{chats, finish, open, start, type_text};
use common::{boot, run};
use iced::Size;
use iced::keyboard::{self, Modifiers, key};
use talo_app::glass::Backdrop;
use talo_app::menu::{Item, Key, MENUS, VERSION};
use talo_app::{
    App, Message, Screen, background, close_dialog, composer_binding, delete_dialog, shortcut,
    window_settings,
};
use tempfile::tempdir;

async fn choose(app: &mut App, item: Item) {
    let task = app.update(item.message().expect("the app does it"));
    run(app, task).await;
}

fn comma(repeat: bool) -> keyboard::Event {
    let key = keyboard::Key::Character(",".into());
    keyboard::Event::KeyPressed {
        modified_key: key.clone(),
        key,
        physical_key: key::Physical::Code(key::Code::Comma),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::COMMAND,
        text: None,
        repeat,
    }
}

#[test]
fn ca5_the_menus_their_items_and_their_keys() {
    let written: Vec<(&str, Vec<String>)> = MENUS
        .iter()
        .map(|(title, items)| {
            let item = |item: Item| match item.key() {
                Some(Key { letter, option }) => {
                    let option = if option { "Option+" } else { "" };
                    format!("{} | {option}Cmd+{letter}", item.label())
                }
                None => item.label().to_owned(),
            };
            let line = |it: &Option<Item>| it.map_or("-".to_owned(), item);
            (*title, items.iter().map(line).collect())
        })
        .collect();
    let expected: [(&str, &[&str]); 4] = [
        (
            "Talo",
            &[
                "About Talo",
                "-",
                "Settings… | Cmd+,",
                "-",
                "Hide Talo | Cmd+h",
                "Hide Others | Option+Cmd+h",
                "Show All",
                "-",
                "Quit Talo | Cmd+q",
            ],
        ),
        ("File", &["New Thread | Cmd+n", "Add Project… | Cmd+o", "Close Window"]),
        (
            "View",
            &[
                "Toggle Sidebar | Cmd+b",
                "Toggle Terminal | Cmd+j",
                "Toggle Side Panel | Option+Cmd+b",
            ],
        ),
        ("Window", &["Minimize | Cmd+m", "Zoom"]),
    ];
    assert_eq!(written.len(), expected.len());
    for ((title, items), (expected_title, expected_items)) in written.iter().zip(expected) {
        assert_eq!(*title, expected_title);
        assert_eq!(items, expected_items);
    }
}

#[test]
fn ca2_about_shows_the_version_of_cargo_toml() {
    let manifest = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    assert!(manifest.contains(&format!("\nversion = \"{VERSION}\"\n")));
}

#[tokio::test]
async fn ca5_settings_does_what_its_button_does() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    choose(&mut app, Item::Settings).await;
    assert_eq!(app.screen(), Screen::Settings);
    choose(&mut app, Item::Settings).await;
    assert_eq!(app.screen(), Screen::Chat);
    // Its key, if the menu did not take it.
    assert!(matches!(
        shortcut(comma(false)),
        Some(Message::ToggleSettings)
    ));
    assert!(shortcut(comma(true)).is_none());
}

#[tokio::test]
async fn ca5_the_other_items_do_what_their_shortcuts_do() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    choose(&mut app, Item::ToggleSidebar).await;
    assert_eq!(app.sidebar_width(), None);
    choose(&mut app, Item::ToggleSidebar).await;
    assert!(app.sidebar_width().is_some());

    // Its task goes on while the shell runs.
    let _shell = app.update(Item::ToggleTerminal.message().unwrap());
    assert!(app.terminal(&ids[0]).unwrap().is_focused());
    // With the terminal focused too.
    choose(&mut app, Item::Settings).await;
    assert_eq!(app.screen(), Screen::Settings);
    choose(&mut app, Item::NewThread).await;
    assert_eq!(app.screen(), Screen::Chat);
    assert!(app.draft().is_some());
}

#[tokio::test]
async fn ca5_with_a_question_open_the_items_do_nothing_behind_it() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let sidebar = app.sidebar_width();
    let _ = app.update(Message::Delete(delete_dialog::Event::Ask));
    assert!(app.delete_question().is_some());
    for item in [
        Item::Settings,
        Item::NewThread,
        Item::ToggleSidebar,
        Item::ToggleTerminal,
    ] {
        choose(&mut app, item).await;
    }
    assert!(app.delete_question().is_some());
    assert_eq!(app.screen(), Screen::Chat);
    assert_eq!(app.selected(), Some(ids[0].as_str()));
    assert_eq!(app.sidebar_width(), sidebar);
    assert!(!app.terminal_visible());
}

/// The slider moved and was not released: the value is not written yet.
#[tokio::test]
async fn ca6_quit_writes_the_pending_preference_before_the_exit() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let value = background::load(dir.path()).empty_opacity ^ 1;
    let _ = app.update(Message::EmptyOpacity(value));
    assert_ne!(background::load(dir.path()).empty_opacity, value);

    let write = app.update(Item::Quit.message().unwrap());
    assert!(!app.exiting(), "not before it is written");
    run(&mut app, write).await;

    assert!(app.exiting());
    assert_eq!(background::load(dir.path()).empty_opacity, value);
}

#[tokio::test]
async fn ca6_quit_asks_with_an_agent_working_and_cancel_leaves_it_working() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    choose(&mut app, Item::Quit).await;
    let shows = |app: &App| {
        iced_test::simulator(app.view())
            .find(close_dialog::title(1).as_str())
            .is_ok()
    };
    assert!(shows(&app));
    let _ = app.update(Message::CancelClose);
    assert!(!shows(&app) && !app.exiting() && app.is_running());

    finish(&mut app, sending).await;

    assert!(!app.exiting());
    let reply = app.chat().unwrap().messages.last().unwrap();
    assert!(!reply.content.is_empty(), "it went on to its end");
    // Nothing of it stays for the next message.
    type_text(&mut app, "more");
    assert!(app.can_send());
}

#[test]
fn ca7_the_window_opens_at_1100_by_700_and_is_never_under_848_by_560() {
    for backdrop in [Backdrop::Solid, Backdrop::Glass] {
        let window = window_settings(backdrop);
        assert_eq!(window.size, Size::new(1100.0, 700.0));
        assert_eq!(window.min_size, Some(Size::new(848.0, 560.0)));
        assert!(!window.exit_on_close_request);
        assert_eq!(window.transparent, backdrop == Backdrop::Glass);
    }
}

#[test]
fn ca5_the_message_field_leaves_the_settings_key_to_the_app() {
    let keyboard::Event::KeyPressed {
        key,
        modified_key,
        physical_key,
        modifiers,
        ..
    } = comma(false)
    else {
        unreachable!()
    };
    let press = iced::widget::text_editor::KeyPress {
        key,
        modified_key,
        physical_key,
        modifiers,
        text: Some(",".into()),
        status: iced::widget::text_editor::Status::Focused { is_hovered: false },
    };
    assert!(matches!(
        composer_binding(press),
        Some(iced::widget::text_editor::Binding::Custom(
            Message::ToggleSettings
        ))
    ));
}
