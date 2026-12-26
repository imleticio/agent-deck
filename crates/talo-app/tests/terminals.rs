//! HU #46: the panel with several terminals per thread, as the window uses it.
//!
//! As in `tests/terminal.rs`, the shell is `/bin/sh` with `HOME=/var/empty`, set once before any session.

mod common;

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use common::boot;
use common::window::Window;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::widget::pane_grid::{Axis, Node, Pane};
use iced::{Point, Rectangle, Size, mouse};
use iced_test::selector::id;
use talo_app::terminals::{self, Event};
use talo_app::{App, Message, delete_dialog, side_panel};
use talo_core::Core;
use talo_terminal::{Event as TerminalEvent, EventKind, SessionId, TerminalSession};
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1200.0, 800.0);

fn env() {
    static ENV: OnceLock<()> = OnceLock::new();
    ENV.get_or_init(|| {
        // SAFETY: set once, inside the OnceLock, before any test of this binary starts a shell.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("HOME", "/var/empty");
            std::env::set_var("PS1", "$ ");
            std::env::remove_var("XDG_CONFIG_HOME");
        }
    });
}

struct Place {
    window: Window,
    threads: Vec<String>,
    folder: TempDir,
    _data: TempDir,
}

/// A window with two threads in a folder, the first one open.
async fn place() -> Place {
    env();
    let (data, folder) = (tempdir().unwrap(), tempdir().unwrap());
    let git = std::process::Command::new("git").args(["init", "-q"]).current_dir(folder.path()).status();
    assert!(git.unwrap().success());
    let core = Core::initialize(data.path().to_path_buf()).unwrap();
    let mut threads = Vec::new();
    for title in ["api", "web"] {
        let repository = Some(folder.path().display().to_string());
        let thread = core.create_conversation(None, title.into(), repository).await.unwrap();
        threads.push(thread.id);
    }
    let app = boot(data.path().to_path_buf()).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(threads[0].clone())).await;
    Place { window, threads, folder, _data: data }
}

fn cmd(letter: &str) -> keyboard::Event {
    let key = Key::Character(letter.into());
    keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::COMMAND,
        text: None,
        repeat: false,
    }
}

/// The letter of [`cmd`] is let go.
fn released(letter: &str) -> keyboard::Event {
    let key = Key::Character(letter.into());
    keyboard::Event::KeyReleased {
        key: key.clone(),
        modified_key: key,
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::COMMAND,
    }
}

impl Place {
    async fn cmd(&mut self, letter: &str) {
        self.window.key(cmd(letter)).await;
    }

    /// Lets the panel come out or go.
    fn rest(&mut self) {
        let now = Instant::now();
        self.window.next_frame(now);
        self.window.next_frame(now + Duration::from_secs(1));
    }

    fn app(&self) -> &App {
        &self.window.app
    }

    fn sessions(&self) -> Vec<&TerminalSession> {
        let panes = self.app().terminal_panes(&self.threads[0]);
        panes.into_iter().flat_map(|panes| panes.iter().map(|(_, session)| session)).collect()
    }

    fn active(&self) -> &TerminalSession {
        self.app().terminal(&self.threads[0]).expect("a terminal")
    }

    fn focused(&self) -> Vec<SessionId> {
        self.sessions().into_iter().filter(|session| session.is_focused()).map(TerminalSession::id).collect()
    }

    async fn run(&mut self, command: &str) {
        let id = self.active().id();
        self.tell(id, EventKind::Paste(Some(command.into()))).await;
        let enter = keyboard::Event::KeyPressed {
            key: Key::Named(key::Named::Enter),
            modified_key: Key::Named(key::Named::Enter),
            physical_key: key::Physical::Code(key::Code::Enter),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: Some("\r".into()),
            repeat: false,
        };
        self.tell(id, EventKind::Key(enter)).await;
    }

    async fn tell(&mut self, id: SessionId, kind: EventKind) {
        self.window.send(Message::Terminal(TerminalEvent { id, kind })).await;
    }

