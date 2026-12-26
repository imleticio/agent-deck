//! The side panel (S1, S2, S3, S6): its buttons, its width, its tabs per thread, the launcher and its
//! terminals. The shell is `/bin/sh` in an empty home, as in `terminal.rs`.

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use common::boot;
use common::window::Window;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced_test::selector::id;
use iced::{Point, Rectangle, Size, mouse};
use talo_app::side_panel::{Event, Kind, OPEN_A_VIEW};
use talo_app::{Message, details, shortcut};
use talo_core::Core;
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1280.0, 800.0);

fn env() {
    static ENV: OnceLock<()> = OnceLock::new();
    ENV.get_or_init(|| {
        // SAFETY: set once, before any test of this binary starts a shell or a Core.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("HOME", "/var/empty");
            std::env::remove_var("XDG_CONFIG_HOME");
        }
    });
}

fn repo() -> TempDir {
    let repo = tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git").args(args).current_dir(repo.path()).status().unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&[
        "-c", "user.name=Talo", "-c", "user.email=talo@example.com", "-c", "commit.gpgsign=false",
        "commit", "-q", "--allow-empty", "-m", "first",
    ]);
    repo
}

/// Two threads in `repo`, the first one open in a window.
async fn two_threads(data: &Path, repo: &Path) -> (Window, String, String) {
    env();
    let core = Core::initialize(data.to_owned()).unwrap();
    let path = repo.to_str().unwrap().to_owned();
    let mut ids = Vec::new();
    for title in ["One", "Two"] {
        let new = core.create_conversation(None, title.into(), Some(path.clone())).await.unwrap();
        ids.push(new.id);
    }
    drop(core);
    let app = boot(data.to_owned()).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    let [one, two] = ids.try_into().unwrap();
    (window, one, two)
}

/// Lets what moves get to its place.
async fn rest(window: &mut Window) {
    for _ in 0..100 {
        if !window.moves() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
    panic!("it never rests");
}

/// What moves is at its place.
fn settle(window: &mut Window) {
    let start = std::time::Instant::now();
    window.next_frame(start);
    window.next_frame(start + Duration::from_secs(1));
}

fn panel(window: &mut Window) -> Option<Rectangle> {
    window.visible(id("side-panel"))
}

fn pressed(letter: &str, modifiers: Modifiers) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Character(letter.into()),
        modified_key: Key::Character(letter.into()),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers,
        text: Some(letter.into()),
        repeat: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn s1_the_buttons_open_the_panel_and_go_to_its_bar() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    let before = window.visible(id("side-panel-toggle")).expect("its button is on the bar");
    let details = window.visible(id("details-toggle")).unwrap();
    let terminal = window.visible(id("terminal-toggle")).unwrap();
    assert!(details.x < terminal.x && terminal.x < before.x, "in the order of the image");
    assert!(panel(&mut window).is_none());

    window.click(before.center()).await;
    assert!(window.moves(), "it slides in");
    rest(&mut window).await;
    let place = panel(&mut window).expect("it is open");
    assert_eq!((place.width, place.x + place.width), (540.0, SIZE.width));
    let [details, maximize, terminal, side] =
        ["details-toggle", "side-panel-maximize", "terminal-toggle", "side-panel-toggle"]
            .map(|name| window.visible(id(name)).expect(name));
    assert!(details.x < place.x, "the details are of the chat");
    assert!(place.x < maximize.x && maximize.x < terminal.x && terminal.x < side.x);

    window.click(side.center()).await;
    rest(&mut window).await;
    assert!(panel(&mut window).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn s2_its_edge_is_dragged_between_360_and_70_percent_and_kept() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Toggle)).await;
    rest(&mut window).await;
    let place = panel(&mut window).unwrap();
    let grip = Point::new(place.x + 2.0, 400.0);
    window.mouse(grip, mouse::Event::ButtonPressed(mouse::Button::Left)).await;
    for (x, width) in [(800.0, 480.0), (1200.0, 360.0), (100.0, 663.0)] {
        window.send(Message::SidePanel(Event::Dragged(x))).await;
        assert_eq!(panel(&mut window).unwrap().width, width, "at {x}");
    }
    window.send(Message::SidePanel(Event::Dragged(800.0))).await;
    window.send(Message::SidePanel(Event::Released)).await;
    let saved = fs::read_to_string(data.path().join("preferences.json")).unwrap();
    assert!(saved.contains(r#""panelWidth":480"#), "{saved}");
}

#[tokio::test(flavor = "multi_thread")]
async fn s2_it_covers_the_chat_maximized_or_in_a_small_window() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Toggle)).await;
    rest(&mut window).await;
    window.press(id("side-panel-maximize")).await;
    rest(&mut window).await;
    let main = window.visible(id("main")).unwrap();
    assert_eq!(panel(&mut window).unwrap().width, main.width);
    window.press(id("side-panel-maximize")).await;
    rest(&mut window).await;
    assert_eq!(panel(&mut window).unwrap().width, 540.0);
    window.resize(Size::new(979.0, 700.0)).await;
    rest(&mut window).await;
    let main = window.visible(id("main")).unwrap();
    assert_eq!(panel(&mut window).unwrap().width, main.width);
}

