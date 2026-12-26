//! HU #30: the rows of what the agent does, in a window without a screen (`common/window.rs`). What
//! they say is tested in talo-core (`tests/activity.rs`).

mod common;

use common::boot;
use std::time::{Duration, SystemTime};

use common::claude::{chats, finish, open, pull_until, start};
use common::window::Window;
use iced::Size;
use iced::futures::StreamExt;
use iced::futures::stream::BoxStream;
use iced_test::selector::id;
use talo_app::Message;
use talo_app::delete_dialog::Event;
use talo_app::reading::JUMP;
use talo_app::requests::EXPIRED;
use talo_core::Core;
use talo_core::agents::{AgentEvent, AgentTask};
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
        model_id: None,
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
                ..ThreadSnapshot::default()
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
            approved: false,
        };
        self.event(None, event).await;
    }

    /// Change `id`, of `path`, that failed or not.
    async fn change(&mut self, id: &str, path: &str, failed: bool) {
        let event = AgentEvent::Tool {
            id: id.into(),
            name: "Edit".into(),
            state: if failed { "error" } else { "completed" }.into(),
            action: "edit".into(),
            title: path.into(),
            path: Some(path.into()),
            command: None,
            output: None,
            exit_code: None,
            files: (!failed).then(|| path.into()).into_iter().collect(),
            approved: false,
        };
        self.event(None, event).await;
    }

    async fn tasks(&mut self, tasks: &[(&str, &str)]) {
        let task = |(n, (label, state)): (usize, &(&str, &str))| AgentTask {
            id: n.to_string(),
            label: (*label).into(),
            state: (*state).into(),
        };
        let tasks = tasks.iter().enumerate().map(task).collect();
        self.event(None, AgentEvent::Tasks { tasks }).await;
    }

    /// The turn ends, as the history says it.
    async fn end(&mut self, status: MessageStatus) {
        self.turn.end(status);
        self.turn.took = Some(Duration::ZERO);
        let last = self.window.app.chat().unwrap().last_event();
        self.load(last + 1).await;
    }

    /// `file` in the folder where a thread without a repo runs.
    fn path(&self, file: &str) -> String {
        // The agent says its folder without links, as `getcwd` does.
        let folder = self.dir.path().canonicalize().unwrap().join("scratch");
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
    while let Some(message) = sending.next().await {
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
    let line = &*line(&mut window, "Stopped after", "");
    window.press(line).await;
    assert!(window.visible("Stopped touch a.txt && echo ok").is_some());
}

/// The line of a turn: how it ended, the few seconds that it really took, and `rest`.
fn line(window: &mut Window, how: &str, rest: &str) -> String {
    (0..60)
        .map(|seconds| format!("{how} {seconds}s{rest}"))
        .find(|line| window.visible(line.as_str()).is_some())
        .expect("the turn has its line")
}

/// A thread whose fake `claude` was sent `text`, in a window.
struct Run {
    dir: TempDir,
    window: Window,
    id: String,
    sending: BoxStream<'static, Message>,
    /// Just after it was sent.
    started: SystemTime,
}

async fn run(text: &str) -> Run {
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, text);
    let started = SystemTime::now();
    Run {
        dir,
        window: Window::open(app, SIZE).await,
        id: ids[0].clone(),
        sending,
        started,
    }
}

impl Run {
    async fn until(&mut self, last: &str) {
        for message in pull_until(&mut self.sending, |text| text.contains(last)).await {
            self.window.send(message).await;
        }
    }

    async fn end(&mut self) {
        while let Some(message) = self.window.next(&mut self.sending).await {
            self.window.send(message).await;
        }
        self.window.wait(Duration::from_millis(500)).await;
    }

    /// `seconds` passed since it was sent.
    async fn pass(&mut self, seconds: u64) {
        let now = self.started + Duration::from_secs(seconds);
        self.window.send(Message::Tick(now)).await;
    }

    fn line(&mut self, how: &str, rest: &str) -> String {
        line(&mut self.window, how, rest)
    }

