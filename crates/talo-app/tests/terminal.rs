//! S5: the terminal panel (Cmd+J), one live session per conversation, through `App::update`.
//!
//! The shell is the user's `$SHELL -l` and its config is read from `$HOME`, so this binary sets
//! `SHELL=/bin/sh` and `HOME=/var/empty` (an empty system folder: no rc files, no Ghostty or
//! agent-deck config, nothing to clean up) once, before any session starts (see [`env`]). The
//! OpenCode check is not run (`boot`), so nothing here depends on this machine's setup.

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use common::{boot, run};
use iced::Task;
use iced::futures::stream::{BoxStream, SelectAll};
use iced::futures::{StreamExt, future};
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::widget::text_editor::{Binding, KeyPress, Status};
use iced_runtime::Action;
use talo_app::{App, Message, composer_binding, paste_dialog, shortcut};
use talo_core::Core;
use talo_terminal::{Event, EventKind, SessionId};
use tempfile::{TempDir, tempdir};

const HOME: &str = "/var/empty";

fn env() {
    static ENV: OnceLock<()> = OnceLock::new();
    ENV.get_or_init(|| {
        assert!(Path::new(HOME).is_dir(), "{HOME} exists on macOS");
        // SAFETY: set once, inside the OnceLock, before any test of this binary starts a
        // shell or a Core (every test calls `env()` first).
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("HOME", HOME);
            std::env::remove_var("XDG_CONFIG_HOME");
        }
    });
}

/// A git repo on branch `main` with one commit.
fn git_repo() -> TempDir {
    let repo = tempdir().unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["commit", "-q", "--allow-empty", "-m", "inicio"][..],
    ] {
        let status = Command::new("git")
            .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(repo.path())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
    repo
}

/// The messages of every task the app returned, polled together as iced would (the terminal
/// wake-up streams never end while their shell lives, so they cannot be `run` to completion).
#[derive(Default)]
struct Pump(SelectAll<BoxStream<'static, Message>>);

impl Pump {
    fn add(&mut self, task: Task<Message>) {
        if let Some(actions) = iced_runtime::task::into_stream(task) {
            self.0.push(
                actions
                    .filter_map(|action| {
                        future::ready(match action {
                            Action::Output(message) => Some(message),
                            _ => None,
                        })
                    })
                    .boxed(),
            );
        }
    }

    /// Sends `message` and keeps what it starts.
    fn send(&mut self, app: &mut App, message: Message) {
        let task = app.update(message);
        self.add(task);
    }

    /// Feeds messages back into `update` until `done` holds (10 s at most).
    async fn until(&mut self, app: &mut App, done: impl Fn(&App) -> bool) -> bool {
        let end = tokio::time::Instant::now() + Duration::from_secs(10);
        while !done(app) {
            match tokio::time::timeout_at(end, self.0.next()).await {
                Ok(Some(message)) => {
                    let task = app.update(message);
                    self.add(task);
                }
                Ok(None) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(_) => break,
            }
        }
        done(app)
    }
}

fn session_id(app: &App, conversation: &str) -> SessionId {
    app.terminal(conversation).expect("a terminal session").id()
}

/// Whether the screen shows `text`; rows are joined so a line wrapped at the grid width (80
/// columns until a window lays the widget out) still matches.
fn screen_has(app: &App, conversation: &str, text: &str) -> bool {
    app.terminal(conversation).is_some_and(|session| {
        (0..session.grid().rows.len() as u16)
            .map(|y| session.grid().row_text(y))
            .collect::<String>()
            .contains(text)
    })
}

/// Types `text` (with `\r` for Enter) into the session, as key events routed by the app.
fn type_into(pump: &mut Pump, app: &mut App, id: SessionId, text: &str) {
    for c in text.chars() {
        let (key, physical_key) = if c == '\r' {
            (
                Key::Named(key::Named::Enter),
                key::Physical::Code(key::Code::Enter),
            )
        } else {
            let unknown = key::Physical::Unidentified(key::NativeCode::Unidentified);
            (Key::Character(c.to_string().into()), unknown)
        };
        let event = keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key,
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: Some(c.to_string().into()),
            repeat: false,
        };
        pump.send(
            app,
            Message::Terminal(Event {
                id,
                kind: EventKind::Key(event),
            }),
        );
    }
}

