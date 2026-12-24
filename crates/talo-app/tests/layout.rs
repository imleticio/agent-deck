//! HU #26 CA3–CA6: the flat layout and the adjustable sidebar. The view is laid out headless
//! (`iced_test`), so these check what is on screen and where; the state goes through `App::update`.

mod common;

use std::fs;
use std::path::Path;

use common::{boot, run};
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::widget::text_editor::{Binding, KeyPress, Status};
use iced::{Event, Point, Rectangle, Size, event, mouse, window};
use iced_test::selector::id;
use iced_test::{Simulator, simulator};
use talo_app::{App, Message, Screen, composer_binding, drag_event, shortcut};
use talo_core::Core;
use tempfile::{TempDir, tempdir};

const WINDOW: Size = Size::new(1100.0, 700.0);
/// The macOS window buttons end before this x.
const BUTTONS: f32 = if cfg!(target_os = "macos") { 78.0 } else { 0.0 };

async fn update(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

async fn resize(app: &mut App, width: f32) {
    let size = Size::new(width, WINDOW.height);
    update(app, Message::WindowResized(window::Id::unique(), size)).await;
}

/// Grabs the sidebar's edge, moves it to each of `to` and releases it.
async fn drag(app: &mut App, to: &[f32]) {
    update(app, Message::SidebarGrabbed).await;
    for x in to {
        update(app, Message::SidebarDragged(*x)).await;
    }
    update(app, Message::SidebarReleased).await;
}

fn screen(app: &App) -> Simulator<'_, Message> {
    let size = Size::new(app.window_size().width, WINDOW.height);
    Simulator::with_size(iced::Settings::default(), size, app.view())
}

fn bounds(app: &App, name: &'static str) -> Option<Rectangle> {
    screen(app)
        .find(id(name))
        .ok()
        .map(|target| target.bounds())
}

fn text_at(app: &App, content: &str) -> Option<Rectangle> {
    screen(app).find(content).ok().map(|text| text.bounds())
}

/// A conversation open in a window of [`WINDOW`].
async fn with_thread() -> (TempDir, App) {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Fix the login".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    resize(&mut app, WINDOW.width).await;
    update(&mut app, Message::Open(chat.id)).await;
    (dir, app)
}

#[tokio::test]
async fn ca3_the_chat_fills_everything_right_of_the_sidebar_after_a_1_px_line() {
    let (_dir, app) = with_thread().await;
    let sidebar = bounds(&app, "sidebar").unwrap();
    let main = bounds(&app, "main").unwrap();
    assert_eq!((sidebar.x, sidebar.y), (0.0, 0.0));
    assert_eq!((sidebar.width, sidebar.height), (256.0, WINDOW.height));
    assert_eq!((main.x, main.y), (257.0, 0.0));
    assert_eq!(
        (main.width, main.height),
        (WINDOW.width - 257.0, WINDOW.height)
    );
}

#[tokio::test]
async fn ca3_the_top_bar_is_52_px_and_no_control_is_under_the_window_buttons() {
    let (_dir, mut app) = with_thread().await;
    let bar = bounds(&app, "top-bar").unwrap();
    assert_eq!((bar.y, bar.height), (0.0, 52.0));
    let title = screen(&app)
        .find(|candidate: iced_test::selector::Candidate<'_>| {
            let bounds = candidate.bounds();
            matches!(candidate, iced_test::selector::Candidate::Text { content, .. }
                if content == "Fix the login" && bounds.x > 257.0)
            .then_some(bounds)
        })
        .expect("the thread's title in the top bar");
    assert!(title.y + title.height <= 52.0, "{title:?}");
    let toggle = bounds(&app, "sidebar-toggle").unwrap();
    assert!(
        toggle.x >= BUTTONS && toggle.y + toggle.height <= 52.0,
        "{toggle:?}"
    );

    // Without a sidebar the chat's bar is the one under the window buttons.
    update(&mut app, Message::ToggleSidebar).await;
    let bar = bounds(&app, "top-bar").unwrap();
    assert_eq!((bar.x, bar.width, bar.height), (0.0, WINDOW.width, 52.0));
    let toggle = bounds(&app, "sidebar-toggle").unwrap();
    assert!(
        toggle.x >= BUTTONS && toggle.y + toggle.height <= 52.0,
        "{toggle:?}"
    );
    let title = text_at(&app, "Fix the login").unwrap();
    assert!(title.x >= toggle.x + toggle.width, "{title:?}");
}