    fn sqlite(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.dir.path().join("talo.db")).unwrap()
    }

    /// Another app on the same data shows the thread. This one stays as it is: with a run, it is as
    /// if it had died.
    async fn reopened(&self) -> Window {
        let mut app = boot(self.dir.path().to_path_buf()).await;
        open(&mut app, &self.id).await;
        Window::open(app, SIZE).await
    }

    fn shows(&mut self, text: &str) -> bool {
        self.window.visible(text).is_some()
    }

    fn texts(&mut self) -> Vec<bool> {
        (0..6)
            .map(|item| self.window.visible(id(format!("text-{item}"))).is_some())
            .collect()
    }
}

#[tokio::test]
async fn ca4_the_time_advances_with_each_second_and_only_while_it_runs() {
    let mut run = run("corre").await;
    assert!(run.shows("Working for 0s"));
    run.until("Tool").await;
    run.pass(45).await;
    assert!(run.shows("Working for 45s"));
    run.pass(130).await;
    assert!(run.shows("Working for 2m 10s"));
    assert!(run.window.app.ticks());

    run.window.send(Message::Stop).await;
    run.end().await;
    assert!(!run.window.app.ticks());
    assert!(!run.shows("Working for 2m 10s"));
}

#[tokio::test]
async fn a_reply_that_says_nothing_yet_has_dots_until_it_does() {
    let mut run = run("corre").await;
    assert!(run.window.visible(id("silent")).is_some());
    assert!(run.window.moves());
    run.until("Tool").await;
    assert!(run.window.visible(id("silent")).is_none());
    assert!(run.window.moves(), "it still works");

    run.window.send(Message::Stop).await;
    run.end().await;
    assert!(run.window.visible(id("silent")).is_none());
}

#[tokio::test]
async fn a_message_comes_in_with_more_frames_and_then_they_stop() {
    // As if no time had passed since it was sent.
    let sent = std::time::Instant::now();
    let mut run = run("corre").await;
    let next = run.window.next_frame(sent).unwrap();
    assert_eq!(next - sent, Duration::from_millis(16));

    // With less motion it is in its place at once.
    let less = |less| Message::ByProject(talo_app::by_project::Event::LessMotion(less));
    run.window.send(less(true)).await;
    let next = run.window.next_frame(sent);
    assert!(next.is_none_or(|next| next - sent > Duration::from_millis(100)), "{next:?}");
    run.window.send(less(false)).await;

    // Then only the frames of what goes on: one each 80 ms.
    let later = std::time::Instant::now() + Duration::from_secs(1);
    let next = run.window.next_frame(later).unwrap();
    let after = run.window.next_frame(next).unwrap();
    assert_eq!(after - next, Duration::from_millis(80));
    run.until("Tool").await;
    run.window.send(Message::Stop).await;
    run.end().await;
}

#[tokio::test]
async fn ca5_what_it_did_folds_and_a_click_opens_it() {
    let mut run = run("trabaja").await;
    run.end().await;

    let line = &*run.line("Worked for", " · 1 failed");
    // The last text, once: the one of the history is the same.
    assert_eq!(run.texts(), [false, false, false, false, true, false]);
    assert!(run.window.visible(id("reply")).is_some());
    assert!(!run.shows("Read a.rs"));

    run.window.press(line).await;
    assert_eq!(run.texts(), [true, false, false, false, true, false]);
    assert!(run.shows("Read a.rs"));
    run.window.press(line).await;
    assert_eq!(run.texts(), [false, false, false, false, true, false]);
    assert!(!run.shows("Read a.rs"));
}

#[tokio::test]
async fn ca5_a_stopped_turn_says_when_and_its_command_is_not_running() {
    let mut run = run("corre").await;
    run.until("Tool").await;
    run.window.send(Message::Stop).await;
    run.end().await;
    let line = &*run.line("Stopped after", "");
    run.window.press(line).await;
    assert!(run.shows("Stopped sleep 20"));
    assert_eq!(run.window.app.activity(), ["Stopped sleep 20"]);
}

#[tokio::test]
async fn ca5_a_turn_that_failed_says_it() {
    let mut thread = running(0).await;
    thread.act("1", "command", "ls", None).await;
    thread.end(MessageStatus::Failed).await;
    assert!(thread.shows("Failed after 0s"));
    assert!(!thread.shows("Ran ls"));
}

#[tokio::test]
async fn ca5_a_turn_without_tools_has_no_line() {
    let mut run = run("hola").await;
    run.end().await;
    assert!(run.window.visible(id("reply")).is_some());
    assert!(!run.shows("Worked for 0s"));
}

