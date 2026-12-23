//! HU #30: the rows of what the agent does, in a window without a screen (`common/window.rs`). What
//! they say is tested in talo-core (`tests/activity.rs`).

mod common;

use common::boot;
use common::claude::{chats, finish, open, pull_until, start};
use common::window::Window;
use iced::Size;
use iced_test::selector::id;
use talo_app::Message;
use talo_app::reading::JUMP;
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{Message as ChatMessage, MessageRole, MessageStatus};
use talo_core::services::turns::{ThreadSnapshot, TurnSnapshot};
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1200.0, 700.0);

struct Thread {
    dir: TempDir,
    window: Window,
    id: String,
    messages: Vec<ChatMessage>,
    /// What talo-core would have of the reply.
    turn: TurnSnapshot,
}

/// A thread with `before` messages of mine and a reply that runs and says nothing yet.
async fn running(before: usize) -> Thread {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let created = core.create_conversation(None, "Work".into(), None).await;
    let id = created.unwrap().id;
    let message = |sequence: usize, role, content: String, status| ChatMessage {
        id: format!("m{sequence}"),
        conversation_id: id.clone(),
        sequence: sequence as i64,
        role,
        content,
        status,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let mut messages: Vec<_> = (0..before)
        .map(|n| {
            let content = format!("line {n}");
            message(n, MessageRole::User, content, MessageStatus::Completed)
        })
        .collect();
    let reply = message(
        before,
        MessageRole::Assistant,
        String::new(),
        MessageStatus::Streaming,
    );
    let turn = TurnSnapshot::new(reply.id.clone());
    messages.push(reply);
    let app = boot(dir.path().to_path_buf()).await;
    let mut thread = Thread {
        window: Window::open(app, SIZE).await,
        dir,
        id,
        messages,
        turn,
    };
    thread.window.send(Message::Open(thread.id.clone())).await;
    thread.load(1).await;
    thread
}

impl Thread {
    /// The history as talo-core gives it, up to event `last_event`.
    async fn load(&mut self, last_event: u64) {
        let reply = self.messages.last_mut().unwrap();
        reply.content = self.turn.text();
        reply.status = self.turn.status;
        let loaded = Message::MessagesLoaded {
            conversation_id: self.id.clone(),
            result: Ok(ThreadSnapshot {
                messages: self.messages.clone(),
                last_event,
                turns: vec![self.turn.clone()],
            }),
        };
        self.window.send(loaded).await;
    }

    async fn event(&mut self, part: Option<&str>, event: AgentEvent) {
        self.turn.add(part, &event);
        let next = common::next_event_of(&self.window.app, part, event);
        self.window.send(next).await;
    }

    async fn say(&mut self, part: &str, text: &str) {
        self.event(Some(part), AgentEvent::Delta { text: text.into() })
            .await;
        self.window.send(Message::FlushMarkdown).await;
    }

    /// Action `id`: a command, or the reading of a file of the thread's folder.
    async fn act(&mut self, id: &str, kind: &str, subject: &str, output: Option<&str>) {
        self.act_as(id, kind, subject, "completed", output).await;
    }

    async fn act_as(
        &mut self,
        id: &str,
        kind: &str,
        subject: &str,
        state: &str,
        output: Option<&str>,
    ) {
        let command = kind == "command";
        let event = AgentEvent::Tool {
            id: id.into(),
            name: "Name".into(),
            state: state.into(),
            action: kind.into(),
            title: subject.into(),
            path: (!command).then(|| self.path(subject)),
            command: command.then(|| subject.into()),
            output: output.map(str::to_owned),
            exit_code: None,
            files: Vec::new(),
        };
        self.event(None, event).await;
    }

    /// `file` in the folder where a thread without a repo runs.
    fn path(&self, file: &str) -> String {
        let folder = self.dir.path().join("scratch");
        folder.join(file).display().to_string()
    }

    fn y(&mut self, text: &str) -> f32 {
        self.window
            .visible(text)
            .unwrap_or_else(|| panic!("{text} is visible"))
            .y
    }

    /// Where the text at `item` of the turn is.
    fn text_y(&mut self, item: usize) -> f32 {
        let text = self.window.visible(id(format!("text-{item}")));
        text.expect("the text is visible").y
    }

    fn shows(&mut self, text: &str) -> bool {
        self.window.visible(text).is_some()
    }
}

#[tokio::test]
async fn ca1_a_row_goes_between_the_texts_and_is_updated_in_its_place() {
    let mut thread = running(0).await;
    thread.say("a", "I run the tests.").await;
    thread
        .act_as("1", "command", "cargo test -p talo-core", "running", None)
        .await;
    let started = thread.y("Running cargo test -p talo-core");
    assert!(thread.text_y(0) < started);
    thread.say("b", "\n\nThey pass.").await;
    assert!(started < thread.text_y(2));

    thread
        .act("1", "command", "cargo test -p talo-core", Some("ok"))
        .await;
    assert_eq!(thread.y("Ran cargo test -p talo-core"), started);
    assert!(!thread.shows("Running cargo test -p talo-core"));
    assert_eq!(
        thread.window.app.activity(),
        ["Ran cargo test -p talo-core"]
    );
}

/// #28: what a history that has it all shows is what the events, one by one, did.
#[tokio::test]
async fn ca1_the_history_shows_the_same_rows_in_the_same_places() {
    let mut thread = running(1).await;
    thread.say("a", "I look.").await;
    thread.act("1", "read", "a.rs", None).await;
    thread.act("2", "read", "b.rs", None).await;
    thread.say("b", "\n\nNow I run it.").await;
    thread
        .act_as("3", "command", "cargo run", "running", None)
        .await;
    let places = |thread: &mut Thread| {
        [
            thread.text_y(0),
            thread.y("Read 2 files"),
            thread.text_y(3),
            thread.y("Running cargo run"),
        ]
    };
    let live = places(&mut thread);
    assert!(live.is_sorted(), "{live:?}");

    let last = thread.window.app.chat().unwrap().last_event();
    let id = thread.id.clone();
    thread.window.send(Message::NewConversation).await;
    thread.window.send(Message::Open(id)).await;
    thread.load(last).await;

    assert_eq!(places(&mut thread), live);
    assert_eq!(
        thread.window.app.activity(),
        ["Read 2 files", "Running cargo run"]
    );
}

#[tokio::test]
async fn ca2_a_group_is_one_row_with_paths_relative_to_the_thread() {
    let mut thread = running(0).await;
    thread.act("1", "read", "src/a.rs", None).await;
    let place = thread.y("Read src/a.rs");
    thread.act("2", "read", "b.rs", None).await;
    thread.act("3", "read", "src/a.rs", None).await;
    assert_eq!(thread.y("Read 2 files"), place);
    thread.say("t", "Now c.").await;
    thread.act("4", "read", "c.rs", None).await;
    assert_eq!(thread.window.app.activity(), ["Read 2 files", "Read c.rs"]);
}

#[tokio::test]
async fn ca3_a_click_opens_each_action_with_its_output_and_another_folds_it() {
    let mut thread = running(0).await;
    thread.act("1", "read", "a.rs", Some("fn main() {}")).await;
    thread.act("2", "read", "b.rs", None).await;
    let whole = thread.path("a.rs");
    assert!(!thread.shows(&whole));

    thread.window.press("Read 2 files").await;
    assert!(thread.shows(&whole));
    assert!(thread.shows("fn main() {}"));
    let empty = thread.y("No output");
    assert!(thread.y(&thread.path("b.rs")) < empty);
    // It stays open while the group grows.
    thread.act("3", "read", "c.rs", None).await;
    assert!(thread.shows("fn main() {}"));

    thread.window.press("Read 3 files").await;
    assert!(!thread.shows("fn main() {}"));
    assert!(!thread.shows("No output"));
}

#[tokio::test]
async fn ca3_a_long_output_takes_288_px_and_scrolls() {
    let mut thread = running(0).await;
    let output: String = (0..200).map(|n| format!("out {n}\n")).collect();
    thread.act("1", "command", "seq", Some(&output)).await;
    thread.window.press("Ran seq").await;
    let detail = thread.window.visible(id("detail")).unwrap();
    assert_eq!(detail.height, 288.0);
    thread.window.wheel_at(detail.center(), -100_000.0).await;
    let end = thread.window.visible(id("copy-output"));
    assert!(end.is_none(), "it scrolled to its end");
    // A short one takes what it needs.
    thread.act("2", "read", "a.rs", Some("one line")).await;
    thread.window.press("Ran seq").await;
    thread.window.press("Read a.rs").await;
    assert!(thread.window.visible(id("detail")).unwrap().height < 120.0);
}

#[tokio::test]
async fn hu35_ca6_copy_takes_only_the_output_of_its_command() {
    let mut thread = running(0).await;
    thread
        .act("1", "command", "ls", Some("  a.rs\n  b.rs\n"))
        .await;
    thread.act("2", "command", "true", None).await;
    thread.window.press("Ran 2 commands").await;
    thread.window.press(id("copy-output")).await;
    assert_eq!(thread.window.copied, ["  a.rs\n  b.rs\n"]);
    assert!(thread.shows("Copied"));
}

#[tokio::test]
async fn hu35_the_end_stays_in_sight_while_rows_appear_group_and_open() {
    let mut thread = running(40).await;
    for n in 0..4 {
        thread
            .act(&n.to_string(), "command", "ls", Some("a\nb\nc"))
            .await;
        assert!(thread.window.at_end());
    }
    thread.window.press("Ran 4 commands").await;
    assert!(thread.window.at_end());
    thread.say("t", &"another line\n\n".repeat(20)).await;
    thread.act("5", "read", "a.rs", None).await;
    assert!(thread.window.at_end());
    assert!(!thread.shows(JUMP));
}

#[tokio::test]
async fn hu35_what_is_read_does_not_move_when_rows_appear_and_group() {
    let mut thread = running(60).await;
    thread.window.wheel(1500.0).await;
    let line = (0..60)
        .map(|n| format!("line {n}"))
        .find(|line| {
            let bounds = thread.window.visible(line.as_str());
            bounds.is_some_and(|bounds| bounds.y > 100.0)
        })
        .unwrap();
    let place = thread.y(&line);
    for n in 0..5 {
        thread.act(&n.to_string(), "command", "ls", Some("a")).await;
        thread.say(&n.to_string(), "more text").await;
    }
    assert_eq!(thread.y(&line), place);
    assert!(thread.shows(JUMP));
}

/// With a real run. The app does not hear of the end of a turn it stops until its history says it.
#[tokio::test]
async fn ca1_a_command_in_progress_when_i_stop_says_stopped() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let mut sending = start(&mut app, "pide permiso");
    for message in pull_until(&mut sending, |text| text.contains("Approval")).await {
        let _ = app.update(message);
    }
    assert_eq!(app.activity(), ["Running touch a.txt && echo ok"]);
    let stop = app.update(Message::Stop);
    common::run(&mut app, stop).await;
    while let Some(message) = iced::futures::StreamExt::next(&mut sending).await {
        let ended = matches!(message, Message::Finished { .. });
        let task = app.update(message);
        if ended {
            // Its history is not loaded yet.
            assert_eq!(app.activity(), ["Stopped touch a.txt && echo ok"]);
        }
        common::run(&mut app, task).await;
    }
    assert_eq!(app.activity(), ["Stopped touch a.txt && echo ok"]);
    // The rows of a turn stay when another one starts.
    let again = start(&mut app, "hola");
    finish(&mut app, again).await;
    assert!(app.activity().is_empty());
    open(&mut app, &ids[0]).await;
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("Stopped touch a.txt && echo ok").is_some());
}