#[tokio::test(flavor = "multi_thread")]
async fn s2_each_thread_has_its_own_tabs_and_those_of_a_deleted_one_are_gone() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, one, two) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Open(Kind::Files))).await;
    window.send(Message::SidePanel(Event::Open(Kind::Diff))).await;
    window.send(Message::SidePanel(Event::Open(Kind::Files))).await;
    let kinds = |window: &Window| -> Vec<Kind> {
        window.app.side_tabs().into_iter().map(|(_, kind)| kind).collect()
    };
    assert_eq!(kinds(&window), [Kind::Files, Kind::Diff], "opened again, it is the same");
    let (files, _) = window.app.side_tabs()[0];
    assert_eq!(window.app.side_tab(), Some((files, Kind::Files)));

    window.send(Message::Open(two)).await;
    assert!(!window.app.side_panel_open() && kinds(&window).is_empty());
    assert!(panel(&mut window).is_none(), "another thread is there at once");
    window.send(Message::Open(one)).await;
    assert_eq!(kinds(&window), [Kind::Files, Kind::Diff]);
    assert!(panel(&mut window).is_some());

    window.send(Message::SidePanel(Event::Close(files))).await;
    assert!(matches!(window.app.side_tab(), Some((_, Kind::Diff))));
    let (diff, _) = window.app.side_tabs()[0];
    window.send(Message::SidePanel(Event::Close(diff))).await;
    assert!(window.app.launcher_shown(), "after the last one, the launcher");
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_the_launcher_has_the_views_with_their_keys() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Toggle)).await;
    rest(&mut window).await;
    assert!(window.visible(OPEN_A_VIEW).is_some());
    let mut last = 0.0;
    for (name, letter) in [
        ("Browser", "B"),
        ("Terminal", "T"),
        ("Files", "F"),
        ("Diff", "D"),
        ("Pull request", "P"),
        ("Linked items", "L"),
        ("Side chat", "S"),
    ] {
        let line = window.visible(name).expect(name);
        let key = window.visible(letter).expect(letter);
        assert!(line.y > last && (line.center_y() - key.center_y()).abs() < 3.0, "{name}");
        last = line.y;
    }
    assert_eq!(window.count("Device"), 0);
    let press = |letter, modifiers| {
        let event = iced::Event::Keyboard(pressed(letter, modifiers));
        move |status| {
            let window = iced::window::Id::unique();
            talo_app::side_panel::launcher_key(event.clone(), status, window)
        }
    };
    use iced::event::Status;
    let open = |message| match message {
        Some(Message::SidePanel(Event::Open(kind))) => Some(kind),
        _ => None,
    };
    let plain = Modifiers::empty();
    assert_eq!(open(press("f", plain)(Status::Ignored)), Some(Kind::Files));
    assert_eq!(open(press("F", Modifiers::SHIFT)(Status::Ignored)), Some(Kind::Files));
    assert_eq!(open(press("f", plain)(Status::Captured)), None, "a field took it");
    assert_eq!(open(press("f", Modifiers::COMMAND)(Status::Ignored)), None);
    assert_eq!(open(press("x", plain)(Status::Ignored)), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_a_new_thread_without_a_folder_only_opens_what_it_can() {
    env();
    let data = tempdir().unwrap();
    let mut window = Window::open(boot(data.path().to_owned()).await, SIZE).await;
    let can = |window: &Window| Kind::ALL.map(|kind| window.app.can_open(kind));
    assert_eq!(can(&window), [true, true, false, false, false, false, false]);
    window.send(Message::SidePanel(Event::Open(Kind::Files))).await;
    assert!(!window.app.side_panel_open());
    window.send(Message::SidePanel(Event::Toggle)).await;
    assert!(window.app.launcher_shown());
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_cmd_d_shows_the_diff_and_hides_it() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    let toggle = shortcut(pressed("d", Modifiers::COMMAND)).expect("Cmd+D");
    window.send(toggle.clone()).await;
    assert!(matches!(window.app.side_tab(), Some((_, Kind::Diff))));
    window.send(toggle).await;
    assert!(!window.app.side_panel_open());
    let side = shortcut(pressed("b", Modifiers::COMMAND | Modifiers::ALT));
    assert!(matches!(side, Some(Message::SidePanel(Event::Toggle))));
    let sidebar = shortcut(pressed("b", Modifiers::COMMAND));
    assert!(matches!(sidebar, Some(Message::ToggleSidebar)));
}

#[tokio::test(flavor = "multi_thread")]
async fn s6_each_terminal_has_its_own_shell_in_the_folder_and_ends_with_its_tab() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, one, two) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Open(Kind::Terminal))).await;
    window.send(Message::SidePanel(Event::Open(Kind::Terminal))).await;
    let tabs = window.app.side_tabs();
    assert_eq!(tabs.len(), 2, "each time another one");
    let sessions: Vec<_> = tabs
        .iter()
        .map(|(tab, _)| window.app.side_terminal(*tab).unwrap())
        .map(|session| (session.id(), session.is_focused()))
        .collect();
    assert!(sessions[0].0 != sessions[1].0);
    assert_eq!((sessions[0].1, sessions[1].1), (false, true));
    assert!(!window.app.terminal_visible(), "the one under the chat is apart");

    window.send(Message::Open(two)).await;
    window.send(Message::Open(one)).await;
    let last = window.app.side_terminal(tabs[1].0).unwrap();
    assert_eq!(last.id(), sessions[1].0, "it goes on");
    window.send(Message::SidePanel(Event::Close(tabs[1].0))).await;
    assert!(window.app.side_terminal(tabs[1].0).is_none());
    assert!(window.app.side_terminal(tabs[0].0).unwrap().is_focused());
}