#[tokio::test]
async fn ca6_the_tasks_are_one_row_that_opens() {
    let mut thread = running(0).await;
    let (done, active, pending) = ("completed", "active", "pending");
    thread.tasks(&[("a", active), ("b", pending)]).await;
    let place = thread.y("Tasks 0/2 · a");
    thread.act("1", "command", "ls", None).await;
    thread
        .tasks(&[
            ("a", done),
            ("b", done),
            ("c", active),
            ("d", pending),
            ("e", pending),
        ])
        .await;
    assert_eq!(thread.y("Tasks 2/5 · c"), place);
    assert_eq!(thread.window.app.activity(), ["Tasks 2/5 · c", "Ran ls"]);
    assert!(!thread.shows("In progress"));

    thread.window.press("Tasks 2/5 · c").await;
    for text in [
        "a",
        "b",
        "c",
        "d",
        "e",
        "Completed",
        "In progress",
        "Pending",
    ] {
        assert!(thread.shows(text), "{text}");
    }
    assert!(thread.window.visible(id("copy-output")).is_none());
}

#[tokio::test]
async fn ca7_the_files_are_shown_when_the_turn_ends() {
    let mut thread = running(0).await;
    let (a, b) = (thread.path("src/a.rs"), thread.path("b.rs"));
    thread.change("1", &a, false).await;
    thread.change("2", &a, false).await;
    thread.change("3", &b, true).await;
    thread.change("4", "/elsewhere/c.rs", false).await;
    assert!(thread.window.visible(id("changed")).is_none());
    thread.say("t", "Done.").await;
    thread.end(MessageStatus::Completed).await;
    let text = thread.text_y(4);
    assert!(thread.y("Changed 2 files") > text);
    assert!(thread.shows("src/a.rs"));
    assert!(thread.shows("/elsewhere/c.rs"));
    assert!(!thread.shows("b.rs"));
}

#[tokio::test]
async fn ca7_the_files_of_a_real_run_are_relative_to_its_folder() {
    let mut run = run("trabaja").await;
    run.end().await;
    assert!(run.shows("Changed 1 file"));
    assert!(run.shows("src/lib.rs"));
}

#[tokio::test]
async fn ca8_a_subagent_is_a_row_with_its_state() {
    let mut thread = running(0).await;
    let name = "Review the tests";
    thread.act_as("1", "subagent", name, "running", None).await;
    let place = thread.y(name);
    assert_eq!(thread.y("· Running"), place);
    thread
        .act_as("1", "subagent", name, "completed", Some("All good."))
        .await;
    assert_eq!(thread.y(name), place);
    assert_eq!(thread.y("· Done"), place);
    thread.act_as("2", "subagent", "Other", "error", None).await;
    assert_eq!(thread.y("· Failed"), thread.y("Other"));
    thread.window.press(name).await;
    assert!(thread.shows("All good."));
}

/// How it went goes next to a short label, and stays whole when a long one is cut.
#[tokio::test]
async fn ca1_ca8_a_long_row_still_says_how_it_went() {
    let mut thread = running(0).await;
    let long = "cargo test --workspace --no-fail-fast ".repeat(8);
    let long = long.trim_end();
    thread.act_as("1", "command", "make", "error", None).await;
    let label = thread.window.visible("Ran make").unwrap();
    let note = thread.window.visible("· failed").unwrap();
    assert!((4.0..=12.0).contains(&(note.x - label.x - label.width)));
    let whole = note.width;

    let mut thread = running(0).await;
    for width in [1200.0, 760.0] {
        thread.window.resize(Size::new(width, 700.0)).await;
        for (kind, state, label, note) in [
            ("command", "error", format!("Ran {long}"), "· failed"),
            ("subagent", "running", long.to_owned(), "· Running"),
            ("subagent", "error", long.to_owned(), "· Failed"),
        ] {
            thread.act_as(kind, kind, long, state, None).await;
            let label = thread.window.visible(label.as_str()).unwrap();
            let seen = thread.window.visible(note).unwrap();
            assert!(seen.x >= label.x + label.width, "{note} is under the label");
            assert!(seen.width >= whole - 1.0, "{note} is cut: {seen:?}");
            assert!(label.width > 100.0);
        }
    }
}