fn screen(app: &App, conversation: &str) -> String {
    let session = app.terminal(conversation).unwrap();
    (0..session.grid().rows.len() as u16)
        .map(|y| session.grid().row_text(y))
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn real(path: impl AsRef<Path>) -> String {
    std::fs::canonicalize(path).unwrap().display().to_string()
}

#[tokio::test]
async fn s5_cmd_j_opens_a_terminal_per_conversation_in_its_repo_or_home_and_keeps_it() {
    env();
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let api = core
        .create_conversation(None, "api".into(), Some(repo.path().display().to_string()))
        .await
        .unwrap();
    let loose = core
        .create_conversation(None, "suelta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let open = app.update(Message::Open(api.id.clone()));
    run(&mut app, open).await;
    assert!(!app.terminal_visible());
    assert!(app.terminal(&api.id).is_none());

    // Cmd+J shows the panel with a focused terminal in the conversation's repo.
    let mut pump = Pump::default();
    pump.send(&mut app, Message::ToggleTerminal);
    assert!(app.terminal_visible());
    let first = session_id(&app, &api.id);
    assert!(app.terminal(&api.id).unwrap().is_focused());
    type_into(&mut pump, &mut app, first, "pwd -P\r");
    let repo_root = real(repo.path());
    assert!(
        pump.until(&mut app, |app| screen_has(app, &api.id, &repo_root))
            .await,
        "pwd in the repo: {}",
        screen(&app, &api.id)
    );

    // Typed into the first terminal, then switched away before its output was handled: the
    // output still reaches it while another conversation is shown.
    type_into(&mut pump, &mut app, first, "echo hola-$((40 + 2))\r");
    pump.send(&mut app, Message::Open(loose.id.clone()));
    assert!(app.terminal_visible());
    let second = session_id(&app, &loose.id);
    assert_ne!(second, first);
    assert_eq!(session_id(&app, &api.id), first);
    assert!(!app.terminal(&api.id).unwrap().is_focused());
    assert!(
        pump.until(&mut app, |app| screen_has(app, &api.id, "hola-42"))
            .await,
        "the hidden session got its output"
    );

    // A conversation without a repo starts in $HOME.
    type_into(&mut pump, &mut app, second, "pwd -P\r");
    let home = real(HOME);
    assert!(
        pump.until(&mut app, |app| screen_has(app, &loose.id, &home))
            .await,
        "pwd in $HOME"
    );

    // Back to the first conversation: same process, same screen.
    pump.send(&mut app, Message::Open(api.id.clone()));
    assert_eq!(session_id(&app, &api.id), first);
    assert!(screen_has(&app, &api.id, "hola-42"));
    assert!(!app.terminal(&api.id).unwrap().is_closed());

    // Cmd+J hides the panel and keeps the session; again shows the same one, focused.
    pump.send(&mut app, Message::ToggleTerminal);
    assert!(!app.terminal_visible());
    assert_eq!(session_id(&app, &api.id), first);
    pump.send(&mut app, Message::ToggleTerminal);
    assert!(app.terminal_visible());
    assert_eq!(session_id(&app, &api.id), first);
    assert!(app.terminal(&api.id).unwrap().is_focused());
}

#[tokio::test]
async fn s5_a_terminal_whose_shell_exited_is_replaced_when_shown_again() {
    env();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "sale".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let open = app.update(Message::Open(chat.id.clone()));
    run(&mut app, open).await;
    let mut pump = Pump::default();
    pump.send(&mut app, Message::ToggleTerminal);
    let first = session_id(&app, &chat.id);

    type_into(&mut pump, &mut app, first, "exit\r");
    assert!(
        pump.until(&mut app, |app| app.terminal(&chat.id).unwrap().is_closed())
            .await,
        "the shell exited"
    );
    assert_eq!(session_id(&app, &chat.id), first);

    pump.send(&mut app, Message::ToggleTerminal);
    pump.send(&mut app, Message::ToggleTerminal);
    let replaced = app.terminal(&chat.id).unwrap();
    assert_ne!(replaced.id(), first);
    assert!(!replaced.is_closed());
}

#[tokio::test]
async fn s5_without_an_open_conversation_cmd_j_does_nothing() {
    env();
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let task = app.update(Message::ToggleTerminal);
    assert!(iced_runtime::task::into_stream(task).is_none());
    assert!(!app.terminal_visible());
}

fn cmd_j(modifiers: Modifiers, repeat: bool) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Character("j".into()),
        modified_key: Key::Character("j".into()),
        physical_key: key::Physical::Code(key::Code::KeyJ),
        location: Location::Standard,
        modifiers,
        text: None,
        repeat,
    }
}

