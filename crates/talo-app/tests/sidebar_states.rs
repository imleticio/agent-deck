//! HU #6: what the sidebar says about each thread, against talo-core's fake `claude`, first on
//! `PATH`, or with events given by hand to a run that was never started.

mod common;

use std::path::Path;
use std::time::{Duration, SystemTime};

use common::claude::{by_section, chats, finish, open, outputs, pull_until, send, start, type_text};
use common::window::Window;
use common::{boot, run};
use iced::futures::StreamExt;
use iced::futures::stream::BoxStream;
use iced::{Size, Task};
use iced_test::Simulator;
use talo_app::icons::Icon;
use talo_app::sidebar::{NO_THREADS, ThreadRow};
use talo_app::{App, Message, load_sidebar};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::services::agent::AgentNotification;
use talo_core::services::thread_state::State;
use tempfile::{TempDir, tempdir};

const FOCUS: Message = Message::WindowFocused(true);
const BLUR: Message = Message::WindowFocused(false);

/// `place | state | title | detail`, without the last one if there is none.
fn line(row: &ThreadRow<'_>) -> String {
    let mut line = format!("{} | {} | {}", row.place, row.label, row.conversation.title);
    if let Some(detail) = &row.detail {
        line.push_str(&format!(" | {detail}"));
    }
    line
}

fn active(app: &App) -> Vec<String> {
    app.threads().active.iter().map(line).collect()
}

fn working(app: &App) -> Vec<String> {
    app.threads().working.iter().map(line).collect()
}

/// The state of thread `title`, wherever it is.
fn label(app: &App, title: &str) -> String {
    let threads = app.threads();
    let mut rows = threads.active.iter().chain(&threads.working);
    let row = rows.find(|row| row.conversation.title == title);
    row.expect("the thread is listed").label.clone()
}

fn shows(app: &App, text: &str) -> bool {
    let size = app.window_size();
    Simulator::with_size(iced::Settings::default(), size, app.view())
        .find(text)
        .is_ok()
}

/// Events of reply `r` of a thread, numbered.
struct Run<'a> {
    thread: &'a str,
    number: u64,
}

impl<'a> Run<'a> {
    /// Sends a message in `thread`, whose agent never gets it. The other thread that was open stays
    /// in the background.
    async fn start(app: &mut App, thread: &'a str) -> Self {
        open(app, thread).await;
        drop(start(app, "go"));
        let mut run = Self { thread, number: 0 };
        run.tell(app, AgentEvent::Started).await;
        run
    }

    async fn tell(&mut self, app: &mut App, event: AgentEvent) {
        self.number += 1;
        let notification = AgentNotification {
            conversation_id: self.thread.into(),
            message_id: "r".into(),
            part_id: None,
            number: self.number,
            event,
        };
        send(app, Message::Agent(notification)).await;
    }

    async fn asks(&mut self, app: &mut App, command: &str) {
        let event = AgentEvent::Approval {
            id: format!("a{}", self.number),
            title: "Run this command?".into(),
            detail: command.into(),
            subagent: None,
        };
        self.tell(app, event).await;
    }

    async fn ends(mut self, app: &mut App, error: Option<&str>) {
        if error.is_none() {
            self.tell(app, AgentEvent::Completed).await;
        }
        let ended = Message::Finished {
            conversation_id: self.thread.into(),
            error: error.map(str::to_owned),
        };
        send(app, ended).await;
    }
}

fn question(id: &str, title: &str, detail: Option<&str>) -> AgentEvent {
    AgentEvent::Attention {
        id: id.into(),
        title: title.into(),
        detail: detail.map(str::to_owned),
    }
}

/// The threads of the issue's example, none open, the window with the focus.
async fn example() -> (TempDir, App, Vec<String>) {
    let dir = tempdir().unwrap();
    let data = dir.path().join("data");
    let core = Core::initialize(data.clone()).unwrap();
    let mut ids = Vec::new();
    for (folder, title) in [
        (Some(("api", "fix-auth")), "Fix the login redirect"),
        (Some(("web", "main")), "Update the pricing page"),
        (None, "Explain this stack trace"),
        (Some(("docs", "docs-v2")), "Rewrite the install guide"),
    ] {
        let path = folder.map(|(name, _)| dir.path().join(name).to_string_lossy().into_owned());
        let branch = folder.map(|(_, branch)| branch);
        let thread = core
            .database()
            .create_conversation_with_repository(None, title, path.as_deref(), branch)
            .unwrap();
        ids.push(thread.id);
    }
    let mut app = boot(data).await;
    send(&mut app, FOCUS).await;
    (dir, app, ids)
}