/// #28: the end told by the events and by a history that has it all look the same.
#[tokio::test]
async fn hu28_the_history_of_an_ended_turn_shows_what_its_events_did() {
    let mut thread = running(1).await;
    thread.say("a", "I look.").await;
    thread.tasks(&[("a", "completed")]).await;
    thread.change("1", "/c.rs", false).await;
    thread.say("b", "\n\nDone.").await;
    thread.event(None, AgentEvent::Completed).await;
    // Nobody said how long it took.
    let line = "Worked";
    let places =
        |thread: &mut Thread| [thread.y(line), thread.text_y(3), thread.y("Changed 1 file")];
    let live = places(&mut thread);
    assert!(live.is_sorted(), "{live:?}");

    let id = thread.id.clone();
    let last = thread.window.app.chat().unwrap().last_event();
    thread.window.send(Message::NewConversation).await;
    thread.window.send(Message::Open(id)).await;
    thread.load(last).await;
    assert_eq!(places(&mut thread), live);
}

#[tokio::test]
async fn hu35_the_end_stays_in_sight_when_the_turn_folds() {
    let mut thread = running(40).await;
    for n in 0..30 {
        thread.say(&n.to_string(), "\n\nI go on.").await;
        thread.act(&format!("c{n}"), "command", "ls", None).await;
    }
    thread.say("end", "\n\nDone.").await;
    thread.end(MessageStatus::Completed).await;
    assert!(thread.window.at_end());
    assert!(!thread.shows(JUMP));
    assert!(thread.shows("Worked for 0s"));
}

#[tokio::test]
async fn hu35_what_is_read_does_not_move_when_the_turn_ends() {
    let mut thread = running(10).await;
    for n in 0..40 {
        thread.say(&n.to_string(), "\n\nI go on.").await;
        thread
            .act(&n.to_string(), "command", &format!("ls {n}"), None)
            .await;
    }
    thread.say("end", "\n\nDone.").await;
    thread.window.wheel(600.0).await;
    let row = (0..40)
        .map(|n| format!("Ran ls {n}"))
        .find(|row| {
            let bounds = thread.window.visible(row.as_str());
            bounds.is_some_and(|bounds| bounds.y > 100.0)
        })
        .unwrap();
    let place = thread.y(&row);
    thread.end(MessageStatus::Completed).await;
    assert_eq!(thread.y(&row), place);

    // Back at the end it folds.
    thread.window.press(JUMP).await;
    assert!(thread.shows("Worked for 0s"));
    assert!(thread.window.at_end());
}

#[tokio::test]
async fn hu35_what_i_open_in_an_ended_turn_stays_where_i_clicked() {
    let mut thread = running(40).await;
    let output = "out\n".repeat(200);
    for n in 0..5 {
        thread.say(&n.to_string(), "\n\nI go on.").await;
        thread
            .act(&n.to_string(), "command", "ls", Some(&output))
            .await;
    }
    thread.say("end", &"\n\nDone.".repeat(8)).await;
    // Its words arrive.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    thread.end(MessageStatus::Completed).await;
    let place = thread.y("Worked for 0s");
    thread.window.press("Worked for 0s").await;
    assert_eq!(thread.y("Worked for 0s"), place);
    thread.window.press("Worked for 0s").await;
    assert!(thread.window.at_end());
    assert!(!thread.shows(JUMP));
}

#[tokio::test]
async fn hu32_ca1_after_a_restart_the_line_and_its_rows_are_the_same() {
    let mut run = run("trabaja").await;
    run.end().await;
    let rows = run.window.app.activity();
    // It began 130 seconds before it ended.
    run.sqlite()
        .execute_batch(
            "UPDATE turns SET started_at = '2026-12-23T10:00:00.000000Z', \
             ended_at = '2026-12-23T10:02:10.000000Z'",
        )
        .unwrap();
    let mut window = run.reopened().await;
    assert_eq!(window.app.activity(), rows);
    assert!(window.visible("Read a.rs").is_none(), "it is folded");
    window.press("Worked for 2m 10s · 1 failed").await;
    assert!(window.visible("Read a.rs").is_some());
}