#[tokio::test]
async fn ca3_the_top_bar_moves_the_window_but_its_button_does_not() {
    let (_dir, app) = with_thread().await;
    let bar = bounds(&app, "top-bar").unwrap();
    let toggle = bounds(&app, "sidebar-toggle").unwrap();
    let press = |at: Point| {
        let mut screen = screen(&app);
        screen.point_at(at);
        let _ = screen.simulate(iced_test::simulator::click());
        screen.into_messages().collect::<Vec<_>>()
    };
    assert!(matches!(press(bar.center())[..], [Message::DragWindow]));
    assert!(matches!(
        press(Point::new(100.0, 4.0))[..],
        [Message::DragWindow]
    ));
    assert!(matches!(
        press(toggle.center())[..],
        [Message::ToggleSidebar]
    ));
}

#[tokio::test]
async fn ca4_the_edge_is_dragged_between_208_and_the_window_minus_640() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    resize(&mut app, 1100.0).await;
    assert_eq!(app.sidebar_width(), Some(256.0));

    // The edge can be grabbed with the mouse.
    let mut screen = screen(&app);
    screen.point_at(Point::new(257.0, 300.0));
    let _ = screen.simulate(iced_test::simulator::click());
    assert!(matches!(
        screen.into_messages().collect::<Vec<_>>()[..],
        [Message::SidebarGrabbed, Message::SidebarReleased]
    ));

    drag(&mut app, &[270.0, 300.0]).await;
    assert_eq!(app.sidebar_width(), Some(300.0));
    assert_eq!(bounds(&app, "sidebar").unwrap().width, 300.0);
    drag(&mut app, &[600.0]).await;
    assert_eq!(app.sidebar_width(), Some(460.0));
    drag(&mut app, &[208.0]).await;
    assert_eq!(app.sidebar_width(), Some(208.0));
    // A click on the edge without moving changes nothing.
    drag(&mut app, &[]).await;
    assert_eq!(app.sidebar_width(), Some(208.0));
}

#[tokio::test]
async fn ca4_a_smaller_window_takes_from_the_sidebar_down_to_208() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    resize(&mut app, 1100.0).await;
    drag(&mut app, &[400.0]).await;

    resize(&mut app, 940.0).await;
    assert_eq!(app.sidebar_width(), Some(300.0));
    resize(&mut app, 700.0).await;
    assert_eq!(app.sidebar_width(), Some(208.0));
    // Its width comes back with the window.
    resize(&mut app, 1100.0).await;
    assert_eq!(app.sidebar_width(), Some(400.0));
}

#[test]
fn ca4_the_mouse_is_followed_everywhere_while_dragging() {
    let id = window::Id::unique();
    // Also over a widget that takes the event (the terminal).
    for status in [event::Status::Ignored, event::Status::Captured] {
        let moved = Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(312.0, 80.0),
        });
        assert!(matches!(
            drag_event(moved, status, id),
            Some(Message::SidebarDragged(x)) if x == 312.0
        ));
        let released = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        assert!(matches!(
            drag_event(released, status, id),
            Some(Message::SidebarReleased)
        ));
    }
}

#[tokio::test]
async fn ca5_cmd_b_hides_the_whole_sidebar_and_brings_its_width_back_after_a_restart() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    resize(&mut app, 1100.0).await;
    drag(&mut app, &[300.0]).await;
    update(&mut app, Message::ToggleSidebar).await;
    assert_eq!(app.sidebar_width(), None);
    assert_eq!(bounds(&app, "sidebar"), None, "no column of icons");
    assert_eq!(bounds(&app, "main").unwrap().x, 0.0);

    let mut app = boot(dir.path().to_path_buf()).await;
    resize(&mut app, 1100.0).await;
    assert_eq!(app.sidebar_width(), None, "still hidden");
    update(&mut app, Message::ToggleSidebar).await;
    assert_eq!(app.sidebar_width(), Some(300.0));
    let app = boot(dir.path().to_path_buf()).await;
    assert_eq!(
        app.sidebar_width(),
        Some(300.0),
        "shown again after a restart"
    );
}