#[tokio::test]
async fn ca1_to_ca6_the_issues_example_and_its_flow() {
    let (_dir, mut app, ids) = example().await;
    by_section(&mut app).await;
    let mut api = Run::start(&mut app, &ids[0]).await;
    let web = Run::start(&mut app, &ids[1]).await;
    let trace = Run::start(&mut app, &ids[2]).await;
    let mut docs = Run::start(&mut app, &ids[3]).await;
    send(&mut app, Message::NewConversation).await;
    web.ends(&mut app, Some("Claude Code ended early (exit status: 1)"))
        .await;
    trace.ends(&mut app, None).await;
    api.asks(&mut app, "cargo test -p api").await;
    let later = SystemTime::now() + Duration::from_secs(125);
    send(&mut app, Message::Tick(later)).await;

    let guide = "docs · docs-v2 | Working 2m | Rewrite the install guide";
    let mut rows = vec![
        "api · fix-auth | Approval | Fix the login redirect | cargo test -p api",
        "web · main | Failed | Update the pricing page | Claude Code ended early (exit status: 1)",
        "No repository | Done | Explain this stack trace",
    ];
    assert_eq!(active(&app), rows);
    assert_eq!(working(&app), [guide]);
    let texts = [
        "Active 3",
        "api · fix-auth",
        "Approval",
        "Fix the login redirect",
        "cargo test -p api",
        "Failed",
        "No repository",
        "Done",
        "Working 1",
        "Working 2m",
        "docs · docs-v2",
    ];
    for text in texts {
        assert!(shows(&app, text), "{text}");
    }
    assert!(!shows(&app, "Needs approval"));

    // 1. It asks: first in Active, and Working is gone.
    docs.asks(&mut app, "npm run build").await;
    rows.insert(
        0,
        "docs · docs-v2 | Approval | Rewrite the install guide | npm run build",
    );
    assert_eq!(active(&app), rows);
    assert!(shows(&app, "Active 4"));
    assert!(!shows(&app, "Working 1") && !shows(&app, "Working 0"));
    // 2. It is approved: its time counts from the start of the reply.
    let answer = Message::Respond {
        conversation_id: ids[3].clone(),
        request_id: app.approvals(&ids[3])[0].id.clone(),
        allow: true,
    };
    drop(app.update(answer));
    assert_eq!(working(&app), [guide]);
    rows.remove(0);
    assert_eq!(active(&app), rows);
    // 3. It ends with another thread open.
    open(&mut app, &ids[2]).await;
    docs.ends(&mut app, None).await;
    assert_eq!(label(&app, "Rewrite the install guide"), "Done");
    // 4. It is opened, back at the real time.
    send(&mut app, Message::Tick(SystemTime::now())).await;
    open(&mut app, &ids[3]).await;
    assert_eq!(label(&app, "Rewrite the install guide"), "now");
}

#[tokio::test]
async fn a_row_has_the_state_next_to_the_title_and_the_agents_logo_under_it() {
    let (_dir, mut app, ids) = example().await;
    by_section(&mut app).await;
    let mut window = Window::open(app, Size::new(1100.0, 700.0)).await;
    let mut api = Run::start(&mut window.app, &ids[0]).await;
    api.asks(&mut window.app, "ls").await;
    // Its title is only in the sidebar.
    open(&mut window.app, &ids[1]).await;
    let title = window.app.threads().active[0].conversation.title.clone();
    let title = window.visible(title.as_str()).expect("the title");
    let state = window.visible("Approval").expect("the state");
    let place = window.visible("api · fix-auth").expect("the place");
    assert!((title.center_y() - state.center_y()).abs() < 1.0, "{title:?} {state:?}");
    assert!(title.x + title.width <= state.x, "{title:?} {state:?}");
    assert_eq!(place.x, title.x);
    assert!(place.y >= title.y + title.height, "{place:?} {title:?}");
    assert_eq!(window.app.agent_mark(Some("claude")), Some(Icon::Claude));
    assert_eq!(window.app.agent_mark(Some("opencode")), Some(Icon::OpenCode));
    assert_eq!(window.app.agent_mark(None), Some(Icon::Claude));
}