#[tokio::test]
async fn hu32_ca2_what_i_approved_says_it_in_its_detail() {
    let mut run = run("permiso").await;
    run.until("event: Approval").await;
    run.window.press("Approve").await;
    run.end().await;
    let mut window = run.reopened().await;
    let line = &*run.line("Worked for", "");
    window.press(line).await;
    assert!(window.visible("Approved").is_none());
    window.press("Ran touch a.txt && echo ok").await;
    assert!(window.visible("Approved").is_some());
    assert!(window.visible("salida").is_some());
}

#[tokio::test]
async fn hu32_ca6_after_a_crash_nothing_runs_and_what_waited_has_no_buttons() {
    let mut run = run("permiso").await;
    run.until("event: Approval").await;
    assert!(run.shows("Approve"));
    // It is saved just after it is shown, while its run goes on.
    let sqlite = run.sqlite();
    let saved = || {
        let query = "SELECT COUNT(*) FROM turn_requests";
        sqlite.query_row(query, [], |row| row.get::<_, i64>(0)).unwrap() == 1
    };
    let asked = async {
        while !saved() {
            assert!(iced::futures::poll!(run.sending.next()).is_pending());
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), asked).await.expect("it is saved");
    let mut window = run.reopened().await;
    assert_eq!(
        window.app.activity(),
        [
            "touch a.txt && echo ok · Interrupted",
            "Expired · Run this command? · touch a.txt && echo ok",
        ]
    );
    assert!(window.visible(EXPIRED).is_some());
    for button in ["Approve", "Decline"] {
        assert!(window.visible(button).is_none(), "{button}");
    }
    assert!(!window.app.ticks());
}

#[tokio::test]
async fn hu32_ca6_what_expired_is_not_asked_again_under_a_later_message() {
    let mut thread = running(0).await;
    let approval = AgentEvent::Approval {
        id: "p".into(),
        title: "Run this command?".into(),
        detail: "ls".into(),
        subagent: None,
    };
    thread.event(None, approval).await;
    thread.end(MessageStatus::Failed).await;
    assert!(thread.shows(EXPIRED));
    // One that was kept as the app closed has no turn.
    let mut later = thread.messages[0].clone();
    later.id = "later".into();
    later.sequence += 1;
    thread.messages.push(later);
    let loaded = Message::MessagesLoaded {
        conversation_id: thread.id.clone(),
        result: Ok(ThreadSnapshot {
            messages: thread.messages.clone(),
            last_event: 100,
            turns: vec![thread.turn.clone()],
            ..ThreadSnapshot::default()
        }),
    };
    thread.window.send(loaded).await;
    assert!(!thread.shows(EXPIRED));
}

#[tokio::test]
async fn hu32_ca8_what_could_not_be_saved_is_said_until_the_app_closes() {
    const NOTICE: &str = "This turn's activity could not be saved: \
        Database relationship or value constraint failed";
    let mut run = run("trabaja").await;
    run.sqlite()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON turn_items \
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
    run.end().await;
    // Folded, and open.
    assert!(run.shows(NOTICE));
    assert_eq!(run.window.count(NOTICE), 1);
    let line = &*run.line("Worked for", " · 1 failed");
    run.window.press(line).await;
    assert!(run.shows("Read a.rs"));
    assert_eq!(run.window.count(NOTICE), 1);
    assert_eq!(run.window.app.chat().unwrap().error, None);

    let mut window = run.reopened().await;
    assert!(window.visible(NOTICE).is_none());
    assert!(window.visible(id("reply")).is_some());
}

#[tokio::test]
async fn hu32_ca2_what_i_declined_answered_and_skipped_is_there_after_a_restart() {
    const QUESTION: &str = "Which database should I use?";
    for (prompt, clicks, row) in [
        ("permiso", &["Decline"][..], "Declined · touch a.txt && echo ok".to_owned()),
        ("pregunta", &["SQLite", "Send answer"], format!("Answered · {QUESTION} · SQLite")),
        ("pregunta", &["Skip"], format!("Skipped · {QUESTION}")),
    ] {
        let mut run = run(prompt).await;
        run.until(if prompt == "permiso" { "event: Approval" } else { "event: Question" }).await;
        for click in clicks {
            run.window.press(*click).await;
        }
        run.end().await;
        let mut window = run.reopened().await;
        assert_eq!(window.app.activity(), [&*row]);
        let line = &*line(&mut window, "Worked for", "");
        window.press(line).await;
        assert!(window.app.questions(&run.id).is_empty());
        assert!(window.app.approvals(&run.id).is_empty());
    }
}

