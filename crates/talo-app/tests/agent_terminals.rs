//! HU #4: agents of the command line as threads, as the window uses them.
//!
//! The agents are scripts: `HOME`, with its `config.toml`, and `PATH` are set once, before any of them.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use common::boot;
use common::claude::outputs;
use common::window::Window;
use iced::Size;
use iced::futures::stream::BoxStream;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced_test::selector::id;
use talo_app::agent_terminals::{self, Event};
use talo_app::choices::{Control, Event as Choice, Pick};
use talo_app::sidebar::ThreadRow;
use talo_app::{App, Message, close_dialog, delete_dialog, thread_menu};
use talo_core::services::thread_state::State;
use talo_terminal::{Event as TerminalEvent, EventKind, TerminalSession};
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1200.0, 800.0);
const CONFIG: &str = r#"
[agents.claude]
command = ["claude", "--model", "opus"]

[agents.aider]
command = "aider"

[agents.fails]
name = "Fails"
command = ["sh", "-c", "echo last words; exit 1"]

[agents.deaf]
command = ["sh", "-c", "trap '' TERM; echo ready; while :; do sleep 0.05; done"]

[agents.broken]
name = "Broken"
command = ["broken"]

[agents.gone]
name = "Gone"
command = ["gone-hu4"]
"#;
/// It says how it was started, and ends when it is told a code.
const AGENT: &str = "#!/bin/sh\necho \"args: $*\"\necho \"in: $(pwd) [$CLAUDECODE]\"\nread code\nexit $code\n";

fn env() {
    static ENV: OnceLock<TempDir> = OnceLock::new();
    ENV.get_or_init(|| {
        let home = tempdir().unwrap();
        let config = home.path().join(".config/agent-deck");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("config.toml"), CONFIG).unwrap();
        for name in ["claude", "codex"] {
            let file = home.path().join(name);
            fs::write(&file, AGENT).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let broken = home.path().join("broken");
        fs::write(&broken, [0xcf, 0xfa, 0xed, 0xfe, 0, 0, 0, 0]).unwrap();
        fs::set_permissions(&broken, fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, inside the OnceLock, before any test of this binary starts a program.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("HOME", home.path());
            std::env::set_var("PATH", format!("{}:/usr/bin:/bin", home.path().display()));
            std::env::set_var("CLAUDECODE", "1");
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        home
    });
}

struct Place {
    window: Window,
    folder: TempDir,
    data: TempDir,
}

/// The empty thread, in a folder.
async fn place() -> Place {
    env();
    let (data, folder) = (tempdir().unwrap(), tempdir().unwrap());
    let git = std::process::Command::new("git").args(["init", "-q"]).current_dir(folder.path()).status();
    assert!(git.unwrap().success());
    let app = boot(data.path().to_path_buf()).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::NewConversation).await;
    window.send(Message::FolderPicked(Some(folder.path().to_path_buf()))).await;
    Place { window, folder, data }
}

fn screen(session: &TerminalSession) -> String {
    let rows = 0..session.grid().rows.len() as u16;
    rows.map(|y| session.grid().row_text(y)).filter(|row| !row.is_empty()).collect::<Vec<_>>().join("\n")
}

impl Place {
    fn app(&self) -> &App {
        &self.window.app
    }

    fn thread(&self) -> String {
        self.app().selected().expect("a thread is open").to_owned()
    }

    fn session(&self) -> &TerminalSession {
        self.app().agent_terminal(&self.thread()).expect("its terminal")
    }