#[test]
fn s5_plain_cmd_j_toggles_the_terminal_from_the_window_and_the_message_field() {
    assert!(matches!(
        shortcut(cmd_j(Modifiers::COMMAND, false)),
        Some(Message::ToggleTerminal)
    ));
    assert!(shortcut(cmd_j(Modifiers::COMMAND, true)).is_none());
    assert!(shortcut(cmd_j(Modifiers::COMMAND | Modifiers::SHIFT, false)).is_none());
    let in_field = |modifiers| KeyPress {
        key: Key::Character("j".into()),
        modified_key: Key::Character("j".into()),
        physical_key: key::Physical::Code(key::Code::KeyJ),
        modifiers,
        text: Some("j".into()),
        status: Status::Focused { is_hovered: false },
    };
    assert!(matches!(
        composer_binding(in_field(Modifiers::COMMAND)),
        Some(Binding::Custom(Message::ToggleTerminal))
    ));
    assert!(!matches!(
        composer_binding(in_field(Modifiers::COMMAND | Modifiers::ALT)),
        Some(Binding::Custom(Message::ToggleTerminal))
    ));
}

/// The app with an open conversation whose terminal runs `cat`, which has no bracketed paste.
async fn app_with_cat(dir: &TempDir, pump: &mut Pump) -> (App, String, SessionId) {
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "pega".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let open = app.update(Message::Open(chat.id.clone()));
    run(&mut app, open).await;
    pump.send(&mut app, Message::ToggleTerminal);
    let id = session_id(&app, &chat.id);
    // `rea''dy`: the typed line does not contain the word the program prints. The shell's own
    // bracketed paste is turned off, in case it has it.
    type_into(
        pump,
        &mut app,
        id,
        "stty raw -echo; printf '\\033[?2004l\\033[2J\\033[H'rea''dy; cat -v\r",
    );
    assert!(
        pump.until(&mut app, |app| screen(app, &chat.id) == "ready")
            .await,
        "{}",
        screen(&app, &chat.id)
    );
    (app, chat.id, id)
}

const THREE_LINES: &str = "cd api\nnpm ci\nnpm test";

fn paste(pump: &mut Pump, app: &mut App, id: SessionId, text: &str) {
    let kind = EventKind::Paste(Some(text.into()));
    pump.send(app, Message::Terminal(Event { id, kind }));
}

fn asks(app: &App, conversation: &str) -> Option<String> {
    let paste = app.terminal(conversation)?.pending_paste()?;
    Some(paste_dialog::title(paste.lines()))
}

#[test]
fn hu45_ca4_the_question_names_the_number_of_lines() {
    assert_eq!(paste_dialog::title(3), "Paste 3 lines?");
    assert_eq!(paste_dialog::title(1), "Paste 1 line?");
    assert_eq!(paste_dialog::BODY, "Each line may run as a command.");
}