/// The replies from before the app saved the turns.
#[tokio::test]
async fn hu32_ca3_a_reply_without_a_saved_turn_is_only_its_text() {
    let mut run = run("trabaja").await;
    run.end().await;
    run.sqlite().execute_batch("PRAGMA foreign_keys = ON; DELETE FROM turns").unwrap();
    let mut window = run.reopened().await;
    let chat = window.app.chat().unwrap();
    assert_eq!(chat.error, None);
    assert_eq!(chat.messages[1].content, "Voy a mirar.\n\nTodo listo.");
    assert!(window.app.activity().is_empty());
    assert!(window.visible(id("reply")).is_some());
    for seconds in 0..60 {
        for rest in ["", " · 1 failed"] {
            assert_eq!(window.count(&format!("Worked for {seconds}s{rest}")), 0);
        }
    }
}

#[tokio::test]
async fn hu32_ca4_a_long_output_says_how_much_is_hidden() {
    let mut run = run("larga").await;
    run.end().await;
    let (start, end) = ("a".repeat(2_000), "z".repeat(6_000));
    let output = format!("{start}\nOutput shortened: 45120 characters hidden\n{end}");
    let line = &*run.line("Worked for", "");
    let mut reopened = run.reopened().await;
    for window in [&mut run.window, &mut reopened] {
        window.press(line).await;
        window.press("Ran cat log").await;
        assert_eq!(window.count(&output), 1);
    }
}

#[tokio::test]
async fn hu32_ca5_past_1_mb_an_action_says_that_its_output_is_not_saved() {
    let mut run = run("enorme").await;
    run.end().await;
    let line = &*run.line("Worked for", " · 1 failed");
    let mut reopened = run.reopened().await;
    for window in [&mut run.window, &mut reopened] {
        assert_eq!(window.app.activity(), ["Ran 32 commands", "Ran cat more · failed"]);
        window.press(line).await;
        let copies = window.count("Copy");
        window.press("Ran cat more").await;
        // There is no output to copy.
        assert_eq!(window.count("Copy"), copies);
        assert_eq!(window.count("cat more"), 1);
        assert_eq!(window.count("Output not saved: this turn is too large"), 1);
        assert_eq!(window.count("why"), 0);
    }
}

#[tokio::test]
async fn hu32_ca7_a_thread_deleted_in_the_app_leaves_no_row() {
    let mut run = run("trabaja").await;
    run.end().await;
    let rows = |run: &Run| -> i64 {
        let query = "SELECT (SELECT COUNT(*) FROM turns) + (SELECT COUNT(*) FROM turn_items)";
        run.sqlite().query_row(query, [], |row| row.get(0)).unwrap()
    };
    // Its turn, two texts and three actions.
    assert_eq!(rows(&run), 6);
    run.window.send(Message::Delete(Event::Ask)).await;
    run.window.send(Message::Delete(Event::Confirm)).await;
    run.window.wait(Duration::from_millis(500)).await;
    assert_eq!(run.window.app.chat().map(|chat| &chat.conversation.id), None);
    assert_eq!(rows(&run), 0);
}

#[tokio::test]
async fn hu32_a_saved_time_that_cannot_be_read_is_not_the_one_of_another_run() {
    let mut run = run("trabaja").await;
    run.end().await;
    run.sqlite().execute_batch("UPDATE turns SET ended_at = x'ff00'").unwrap();
    let mut window = run.reopened().await;
    assert!(window.visible("Worked · 1 failed").is_some());

    let mut sending = start(&mut window.app, "corre");
    let now = SystemTime::now() + Duration::from_secs(45);
    for message in pull_until(&mut sending, |text| text.contains("Tool")).await {
        window.send(message).await;
    }
    window.send(Message::Tick(now)).await;
    assert!(window.visible("Working for 45s").is_some());
    assert_eq!(window.count("Worked · 1 failed"), 1);
    window.send(Message::Stop).await;
    window.finish(sending).await;
}