    async fn until(&mut self, done: impl Fn(&Place) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            let screens: Vec<_> = self.sessions().into_iter().map(screen).collect();
            assert!(Instant::now() < end, "it never happens: {screens:#?}");
            self.window.wait(Duration::from_millis(5)).await;
        }
    }

    /// A shell that waits for a command.
    async fn ready(&mut self) {
        self.until(|place| screen(place.active()).contains('$')).await;
    }

    fn sees(&mut self, text: &str) -> bool {
        self.window.seen(text).is_some()
    }

    fn panel(&mut self) -> Option<Rectangle> {
        self.rest();
        self.window.visible(id(terminals::PANEL)).filter(|panel| panel.height > 1.0)
    }
}

fn screen(session: &TerminalSession) -> String {
    let rows = 0..session.grid().rows.len() as u16;
    rows.map(|y| session.grid().row_text(y)).filter(|row| !row.is_empty()).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn ca1_the_same_action_shows_and_hides_the_panel_and_each_thread_keeps_its_own() {
    let mut place = place().await;
    assert!(place.panel().is_none());
    place.cmd("j").await;
    assert_eq!(place.panel().unwrap().height, terminals::HEIGHT);
    assert_eq!(place.focused(), [place.active().id()]);
    place.ready().await;
    place.run("pwd -P").await;
    let folder = std::fs::canonicalize(place.folder.path()).unwrap().display().to_string();
    place.until(|place| screen(place.active()).replace('\n', "").contains(&folder)).await;
    place.cmd("d").await;
    let ids: Vec<_> = place.sessions().into_iter().map(TerminalSession::id).collect();
    assert_eq!(ids.len(), 2);

    // The button of the top bar hides it; what runs goes on.
    place.window.press(id("terminal-toggle")).await;
    assert!(place.panel().is_none());
    assert!(place.sessions().iter().all(|session| !session.is_closed() && !session.is_focused()));
    place.window.press(id("terminal-toggle")).await;
    assert_eq!(place.focused(), [ids[1]]);

    let (first, second) = (place.threads[0].clone(), place.threads[1].clone());
    place.window.send(Message::Open(second.clone())).await;
    assert_eq!(place.app().terminal_panes(&second).unwrap().len(), 1);
    place.window.send(Message::Open(first)).await;
    let back: Vec<_> = place.sessions().into_iter().map(TerminalSession::id).collect();
    assert_eq!(back, ids);
}

#[tokio::test]
async fn ca2_its_top_edge_changes_its_height_and_the_rows_of_the_shell() {
    let mut place = place().await;
    place.cmd("j").await;
    place.ready().await;
    let edge = place.panel().map(|_| place.window.visible(id(terminals::EDGE)).unwrap()).unwrap();
    assert_eq!(edge.height, 6.0);
    place.window.mouse(edge.center(), mouse::Event::ButtonPressed(mouse::Button::Left)).await;
    let drag = |y| Message::Terminals(Event::Dragged(y));
    let y = edge.center_y();
    for (to, height) in [(y, 280.0), (y - 140.0, 420.0), (y - 700.0, 600.0), (y + 700.0, 180.0), (y - 140.0, 420.0)] {
        place.window.send(drag(to)).await;
        assert_eq!(place.panel().unwrap().height, height);
    }
    place.window.send(Message::Terminals(Event::Released)).await;
    place.window.send(drag(0.0)).await;
    assert_eq!(place.app().terminals_height(), 420.0);
    // The keyboard is still for the terminal.
    assert_eq!(place.focused(), [place.active().id()]);

    // Without a renderer the widget does not tell its size, so the test does.
    let session = place.active().id();
    for height in [200.0, 340.0] {
        let kind = EventKind::Resized { size: Size::new(800.0, height), scale: 1.0 };
        place.tell(session, kind).await;
        let rows = place.active().grid().rows.len();
        place.run("clear; stty size").await;
        place.until(|place| screen(place.active()).lines().any(|line| line.starts_with(&format!("{rows} ")))).await;
    }

    // Hidden, or in another thread, it keeps it; a small window takes from it and gives it back.
    place.cmd("j").await;
    place.window.send(Message::Open(place.threads[1].clone())).await;
    place.cmd("j").await;
    assert_eq!(place.panel().unwrap().height, 420.0);
    place.window.resize(Size::new(1200.0, 400.0)).await;
    assert_eq!(place.app().terminals_height(), 300.0);
    place.window.resize(SIZE).await;
    assert_eq!(place.app().terminals_height(), 420.0);
}

#[tokio::test]
async fn ca3_each_one_has_its_title_and_the_buttons_are_for_the_active_one() {
    let mut place = place().await;
    place.cmd("j").await;
    place.ready().await;
    place.rest();
    assert_eq!(place.window.count("sh"), 1);
    place.run("printf '\\033]0;my tests\\007'").await;
    place.until(|place| place.active().title() == "my tests").await;
    assert!(place.sees("my tests"));

    assert_eq!(
        (terminals::SPLIT_RIGHT, terminals::NEW_TERMINAL, terminals::CLOSE_TERMINAL),
        ("Split right", "New terminal", "Close terminal")
    );
    let first = place.active().id();
    place.window.press(id(terminals::SPLIT_RIGHT)).await;
    let second = place.active().id();
    assert_ne!(first, second);
    assert_eq!(place.focused(), [second], "the click on the button does not take the keyboard");
    place.window.press(id(terminals::NEW_TERMINAL)).await;
    assert_eq!(place.sessions().len(), 3);

    // A click on the title of the first one makes it the active one, and its buttons are for it.
    let title = place.window.seen("my tests").unwrap();
    place.window.click(title.center()).await;
    assert_eq!(place.focused(), [first]);
    place.ready().await;
    place.window.press(id(terminals::CLOSE_TERMINAL)).await;
    assert!(place.sessions().iter().all(|session| session.id() != first));
    assert_eq!(place.sessions().len(), 2);
}

/// Where each terminal is, in the order they were made.
fn regions(place: &Place) -> Vec<Rectangle> {
    let panes = place.app().terminal_panes(&place.threads[0]).unwrap();
    let regions = panes.layout().pane_regions(0.0, 0.0, Size::new(100.0, 100.0));
    panes.iter().map(|(pane, _)| regions[pane]).collect()
}

#[tokio::test]
async fn ca4_ca5_cmd_d_and_cmd_n_split_and_cmd_w_gives_the_space_to_the_one_beside() {
    let mut place = place().await;
    place.cmd("j").await;
    place.ready().await;
    let first = place.active().id();
    place.cmd("d").await;
    place.ready().await;
    let second = place.active().id();
    let at = |x, y, width, height| Rectangle { x, y, width, height };
    assert_eq!(regions(&place), [at(0.0, 0.0, 50.0, 100.0), at(50.0, 0.0, 50.0, 100.0)]);
    place.cmd("n").await;
    place.ready().await;
    let third = place.active().id();
    assert_eq!(place.focused(), [third]);
    assert_eq!(place.app().selected(), Some(place.threads[0].as_str()), "not a new thread");
    assert_eq!(
        regions(&place),
        [at(0.0, 0.0, 50.0, 100.0), at(50.0, 0.0, 50.0, 50.0), at(50.0, 50.0, 50.0, 50.0)]
    );
    place.run("pwd -P").await;
    let folder = std::fs::canonicalize(place.folder.path()).unwrap().display().to_string();
    place.until(|place| screen(place.active()).replace('\n', "").contains(&folder)).await;

    place.cmd("w").await;
    assert_eq!(regions(&place), [at(0.0, 0.0, 50.0, 100.0), at(50.0, 0.0, 50.0, 100.0)]);
    assert_eq!(place.focused(), [second]);
    place.cmd("w").await;
    assert_eq!(place.focused(), [first]);
    place.cmd("w").await;
    assert!(place.sessions().is_empty() && !place.app().terminal_visible());
    assert!(place.panel().is_none());
    place.cmd("j").await;
    assert_ne!(place.active().id(), first);
}

#[tokio::test]
async fn ca4_the_line_between_two_is_dragged() {
    let mut place = place().await;
    place.cmd("j").await;
    place.cmd("d").await;
    let panel = place.panel().unwrap();
    let line = panel.center();
    place.window.mouse(line, mouse::Event::ButtonPressed(mouse::Button::Left)).await;
    let to = Point::new(panel.x + panel.width / 4.0, line.y);
    place.window.mouse(to, mouse::Event::CursorMoved { position: to }).await;
    place.window.mouse(to, mouse::Event::ButtonReleased(mouse::Button::Left)).await;
    let layout = place.app().terminal_panes(&place.threads[0]).unwrap().layout().clone();
    let Node::Split { axis: Axis::Vertical, ratio, .. } = layout else { panic!("{layout:?}") };
    assert!((ratio - 0.25).abs() < 0.02, "{ratio}");
    assert_eq!(place.focused(), [place.active().id()]);
}

#[tokio::test]
async fn ca4_without_a_focused_terminal_the_shortcuts_are_the_window_s() {
    let mut place = place().await;
    place.cmd("j").await;
    place.window.send(Message::Terminals(Event::Leave)).await;
    assert!(place.focused().is_empty());
    place.cmd("w").await;
    assert_eq!(place.sessions().len(), 1);
    place.cmd("d").await;
    assert_eq!(place.sessions().len(), 1);
    assert!(place.app().side_panel_open(), "the diff");
    place.window.send(Message::SidePanel(side_panel::Event::ToggleDiff)).await;
    place.cmd("n").await;
    assert!(place.app().draft().is_some());
    assert_eq!(place.sessions().len(), 1);
}

#[tokio::test]
async fn ca5_a_program_in_front_asks_first() {
    let mut place = place().await;
    place.cmd("j").await;
    place.ready().await;
    place.run("sleep 100").await;
    place.until(|place| place.active().program_in_front().is_some()).await;
    for cancel in [Message::Terminals(Event::CancelClose), Message::Escape] {
        place.cmd("w").await;
        assert_eq!(place.app().close_terminal_question(), Some("sleep"));
        assert!(place.sees("Close terminal?"));
        assert!(place.sees("\"sleep\" is still running and will be stopped."));
        assert!(place.focused().is_empty(), "the keyboard is for the question");
        place.window.send(cancel).await;
        assert_eq!(place.app().close_terminal_question(), None);
        assert_eq!(place.active().program_in_front().as_deref(), Some("sleep"));
        assert_eq!(place.focused(), [place.active().id()]);
    }
    // Out of its thread it is not seen, so it takes no Esc.
    place.cmd("w").await;
    place.window.send(Message::NewConversation).await;
    assert_eq!(place.app().close_terminal_question(), None);
    place.window.send(Message::Open(place.threads[0].clone())).await;
    assert_eq!(place.app().close_terminal_question(), None);
    let title = place_of_active(&mut place);
    place.window.click(title).await;
    place.cmd("w").await;
    place.window.press("Close".to_owned()).await;
    assert!(place.sessions().is_empty() && !place.app().terminal_visible());
}

#[tokio::test]
async fn ca6_a_shell_that_ended_stays_until_restart() {
    let mut place = place().await;
    place.cmd("j").await;
    place.ready().await;
    place.cmd("d").await;
    place.ready().await;
    let ended = place.active().id();
    place.run("echo last; exit 3").await;
    place.until(|place| place.active().is_closed()).await;
    place.rest();
    assert!(place.sees("Shell exited with code 3"));
    assert!(screen(place.active()).contains("last"));
    // Not by itself, nor by showing it again.
    place.cmd("j").await;
    place.cmd("j").await;
    assert_eq!(place.active().id(), ended);
    place.rest();
    let before = regions(&place);
    place.window.press(terminals::RESTART.to_owned()).await;
    assert_ne!(place.active().id(), ended);
    assert_eq!(regions(&place), before, "in the same place");
    assert_eq!(place.focused(), [place.active().id()]);
    place.ready().await;
    place.rest();
    assert!(!place.sees("Shell exited with code 3"));
    // One that ended closes without a question.
    place.run("exit 0").await;
    place.until(|place| place.active().is_closed()).await;
    place.rest();
    assert_eq!(place.active().exit_code(), Some(0), "{}", screen(place.active()));
    assert!(place.sees("Shell exited with code 0"));
    place.cmd("w").await;
    assert_eq!(place.sessions().len(), 1);
}

#[tokio::test]
async fn ca6_a_shell_that_cannot_start_says_why_and_can_be_tried_again() {
    let mut place = place().await;
    let path = place.folder.path().to_path_buf();
    let away = path.with_extension("away");
    std::fs::rename(&path, &away).unwrap();
    place.cmd("j").await;
    assert!(screen(place.active()).replace('\n', "").contains("The folder does not exist: "));
    place.rest();
    assert!(place.sees(terminals::RESTART) && place.window.count("Shell exited with code 0") == 0);
    std::fs::rename(&away, &path).unwrap();
    place.window.press(terminals::RESTART.to_owned()).await;
    place.ready().await;
    assert!(!place.active().failed_to_start());
}

#[tokio::test]
async fn ca7_a_thread_has_four_terminals_at_most() {
    let mut place = place().await;
    place.cmd("j").await;
    for _ in 0..3 {
        place.cmd("d").await;
    }
    assert_eq!(place.sessions().len(), 4);
    assert_eq!(place.window.count(terminals::FULL), 0);
    // The buttons do nothing.
    for button in [terminals::SPLIT_RIGHT, terminals::NEW_TERMINAL] {
        place.window.press(id(button)).await;
        assert_eq!((place.sessions().len(), place.window.count(terminals::FULL)), (4, 0));
    }
    let active = place.active().id();
    for key in ["d", "n"] {
        place.cmd(key).await;
        assert_eq!(place.sessions().len(), 4);
        assert_eq!(place.window.count("This thread already has 4 terminals"), 1);
        // It stays once the keys are let go.
        place.window.key(released(key)).await;
        assert_eq!(place.window.count(terminals::FULL), 1);
    }
    // Typing takes it away.
    place.run("true").await;
    assert_eq!(place.window.count(terminals::FULL), 0);
    place.cmd("d").await;
    assert_eq!(place.focused(), [active]);
    // Another thread has its own four.
    place.window.send(Message::Open(place.threads[1].clone())).await;
    assert_eq!(place.window.count(terminals::FULL), 0);
    place.window.send(Message::Open(place.threads[0].clone())).await;
    let title = place_of_active(&mut place);
    place.window.click(title).await;
    place.cmd("w").await;
    place.cmd("n").await;
    assert_eq!(place.sessions().len(), 4);
}

/// A point of the title of the active terminal.
fn place_of_active(place: &mut Place) -> Point {
    place.rest();
    let button = place.window.visible(id(terminals::SPLIT_RIGHT)).unwrap();
    Point::new(button.x - 12.0, button.center_y())
}

#[tokio::test]
async fn ca8_what_is_typed_gets_only_to_the_focused_one_and_the_hidden_ones_go_on() {
    let mut place = place().await;
    place.cmd("j").await;
    place.ready().await;
    let first = place.active().id();
    place.run("sleep 0.3; echo la''ter").await;
    place.cmd("d").await;
    place.ready().await;
    place.window.write("only here").await;
    place.until(|place| screen(place.active()).contains("only here")).await;
    place.window.send(Message::Open(place.threads[1].clone())).await;
    place.until(|place| place.sessions().iter().any(|one| screen(one).contains("later"))).await;
    let hidden = place.sessions().into_iter().find(|session| session.id() == first).unwrap();
    assert!(!screen(hidden).contains("only here"));
    let other = place.app().terminal(&place.threads[1]).unwrap();
    assert!(!screen(other).contains("only here"));
}

#[tokio::test]
async fn hu36_the_question_before_deleting_counts_the_terminals() {
    assert_eq!(delete_dialog::terminals(1), "Its terminal will be closed.");
    let mut place = place().await;
    place.cmd("j").await;
    place.cmd("d").await;
    place.cmd("n").await;
    place.window.send(Message::Delete(delete_dialog::Event::Ask)).await;
    assert!(place.sees("Its 3 terminals will be closed."));
}

#[tokio::test]
async fn a_message_about_a_terminal_that_is_not_there_does_nothing() {
    let mut place = place().await;
    let (_, pane) = iced::widget::pane_grid::State::new(());
    let pane: Pane = pane;
    for event in [Event::SplitRight, Event::Close, Event::ConfirmClose, Event::Clicked(pane), Event::Released] {
        place.window.send(Message::Terminals(event)).await;
    }
    assert!(place.sessions().is_empty() && !place.app().terminal_visible());
}