#[tokio::test]
async fn ca2_a_long_line_is_cut_and_whole_in_its_tooltip() {
    let (_dir, mut app, ids) = example().await;
    by_section(&mut app).await;
    let mut window = Window::open(app, Size::new(1100.0, 700.0)).await;
    let app = &mut window.app;
    let long = format!("cargo test {}", "--package something ".repeat(20));
    let long = long.trim();
    let mut api = Run::start(app, &ids[0]).await;
    api.asks(app, &format!("\n{long}\nsecond line")).await;

    assert_eq!(app.threads().active[0].detail.as_deref(), Some(long));
    let chars = talo_app::sidebar_title_chars(app.sidebar_width().unwrap());
    let cut = talo_app::truncate(long, chars);
    assert!(cut.ends_with('…'));
    let sidebar = app.sidebar_width().unwrap();
    let shown = window.visible(cut.as_str()).expect("the cut line");
    assert!(shown.x + shown.width <= sidebar, "{shown:?}");
    assert!(!shows(&window.app, "second line"));
}

#[tokio::test]
async fn ca1_ca6_a_question_waits_until_it_is_answered_or_its_run_ends() {
    let (_dir, mut app, ids) = example().await;
    let mut web = Run::start(&mut app, &ids[1]).await;
    web.tell(&mut app, question("q1", "Answer required", Some("Which plan?\nPro")))
        .await;
    web.tell(&mut app, question("q2", "Answer required", None)).await;
    // It is on screen with the focus: seeing it is not answering it.
    let title = "Update the pricing page";
    assert_eq!(app.selected(), Some(ids[1].as_str()));
    assert_eq!(
        active(&app)[0],
        format!("web · main | Question | {title} | Which plan?")
    );
    // An approval goes before it.
    web.asks(&mut app, "ls").await;
    assert_eq!(active(&app)[0], format!("web · main | Approval | {title} | ls"));
    let resolved = |id: &str| AgentEvent::AttentionResolved { id: id.into() };
    web.tell(&mut app, resolved("a3")).await;
    web.tell(&mut app, resolved("q1")).await;
    assert_eq!(
        active(&app)[0],
        format!("web · main | Question | {title} | Answer required")
    );
    web.tell(&mut app, resolved("q2")).await;
    assert_eq!(working(&app).len(), 1);

    // Nobody answered, and the run ended.
    web.tell(&mut app, question("q3", "Answer required", None)).await;
    web.asks(&mut app, "ls").await;
    web.ends(&mut app, None).await;
    assert_eq!(label(&app, title), "now");
}

#[tokio::test]
async fn ca3_working_folds_and_counts_and_is_not_there_when_empty() {
    let (_dir, mut app, ids) = example().await;
    by_section(&mut app).await;
    let mut window = Window::open(app, Size::new(1100.0, 700.0)).await;
    assert!(window.visible("Active 4").is_some());
    assert!(!shows(&window.app, "Working 0"));
    let _docs = Run::start(&mut window.app, &ids[3]).await;
    assert!(window.visible("docs · docs-v2").is_some());
    window.press("Working 1").await;
    assert!(window.app.working_folded());
    assert!(window.visible("Working 1").is_some());
    assert!(window.visible("docs · docs-v2").is_none());
    window.press("Working 1").await;
    assert!(window.visible("docs · docs-v2").is_some());
}