#[tokio::test(flavor = "multi_thread")]
async fn s1_the_details_button_is_remembered() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    window.send(Message::Details(details::Event::Toggle)).await;
    assert!(window.app.details_visible());
    let saved = fs::read_to_string(data.path().join("preferences.json")).unwrap();
    assert!(saved.contains(r#""detailsVisible":true"#), "{saved}");
}

/// S12: the terminal under the messages also opens and closes with motion.
#[tokio::test]
async fn s12_the_terminal_under_the_messages_unfolds_and_folds() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    rest(&mut window).await;
    let over = |window: &mut Window| window.visible(id("composer")).expect("it is over the terminal").y;
    let low = over(&mut window);

    for opens in [true, false] {
        let before = over(&mut window);
        // The shell may take a while to start.
        drop(window.app.update(Message::ToggleTerminal));
        assert!(window.moves());
        let start = std::time::Instant::now();
        window.next_frame(start + Duration::from_millis(120));
        let middle = over(&mut window);
        window.next_frame(start + Duration::from_secs(1));
        let after = over(&mut window);
        if opens {
            assert!(before > middle && middle > after, "{before} {middle} {after}");
            assert!((low - after - 280.0).abs() < 1.0, "it is whole: {}", low - after);
        } else {
            assert!(before < middle && middle < after, "{before} {middle} {after}");
            assert_eq!(after, low);
        }
    }

    let less = Message::ByProject(talo_app::by_project::Event::LessMotion(true));
    drop(window.app.update(less));
    drop(window.app.update(Message::ToggleTerminal));
    window.next_frame(std::time::Instant::now());
    assert!((low - over(&mut window) - 280.0).abs() < 1.0, "at once");
}