    fn rows(&self) -> Vec<ThreadRow<'_>> {
        let threads = self.app().threads();
        [threads.pinned, threads.active, threads.working, threads.settled].concat()
    }

    /// The state of the only thread and what its row says.
    fn row(&self) -> (State, String) {
        let rows = self.rows();
        assert_eq!(rows.len(), 1);
        (rows[0].state, rows[0].label.clone())
    }

    fn sees(&mut self, text: &str) -> bool {
        let now = Instant::now();
        self.window.next_frame(now);
        self.window.next_frame(now + Duration::from_secs(1));
        self.window.seen(text).is_some()
    }

    async fn choose(&mut self, agent: &str) {
        self.window.send(Message::Choices(Choice::Toggle(Control::Model))).await;
        self.window.send(Message::Choices(Choice::Pick(Pick::Terminal(agent.into())))).await;
    }

    async fn start(&mut self, agent: &str) {
        self.choose(agent).await;
        self.begin().await;
    }

    /// `Start`, until its thread is there or it says why not.
    async fn begin(&mut self) {
        self.window.press(id(agent_terminals::START_BUTTON)).await;
        self.until(|place| place.app().chat().is_some() || place.app().notice().is_some()).await;
    }

    async fn until(&mut self, done: impl Fn(&Place) -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while !done(self) {
            assert!(Instant::now() < end, "it never happens: {:?}", self.rows());
            self.window.wait(Duration::from_millis(5)).await;
        }
    }

    async fn shows(&mut self, text: &str) {
        self.until(|place| screen(place.session()).contains(text)).await;
    }

    /// Types in the terminal, through the window: only if it has the keyboard.
    async fn write_line(&mut self, text: &str) {
        self.window.write(text).await;
        let enter = keyboard::Event::KeyPressed {
            key: Key::Named(key::Named::Enter),
            modified_key: Key::Named(key::Named::Enter),
            physical_key: key::Physical::Code(key::Code::Enter),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: Some("\r".into()),
            repeat: false,
        };
        self.window.key(enter).await;
    }

    async fn ended(&mut self) {
        self.until(|place| place.session().is_closed()).await;
    }
}

#[tokio::test]
async fn ca1_ca2_start_creates_the_thread_with_its_terminal() {
    let mut place = place().await;
    place.window.send(Message::Choices(Choice::Toggle(Control::Model))).await;
    let options = place.app().menu_options();
    // Without the one that is wrong, that is told (CA4).
    assert!(options.ends_with(&["Claude Code", "Codex", "Gemini", "Fails", "deaf", "Broken", "Gone"].map(String::from)));
    assert_eq!(place.window.count(agent_terminals::GROUP), 1);
    let warning = "Invalid agent \"aider\" in config.toml: command must be a non-empty list of strings";
    assert_eq!(place.window.count(warning), 1);
    place.window.send(Message::Choices(Choice::Pick(Pick::Terminal("codex".into())))).await;
    assert_eq!(place.app().model_label().as_deref(), Some("Codex"));
    assert_eq!(place.app().permission(), None);
    assert!(place.sees(&agent_terminals::note("Codex")));
    assert!(place.app().threads().active.is_empty(), "nothing yet");

    place.begin().await;
    place.shows("args:").await;
    let folder = place.folder.path().canonicalize().unwrap();
    let text = screen(place.session()).replace('\n', "");
    // In its folder, and not as part of the session this one may be in.
    assert!(text.contains(&format!("in: {} []", folder.display())), "{text}");
    assert!(place.session().is_focused());
    assert!(place.window.visible(id(agent_terminals::SCREEN)).unwrap().height > 400.0);
    assert!(place.window.visible(id("composer")).is_none());
    let chat = place.app().chat().unwrap();
    assert_eq!((chat.conversation.title.as_str(), chat.messages.len()), ("Codex", 0));
    assert_eq!(place.row(), (State::Running, "Running".into()));
    assert!(place.sees("Running"));

    // Another one can have the same title.
    place.window.send(Message::NewConversation).await;
    place.start("codex").await;
    place.shows("args:").await;
    let titles: Vec<_> = place.rows().iter().map(|row| row.conversation.title.clone()).collect();
    assert_eq!(titles, ["Codex", "Codex"]);
    // Each one has its own keyboard.
    place.write_line("0").await;
    place.ended().await;
    let states: Vec<_> = place.rows().iter().map(|row| row.state).collect();
    assert!(states.contains(&State::Running) && states.contains(&State::Exited));
}