#[tokio::test]
async fn ca4_ca5_the_order_follows_what_happens_without_touching_what_is_open_or_typed() {
    let (_dir, mut app, ids) = chats(&["A", "B", "C"]).await;
    send(&mut app, FOCUS).await;
    let titles = |rows: Vec<String>| -> Vec<String> {
        let title = |row: &String| row.split(" | ").nth(2).unwrap().to_owned();
        rows.iter().map(title).collect()
    };
    assert_eq!(titles(active(&app)), ["C", "B", "A"]);
    let a = Run::start(&mut app, &ids[0]).await;
    std::thread::sleep(Duration::from_millis(2));
    let mut b = Run::start(&mut app, &ids[1]).await;
    assert_eq!(titles(working(&app)), ["B", "A"]);
    open(&mut app, &ids[2]).await;
    type_text(&mut app, "half a sentence");

    a.ends(&mut app, None).await;
    assert_eq!(titles(active(&app)), ["A", "C"]);
    b.asks(&mut app, "ls").await;
    assert_eq!(titles(active(&app)), ["B", "A", "C"]);

    assert_eq!(app.selected(), Some(ids[2].as_str()));
    assert_eq!(app.composer_text().trim_end(), "half a sentence");
}

#[tokio::test]
async fn ca5_the_time_of_a_run_advances_and_nothing_ticks_without_one() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    assert!(!app.ticks());
    let a = Run::start(&mut app, &ids[0]).await;
    assert!(app.ticks());
    assert_eq!(label(&app, "A"), "Working 0s");
    for (seconds, text) in [(12, "12s"), (13, "13s"), (125, "2m"), (3900, "1h 5m")] {
        // Half a second more than the time that is shown.
        let now = SystemTime::now() + Duration::from_millis(seconds * 1000 + 500);
        let _ = app.update(Message::Tick(now));
        assert_eq!(label(&app, "A"), format!("Working {text}"));
    }
    a.ends(&mut app, None).await;
    assert!(!app.ticks());
    // The last tick does not stay as the time of the list.
    send(&mut app, FOCUS).await;
    assert_eq!(label(&app, "A"), "now");
    let _ = app.update(Message::Tick(SystemTime::now() + Duration::from_secs(3 * 3600)));
    assert_eq!(label(&app, "A"), "3h");
}

/// The app started again on the data of `dir`, with the focus and nothing open.
async fn restarted(dir: &TempDir) -> App {
    let mut app = boot(dir.path().to_path_buf()).await;
    send(&mut app, FOCUS).await;
    app
}

#[tokio::test]
async fn ca6_a_result_is_seen_with_its_thread_on_screen_and_the_window_focused() {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    // In the background: it waits until the window has the focus with A on screen.
    send(&mut app, BLUR).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    finish(&mut app, sending).await;
    assert_eq!(label(&app, "A"), "Done");
    open(&mut app, &ids[1]).await;
    send(&mut app, FOCUS).await;
    assert_eq!(label(&app, "A"), "Done");
    send(&mut app, BLUR).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(label(&app, "A"), "Done");
    // Settings is over the thread.
    send(&mut app, Message::OpenSettings).await;
    send(&mut app, FOCUS).await;
    assert_eq!(label(&app, "A"), "Done");
    send(&mut app, Message::CloseSettings).await;
    assert_eq!(label(&app, "A"), "now");

    // Looking at it when it ends: it was never new.
    let mut sending = start(&mut app, "hola");
    while let Some(message) = sending.next().await {
        send(&mut app, message).await;
        assert_ne!(label(&app, "A"), "Done");
    }
    assert_eq!(label(&app, "A"), "now");
    drop(app);
    assert_eq!(label(&restarted(&dir).await, "A"), "now");
}

#[tokio::test]
async fn ca7_done_and_failed_wait_for_a_restart_too_and_then_are_seen_for_good() {
    let (dir, mut app, ids) = chats(&["A", "B", "C"]).await;
    send(&mut app, FOCUS).await;
    let mut runs: Vec<BoxStream<'static, Message>> = Vec::new();
    for (id, text) in ids.iter().zip(["hola", "muere"]) {
        open(&mut app, id).await;
        runs.push(start(&mut app, text));
    }
    open(&mut app, &ids[2]).await;
    for sending in runs {
        finish(&mut app, sending).await;
    }
    let failed = "No repository | Failed | B";
    assert_eq!(
        active(&app)[0],
        format!("{failed} | Claude Code ended early (exit status: 3): se rompió algo")
    );
    assert_eq!(label(&app, "A"), "Done");
    drop(app);

    // The error is not stored.
    let mut app = restarted(&dir).await;
    assert_eq!(active(&app)[0], failed);
    assert_eq!(label(&app, "A"), "Done");
    open(&mut app, &ids[0]).await;
    open(&mut app, &ids[1]).await;
    assert_eq!([label(&app, "A"), label(&app, "B")], ["now", "now"]);
    drop(app);
    let app = restarted(&dir).await;
    assert_eq!([label(&app, "A"), label(&app, "B")], ["now", "now"]);
}