#[tokio::test]
async fn hu45_ca4_several_lines_ask_first_and_cancel_or_esc_send_nothing() {
    env();
    let dir = tempdir().unwrap();
    let mut pump = Pump::default();
    let (mut app, chat, id) = app_with_cat(&dir, &mut pump).await;
    let terminal = app.terminal(&chat).unwrap();
    assert!(paste_dialog::cancel(terminal).is_none());
    assert!(paste_dialog::confirm(terminal).is_none());

    paste(&mut pump, &mut app, id, THREE_LINES);
    assert_eq!(asks(&app, &chat).as_deref(), Some("Paste 3 lines?"));
    let cancel = paste_dialog::cancel(app.terminal(&chat).unwrap()).unwrap();
    pump.send(&mut app, cancel);
    assert_eq!(asks(&app, &chat), None);

    // Esc, with the keyboard elsewhere (the message field sends it too).
    paste(&mut pump, &mut app, id, "ls\n");
    assert_eq!(asks(&app, &chat).as_deref(), Some("Paste 1 line?"));
    pump.send(
        &mut app,
        Message::Terminal(Event {
            id,
            kind: EventKind::Blur,
        }),
    );
    pump.send(&mut app, Message::Escape);
    assert_eq!(asks(&app, &chat), None);

    type_into(&mut pump, &mut app, id, "end");
    assert!(
        pump.until(&mut app, |app| screen_has(app, &chat, "end"))
            .await
    );
    assert_eq!(screen(&app, &chat), "readyend");
}

#[tokio::test]
async fn hu45_ca4_paste_sends_the_text() {
    env();
    let dir = tempdir().unwrap();
    let mut pump = Pump::default();
    let (mut app, chat, id) = app_with_cat(&dir, &mut pump).await;
    paste(&mut pump, &mut app, id, THREE_LINES);
    let confirm = paste_dialog::confirm(app.terminal(&chat).unwrap()).unwrap();
    pump.send(&mut app, confirm);
    assert_eq!(asks(&app, &chat), None);
    assert!(
        pump.until(&mut app, |app| screen_has(app, &chat, "npm test"))
            .await
    );
    assert_eq!(screen(&app, &chat), "readycd api^Mnpm ci^Mnpm test");
}

#[tokio::test]
async fn hu36_the_shortcuts_of_a_thread_do_nothing_while_its_terminal_has_the_focus() {
    use talo_app::organize::Event as Organize;
    let dir = tempdir().unwrap();
    let mut pump = Pump::default();
    let (mut app, conversation, id) = app_with_cat(&dir, &mut pump).await;
    assert!(app.terminal(&conversation).unwrap().is_focused());
    for shortcut in [Organize::SettleOpen, Organize::PinOpen] {
        pump.send(&mut app, Message::Organize(shortcut));
        let threads = app.threads();
        assert_eq!(threads.active.len(), 1);
    }
    // Without the keyboard, they do.
    let kind = EventKind::Blur;
    pump.send(&mut app, Message::Terminal(Event { id, kind }));
    pump.send(&mut app, Message::Organize(Organize::PinOpen));
    assert_eq!(app.threads().pinned.len(), 1);
    pump.send(&mut app, Message::Organize(Organize::SettleOpen));
    assert_eq!(app.threads().settled.len(), 1);
}

#[tokio::test]
async fn hu36_ca7_deleting_a_thread_closes_its_terminal_and_its_shell() {
    use talo_app::delete_dialog::{Event as Delete, TERMINAL};
    let dir = tempdir().unwrap();
    let mut pump = Pump::default();
    let (mut app, conversation, id) = app_with_cat(&dir, &mut pump).await;
    let shows = |app: &App| iced_test::simulator(app.view()).find(TERMINAL).is_ok();
    pump.send(&mut app, Message::Delete(Delete::Ask));
    assert!(shows(&app));
    // The keyboard is for the question.
    assert!(!app.terminal(&conversation).unwrap().is_focused());
    pump.send(&mut app, Message::Escape);
    assert!(app.delete_question().is_none());
    assert!(app.terminal(&conversation).is_some());

    pump.send(&mut app, Message::Delete(Delete::Ask));
    pump.send(&mut app, Message::Delete(Delete::Confirm));
    assert!(pump.until(&mut app, |app| app.delete_question().is_none()).await);
    assert!(app.terminal(&conversation).is_none());
    assert_eq!(app.selected(), None);
    // What it still says is of nobody.
    type_into(&mut pump, &mut app, id, "x");
    let ended = async { while pump.0.next().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(10), ended)
        .await
        .expect("its shell ended");
}