#[tokio::test]
async fn ca1_a_model_takes_the_place_of_an_agent_and_a_chat_has_none() {
    let mut place = place().await;
    place.choose("codex").await;
    place.window.send(Message::Send).await;
    assert!(place.rows().is_empty() && place.app().chat().is_none());
    place.window.send(Message::Choices(Choice::Toggle(Control::Model))).await;
    place.window.send(Message::Choices(Choice::Pick(Pick::Model(None)))).await;
    assert!(place.app().chosen_terminal().is_none());
    assert!(place.window.visible(id("composer-field")).is_some());

    let core = talo_core::Core::initialize(place.data.path().to_path_buf()).unwrap();
    let chat = core.create_conversation(None, "chat".into(), None).await.unwrap();
    let app = boot(place.data.path().to_path_buf()).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(chat.id)).await;
    window.send(Message::Choices(Choice::Toggle(Control::Model))).await;
    assert!(!window.app.menu_options().contains(&"Codex".to_owned()));
}

#[tokio::test]
async fn ca5_what_cannot_start_creates_nothing_and_stays_chosen() {
    let mut place = place().await;
    place.start("gone").await;
    assert_eq!(place.app().notice(), Some("Could not start Gone: \"gone-hu4\" was not found"));
    assert!(place.sees("Could not start Gone: \"gone-hu4\" was not found"));
    assert_eq!(place.app().model_label().as_deref(), Some("Gone"));
    fs::remove_dir_all(place.folder.path()).unwrap();
    place.start("codex").await;
    place.until(|place| place.app().notice().is_some_and(|notice| notice.contains("folder"))).await;
    let notice = place.app().notice().unwrap().to_owned();
    assert!(notice.starts_with("The folder does not exist: "), "{notice}");
    assert!(place.rows().is_empty() && place.app().chat().is_none());
}

#[tokio::test]
async fn ca6_how_it_ended_is_told_and_it_can_run_again() {
    let mut place = place().await;
    place.start("fails").await;
    place.ended().await;
    assert_eq!(place.row(), (State::Failed, "Failed".into()));
    assert!(place.sees("Exited with code 1") && place.sees(agent_terminals::RESTART));
    assert!(!place.sees(agent_terminals::RESUME));
    assert!(screen(place.session()).contains("last words"));
    let (thread, before) = (place.thread(), place.session().id());
    place.window.press(agent_terminals::RESTART.to_owned()).await;
    place.until(|place| place.session().id() != before).await;
    place.ended().await;
    assert_eq!((place.thread(), place.rows().len()), (thread, 1));

    // It is remembered.
    let app = boot(place.data.path().to_path_buf()).await;
    let threads = app.threads();
    assert_eq!(threads.active[0].state, State::Failed);
}

#[tokio::test]
async fn ca6_a_code_0_is_exited() {
    let mut place = place().await;
    place.start("codex").await;
    place.shows("args:").await;
    assert!(!place.sees(agent_terminals::RESTART));
    place.write_line("0").await;
    place.ended().await;
    assert_eq!(place.row(), (State::Exited, "Exited".into()));
    assert!(place.sees("Exited with code 0"));
    // Codex says its session to nobody yet (CA8).
    assert!(!place.sees(agent_terminals::RESUME));
}

#[tokio::test]
async fn ca7_the_user_stops_it_from_its_menu() {
    let mut place = place().await;
    place.start("codex").await;
    place.shows("args:").await;
    assert!(!place.app().can_delete());
    place.window.press(id(thread_menu::MORE)).await;
    assert!(place.sees(delete_dialog::BLOCKED));
    place.window.press(agent_terminals::STOP.to_owned()).await;
    place.ended().await;
    assert_eq!(place.row(), (State::Exited, "Exited".into()));
    assert!(place.sees(agent_terminals::STOPPED));
    assert!(place.app().can_delete());
    // There is nothing to stop now.
    place.window.press(id(thread_menu::MORE)).await;
    assert!(!place.sees(agent_terminals::STOP));
}