#[tokio::test]
async fn ca7_a_reply_i_stopped_or_the_close_cut_is_neither_done_nor_failed() {
    let (dir, mut app, ids) = chats(&["stopped", "closed", "other"]).await;
    let mut runs = Vec::new();
    for id in &ids[..2] {
        open(&mut app, id).await;
        let mut sending = start(&mut app, "lento");
        for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
            let _ = app.update(message);
        }
        runs.push(sending);
    }
    open(&mut app, &ids[0]).await;
    send(&mut app, Message::Stop).await;
    open(&mut app, &ids[2]).await;
    finish(&mut app, runs.remove(0)).await;
    assert_eq!(label(&app, "stopped"), "now");

    let _ = app.update(Message::CloseRequested(iced::window::Id::unique()));
    let closing = outputs(app.update(Message::StopAndClose));
    let mut all = iced::futures::stream::select_all([closing, runs.remove(0)]);
    while let Some(message) = all.next().await {
        assert_ne!(label(&app, "closed"), "Failed");
        all.push(outputs(app.update(message)));
    }
    assert!(app.exiting());
    assert_eq!(label(&app, "closed"), "now");
    drop(app);
    let app = restarted(&dir).await;
    assert_eq!([label(&app, "stopped"), label(&app, "closed")], ["now", "now"]);
}

/// It ends, seen, while the app asks before closing: the app exits once that is stored.
#[tokio::test]
async fn ca6_ca7_what_was_seen_as_the_app_closed_is_not_new_after_it() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    send(&mut app, FOCUS).await;
    open(&mut app, &ids[0]).await;
    let mut sending = start(&mut app, "hola");
    let first = sending.next().await.unwrap();
    let _ = app.update(first);
    let _ = app.update(Message::CloseRequested(iced::window::Id::unique()));
    let mut storing = Vec::new();
    while let Some(message) = sending.next().await {
        storing.push(app.update(message));
    }
    assert!(!app.is_running());
    assert!(!app.exiting(), "it is not stored yet");
    assert!(app.is_busy());
    for task in storing {
        run(&mut app, task).await;
    }
    assert!(app.exiting());
    drop(app);
    assert_eq!(label(&restarted(&dir).await, "A"), "now");
}

#[tokio::test]
async fn ca6_a_list_read_before_a_result_was_seen_does_not_bring_it_back() {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    finish(&mut app, sending).await;
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let old = load_sidebar(core).await;
    send(&mut app, FOCUS).await;
    assert_eq!(label(&app, "A"), "now");
    // Not on screen any more: only the list could change it.
    open(&mut app, &ids[1]).await;
    send(&mut app, Message::SidebarLoaded(old)).await;
    assert_eq!(label(&app, "A"), "now");
}

#[tokio::test]
async fn ca6_a_result_that_cannot_be_stored_as_seen_is_seen_all_the_same() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    finish(&mut app, sending).await;
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    core.delete_conversation(ids[0].clone()).await.unwrap();
    send(&mut app, FOCUS).await;
    assert_eq!(label(&app, "A"), "now");
    assert!(!app.is_busy());
}

#[tokio::test]
async fn ca1_a_message_that_could_not_be_sent_is_a_failure_with_its_reason() {
    let (dir, mut app, ids) = example().await;
    assert!(!Path::new(&dir.path().join("api")).exists());
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "go");
    send(&mut app, Message::NewConversation).await;
    finish(&mut app, sending).await;
    let row = active(&app)[0].clone();
    let expected = "api · fix-auth | Failed | Fix the login redirect | the project folder";
    assert!(row.contains(expected), "{row}");
    // Sending again clears it.
    let _again = Run::start(&mut app, &ids[0]).await;
    assert_eq!(label(&app, "Fix the login redirect"), "Working 0s");
}