#[tokio::test(flavor = "multi_thread")]
async fn s2_over_the_whole_chat_its_edge_is_not_dragged_and_it_follows_the_window_at_once() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Toggle)).await;
    window.press(id("side-panel-maximize")).await;
    rest(&mut window).await;
    let place = panel(&mut window).unwrap();
    let grip = Point::new(place.x + 2.0, 400.0);
    window.mouse(grip, mouse::Event::ButtonPressed(mouse::Button::Left)).await;
    window.send(Message::SidePanel(Event::Dragged(grip.x + 30.0))).await;
    window.send(Message::SidePanel(Event::Released)).await;
    window.resize(Size::new(1400.0, 800.0)).await;
    let main = window.visible(id("main")).unwrap();
    assert_eq!(panel(&mut window).unwrap().width, main.width, "at once");
    window.press(id("side-panel-maximize")).await;
    rest(&mut window).await;
    assert_eq!(panel(&mut window).unwrap().width, 540.0, "as it was");
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_the_plus_stays_with_many_tabs() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Open(Kind::Files))).await;
    rest(&mut window).await;
    let one = window.visible(id("side-panel-launcher")).unwrap();
    let place = panel(&mut window).unwrap();
    assert!(one.x < place.x + 150.0, "after the only tab");
    for _ in 0..8 {
        window.send(Message::SidePanel(Event::Open(Kind::Browser))).await;
    }
    let plus = window.visible(id("side-panel-launcher")).expect("it has its room");
    let maximize = window.visible(id("side-panel-maximize")).unwrap();
    assert_eq!(plus.width, 32.0);
    assert!(plus.x > one.x && plus.x + plus.width <= maximize.x);
    window.click(plus.center()).await;
    assert!(window.app.launcher_shown());
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_the_letters_typed_in_the_terminal_under_the_chat_open_nothing() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Toggle)).await;
    assert!(window.app.launcher_has_keys());
    window.send(Message::ToggleTerminal).await;
    assert!(window.app.launcher_shown() && !window.app.launcher_has_keys());
}

#[tokio::test(flavor = "multi_thread")]
async fn s12_the_terminal_under_the_chat_is_seen_when_it_opens() {
    let (data, repo) = (tempdir().unwrap(), repo());
    let (mut window, ..) = two_threads(data.path(), repo.path()).await;
    window.send(Message::SidePanel(Event::Toggle)).await;
    window.send(Message::SidePanel(Event::Maximize)).await;
    window.send(Message::ToggleTerminal).await;
    // A terminal without a screen asks for frames all the time.
    settle(&mut window);
    assert_eq!(panel(&mut window).unwrap().width, 540.0, "beside it again");
    window.send(Message::ToggleTerminal).await;
    window.resize(Size::new(900.0, 700.0)).await;
    window.send(Message::ToggleTerminal).await;
    settle(&mut window);
    assert!(panel(&mut window).is_none() && window.app.terminal_visible());
}

#[tokio::test(flavor = "multi_thread")]
async fn s6_the_terminal_of_a_new_thread_follows_its_folder_until_it_is_used() {
    env();
    let data = tempdir().unwrap();
    let (one, two) = (repo(), repo());
    let mut window = Window::open(boot(data.path().to_owned()).await, SIZE).await;
    let choose = async |window: &mut Window, folder: &Path| {
        let found = talo_core::git::git_repository(folder.to_str().unwrap().to_owned()).await;
        window.send(Message::RepositoryResolved(found.map(Into::into))).await;
    };
    choose(&mut window, one.path()).await;
    window.send(Message::SidePanel(Event::Open(Kind::Terminal))).await;
    let (tab, _) = window.app.side_tab().unwrap();
    let first = window.app.side_terminal(tab).unwrap().id();
    choose(&mut window, two.path()).await;
    let session = window.app.side_terminal(tab).unwrap();
    assert!(session.id() != first && session.is_focused(), "another one, there");
    let second = session.id();
    let kind = talo_terminal::EventKind::Key(pressed("x", Modifiers::empty()));
    window.send(Message::Terminal(talo_terminal::Event { id: second, kind })).await;
    choose(&mut window, one.path()).await;
    assert_eq!(window.app.side_terminal(tab).unwrap().id(), second, "it is used");
}