#[tokio::test]
async fn ca7_closing_asks_and_stops_them_and_they_are_exited_later() {
    let mut place = place().await;
    place.start("claude").await;
    place.shows("args:").await;
    let close = Message::CloseRequested(iced::window::Id::unique());
    place.window.send(close.clone()).await;
    assert!(place.sees(&close_dialog::title(1)));
    place.window.send(Message::CancelClose).await;
    assert!(!place.app().exiting() && !place.session().is_closed());
    place.window.send(close).await;
    place.window.send(Message::StopAndClose).await;
    place.until(|place| place.app().exiting()).await;

    let app = boot(place.data.path().to_path_buf()).await;
    let mut place = Place { window: Window::open(app, SIZE).await, ..place };
    assert_eq!(place.row(), (State::Exited, "Exited".into()));
    let thread = place.rows()[0].conversation.id.clone();
    place.window.send(Message::Open(thread)).await;
    assert!(place.sees("The agent stopped when Talo closed"));
    assert!(place.sees(agent_terminals::RESTART) && place.sees(agent_terminals::RESUME));
}

#[tokio::test]
async fn ca7_one_that_does_not_listen_is_ended() {
    let mut place = place().await;
    place.start("deaf").await;
    place.shows("ready").await;
    let began = Instant::now();
    let stop = Message::AgentTerminal(Event::Stop(place.thread()));
    place.window.send(stop.clone()).await;
    place.window.send(stop).await;
    assert!(!place.session().is_closed());
    place.ended().await;
    assert!(began.elapsed() >= agent_terminals::GRACE);
    assert_eq!(place.row().0, State::Exited);
}

#[tokio::test]
async fn ca8_claude_goes_on_with_its_session() {
    let mut place = place().await;
    place.start("claude").await;
    place.shows("args:").await;
    let args = |place: &Place| {
        let text = screen(place.session()).replace('\n', "");
        let start = text.find("args: ").unwrap() + "args: ".len();
        text[start..text.find("in: ").unwrap()].to_owned()
    };
    place.shows("in:").await;
    let first = args(&place);
    let session = first.strip_prefix("--model opus --session-id ").expect(&first).to_owned();
    assert_eq!(session.len(), 36);
    place.write_line("0").await;
    place.ended().await;
    assert!(place.sees(agent_terminals::RESUME));
    let before = place.session().id();
    place.window.press(agent_terminals::RESUME.to_owned()).await;
    place.until(|place| place.session().id() != before).await;
    place.shows("in:").await;
    assert_eq!(args(&place), format!("--model opus --resume {session}"));
    assert_eq!(place.row().0, State::Running);
    assert!(place.session().is_focused());
    // `Restart` is another session.
    place.write_line("0").await;
    place.ended().await;
    let before = place.session().id();
    place.window.press(agent_terminals::RESTART.to_owned()).await;
    place.until(|place| place.session().id() != before).await;
    place.shows("in:").await;
    assert!(args(&place).starts_with("--model opus --session-id ") && !args(&place).contains(&session));
}

#[tokio::test]
async fn the_keyboard_goes_back_to_the_agent_as_the_panel_closes() {
    let mut place = place().await;
    place.start("codex").await;
    place.shows("args:").await;
    place.window.send(Message::ToggleTerminal).await;
    let thread = place.thread();
    assert!(!place.session().is_focused());
    assert!(place.app().terminal(&thread).unwrap().is_focused());
    place.window.send(Message::ToggleTerminal).await;
    assert!(place.session().is_focused());
    // Another thread, and back.
    place.window.send(Message::NewConversation).await;
    place.window.send(Message::Open(thread)).await;
    assert!(place.session().is_focused());
    // A paste with lines is asked about here too.
    let id = place.session().id();
    let paste = EventKind::Paste(Some("a\nb".into()));
    place.window.send(Message::Terminal(TerminalEvent { id, kind: paste })).await;
    assert!(place.session().pending_paste().is_some());
    assert!(place.sees(talo_app::paste_dialog::BODY));
}