#[tokio::test]
async fn ca6_an_agent_that_could_not_be_stopped_failed() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    let _a = Run::start(&mut app, &ids[0]).await;
    let end = |error| Message::Finished {
        conversation_id: ids[0].clone(),
        error,
    };
    send(&mut app, end(None)).await;
    assert_eq!(label(&app, "A"), "now");
    let failed = Message::Cancelled {
        conversation_id: ids[0].clone(),
        error: Some("it does not answer".into()),
    };
    send(&mut app, failed).await;
    assert_eq!(
        active(&app),
        ["No repository | Failed | A | it does not answer"]
    );
}

#[tokio::test]
async fn ca8_a_request_of_a_subagent_marks_the_thread_that_launched_it() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let mut sending = start(&mut app, "delega");
    open(&mut app, &ids[1]).await;
    for message in pull_until(&mut sending, |text| text.contains("Approval")).await {
        let _ = app.update(message);
    }
    assert_eq!(active(&app)[0], "No repository | Approval | A | npm test");
    assert_eq!(active(&app).len(), 2, "no other row");
    let answer = Message::Respond {
        conversation_id: ids[0].clone(),
        request_id: app.approvals(&ids[0])[0].id.clone(),
        allow: true,
    };
    send(&mut app, answer).await;
    assert_eq!(working(&app).len(), 1);
    finish(&mut app, sending).await;
    assert_eq!(label(&app, "A"), "Done");
}

#[tokio::test]
async fn ca8_without_threads_the_list_says_how_to_start_one() {
    assert_eq!(NO_THREADS, "No threads yet. Press Cmd+N to start one.");
    let dir = tempdir().unwrap();
    let (mut app, loading) = App::without_agent_check(Some(dir.path().to_path_buf()));
    // Not read yet: there may be some.
    assert!(!shows(&app, NO_THREADS));
    run(&mut app, loading).await;
    assert!(shows(&app, NO_THREADS));
    assert!(!shows(&app, "Active 0"));

    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    core.create_conversation(None, "A".into(), None).await.unwrap();
    let load = Task::perform(load_sidebar(core), Message::SidebarLoaded);
    run(&mut app, load).await;
    assert!(!shows(&app, NO_THREADS));
    by_section(&mut app).await;
    assert!(shows(&app, "Active 1"));
}

#[test]
fn ca1_every_state_has_its_icon_and_color_and_the_time_has_none() {
    use talo_app::icons::Icon;
    use talo_app::{sidebar::state_mark, theme};
    let p = &theme::DARK;
    for (state, mark) in [
        (State::Approval, Some((Icon::Approval, p.approval))),
        (State::Question, Some((Icon::Question, p.question))),
        (State::Failed, Some((Icon::Failed, p.failed))),
        (State::Working, Some((Icon::Working, p.working))),
        (State::Done, Some((Icon::Done, p.done))),
        (State::Idle, None),
    ] {
        assert_eq!(state_mark(p, state), mark);
    }
}

/// Closing right after opening an unseen result waits for it to be stored.
#[tokio::test]
async fn ca6_closing_while_an_opened_result_is_stored_waits_for_it() {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    for id in &ids {
        open(&mut app, id).await;
        let sending = start(&mut app, "hola");
        finish(&mut app, sending).await;
    }
    send(&mut app, FOCUS).await; // B is on screen
    let first = app.update(Message::Open(ids[0].clone()));
    let close = app.update(Message::CloseRequested(iced::window::Id::unique()));
    assert!(!app.exiting());
    drop(close);
    run(&mut app, first).await;
    assert!(app.exiting());
    drop(app);
    let app = boot(dir.path().to_path_buf()).await;
    assert_eq!([label(&app, "A"), label(&app, "B")], ["now", "now"]);
}

/// The first reply was seen, the second one ends with the app in the background.
#[tokio::test]
async fn ca7_a_second_reply_is_a_new_result() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    send(&mut app, FOCUS).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    finish(&mut app, sending).await;
    let sending = start(&mut app, "muere");
    send(&mut app, Message::WindowFocused(false)).await;
    finish(&mut app, sending).await;
    assert_eq!(label(&app, "A"), "Failed");
    drop(app);
    let app = boot(dir.path().to_path_buf()).await;
    assert_eq!(label(&app, "A"), "Failed");
}