#[tokio::test]
async fn ca5_releasing_the_edge_under_208_hides_the_sidebar_and_keeps_the_last_valid_width() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    resize(&mut app, 1100.0).await;
    drag(&mut app, &[300.0]).await;

    update(&mut app, Message::SidebarGrabbed).await;
    update(&mut app, Message::SidebarDragged(150.0)).await;
    assert_eq!(
        app.sidebar_width(),
        Some(208.0),
        "not hidden before the release"
    );
    update(&mut app, Message::SidebarReleased).await;
    assert_eq!(app.sidebar_width(), None);
    let mut app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.sidebar_width(), None);
    update(&mut app, Message::ToggleSidebar).await;
    assert_eq!(app.sidebar_width(), Some(300.0));
}

#[tokio::test]
async fn ca5_a_saved_width_that_is_not_valid_is_corrected() {
    for (saved, width) in [
        ("90", 208.0),
        ("\"300\"", 256.0),
        ("310.4", 310.0),
        ("1e9", 460.0),
    ] {
        let dir = tempdir().unwrap();
        let file = Path::new(dir.path()).join("preferences.json");
        fs::write(file, format!(r#"{{"sidebarWidth":{saved}}}"#)).unwrap();
        let mut app = boot(dir.path().to_path_buf()).await;
        resize(&mut app, 1100.0).await;
        assert_eq!(app.sidebar_width(), Some(width), "{saved}");
    }
}

#[test]
fn ca5_plain_cmd_b_works_in_the_window_the_terminal_and_the_message_field() {
    let press = |modifiers, repeat| keyboard::Event::KeyPressed {
        key: Key::Character("b".into()),
        modified_key: Key::Character("b".into()),
        physical_key: key::Physical::Code(key::Code::KeyB),
        location: Location::Standard,
        modifiers,
        text: None,
        repeat,
    };
    // A focused terminal leaves its keys to the window's shortcuts too.
    assert!(matches!(
        shortcut(press(Modifiers::COMMAND, false)),
        Some(Message::ToggleSidebar)
    ));
    assert!(shortcut(press(Modifiers::COMMAND, true)).is_none());
    assert!(shortcut(press(Modifiers::COMMAND | Modifiers::SHIFT, false)).is_none());
    assert!(shortcut(press(Modifiers::empty(), false)).is_none());
    let in_field = KeyPress {
        key: Key::Character("b".into()),
        modified_key: Key::Character("b".into()),
        physical_key: key::Physical::Code(key::Code::KeyB),
        modifiers: Modifiers::COMMAND,
        text: Some("b".into()),
        status: Status::Focused { is_hovered: false },
    };
    assert!(matches!(
        composer_binding(in_field),
        Some(Binding::Custom(Message::ToggleSidebar))
    ));
}

#[tokio::test]
async fn ca6_the_sidebar_has_no_dead_navigation() {
    let (_dir, app) = with_thread().await;
    for gone in ["Chat", "Repository", "Agents", "Threads", "Claude · checking"] {
        assert_eq!(text_at(&app, gone), None, "{gone}");
    }
    for kept in [
        "New thread",
        "No projects yet",
        "Add project…",
        "Fix the login",
        "Settings",
    ] {
        assert!(text_at(&app, kept).is_some(), "{kept}");
    }
    // `Projects` is only the title of the list: a click on it does nothing.
    let mut screen = simulator(app.view());
    screen.click("Projects").unwrap();
    assert_eq!(screen.into_messages().count(), 0);
}

#[tokio::test]
async fn ca6_new_chat_or_a_thread_closes_settings() {
    let (_dir, mut app) = with_thread().await;
    for target in ["New thread", "Fix the login"] {
        update(&mut app, Message::OpenSettings).await;
        assert_eq!(app.screen(), Screen::Settings);
        assert!(text_at(&app, "Haze background").is_some());
        let mut screen = screen(&app);
        screen.click(target).unwrap();
        let messages: Vec<Message> = screen.into_messages().collect();
        for message in messages {
            update(&mut app, message).await;
        }
        assert_eq!(app.screen(), Screen::Chat, "{target}");
    }
}