/// What `event` goes on with, not given to the app yet.
fn begun(place: &mut Place, event: Event) -> BoxStream<'static, Message> {
    outputs(place.window.app.update(Message::AgentTerminal(event)))
}

#[tokio::test]
async fn ca6_a_thread_whose_agent_is_about_to_run_again_is_not_deleted() {
    let mut place = place().await;
    place.start("fails").await;
    place.ended().await;
    assert!(place.app().can_delete());
    let thread = place.thread();
    let run = begun(&mut place, Event::Restart { thread, resumes: false });
    assert!(!place.app().can_delete());
    place.window.finish(run).await;
}

#[tokio::test]
async fn ca7_one_stopped_by_the_user_as_the_app_closes_says_so_later() {
    let mut place = place().await;
    place.start("deaf").await;
    place.shows("ready").await;
    place.window.send(Message::AgentTerminal(Event::Stop(place.thread()))).await;
    assert_eq!(place.row().0, State::Running);
    place.window.send(Message::CloseRequested(iced::window::Id::unique())).await;
    place.window.send(Message::StopAndClose).await;
    place.until(|place| place.app().exiting()).await;

    let app = boot(place.data.path().to_path_buf()).await;
    let mut place = Place { window: Window::open(app, SIZE).await, ..place };
    let thread = place.rows()[0].conversation.id.clone();
    place.window.send(Message::Open(thread)).await;
    assert!(place.sees(agent_terminals::STOPPED));
}

#[tokio::test]
async fn ca7_no_agent_starts_while_the_app_closes() {
    let mut place = place().await;
    place.start("fails").await;
    place.ended().await;
    let (thread, before) = (place.thread(), place.session().id());
    let run = begun(&mut place, Event::Restart { thread, resumes: false });
    place.window.send(Message::CloseRequested(iced::window::Id::unique())).await;
    assert!(place.sees(&close_dialog::title(1)));
    let closing = place.window.app.update(Message::StopAndClose);
    place.window.finish(run).await;
    assert_eq!(place.session().id(), before);
    place.window.finish(outputs(closing)).await;
    place.until(|place| place.app().exiting()).await;
}

#[tokio::test]
async fn ca7_one_that_starts_under_the_question_leaves_it_the_keyboard() {
    let mut place = place().await;
    place.start("fails").await;
    place.ended().await;
    let thread = place.thread();
    let run = begun(&mut place, Event::Restart { thread, resumes: false });
    place.window.send(Message::CloseRequested(iced::window::Id::unique())).await;
    let before = place.session().id();
    place.window.finish(run).await;
    assert_ne!(place.session().id(), before);
    assert!(!place.session().is_focused());
}

#[tokio::test]
async fn ca6_one_that_cannot_run_is_failed_also_later() {
    let mut place = place().await;
    place.start("broken").await;
    place.until(|place| place.row().0 == State::Failed).await;
    place.window.wait(Duration::from_millis(200)).await;

    let app = boot(place.data.path().to_path_buf()).await;
    let mut place = Place { window: Window::open(app, SIZE).await, ..place };
    assert_eq!(place.row().0, State::Failed);
    // The question calls it by its name, though nothing read the agents before.
    let thread = place.rows()[0].conversation.id.clone();
    place.window.send(Message::Open(thread)).await;
    place.window.send(Message::Delete(delete_dialog::Event::Ask)).await;
    assert!(place.sees(&delete_dialog::body("Broken")));
}
