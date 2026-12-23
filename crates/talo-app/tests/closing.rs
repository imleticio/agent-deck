//! HU #28 CA7 and CA8: closing with agents running, against talo-core's fake `claude`, first on
//! `PATH`, whose processes are real.

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::boot;
use common::claude::{chats, fake, finish, open, outputs, pull_until, send, start};
use iced::futures::StreamExt;
use iced::futures::stream::{BoxStream, select_all};
use iced::window::Id;
use iced_test::simulator;
use talo_app::{App, Message, close_dialog};
use talo_core::models::MessageStatus;
use tempfile::TempDir;

struct Working {
    dir: TempDir,
    app: App,
    ids: Vec<String>,
    sending: Vec<BoxStream<'static, Message>>,
}

/// A writes and B waits for `touch a.txt` to be approved; B is open.
async fn two_working(first: &str, second: &str) -> Working {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    let mut sending = Vec::new();
    for (id, text, last) in [(&ids[0], first, "Delta"), (&ids[1], second, "Approval")] {
        open(&mut app, id).await;
        let mut run = start(&mut app, text);
        for message in pull_until(&mut run, |text| text.contains(last)).await {
            let _ = app.update(message);
        }
        sending.push(run);
    }
    Working {
        dir,
        app,
        ids,
        sending,
    }
}

fn shows(app: &App, text: &str) -> bool {
    simulator(app.view()).find(text).is_ok()
}

async fn close(app: &mut App) {
    send(app, Message::CloseRequested(Id::unique())).await;
}

/// One test at a time: they all write to the same list of processes.
async fn alone() -> tokio::sync::MutexGuard<'static, ()> {
    static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    ALONE.lock().await
}

/// Runs everything at once, as iced does, until the app exits.
async fn until_exit(app: &mut App, tasks: Vec<BoxStream<'static, Message>>) {
    let mut tasks = select_all(tasks);
    let exit = async {
        while !app.exiting() {
            let message = tasks.next().await.expect("something makes it exit");
            tasks.push(outputs(app.update(message)));
        }
    };
    tokio::time::timeout(Duration::from_secs(30), exit)
        .await
        .expect("it exits");
}

/// Stops what is left, so no process outlives its test.
async fn end(mut working: Working) {
    let stop = working.app.update(Message::StopAndClose);
    working.sending.push(outputs(stop));
    until_exit(&mut working.app, working.sending).await;
}

/// The thread's texts and statuses after the app starts again on `dir`.
async fn reopened(dir: &TempDir, title: &str) -> Vec<(String, MessageStatus)> {
    let mut app = boot(dir.path().to_path_buf()).await;
    let chats = app.sidebar().recent_chats();
    let chat = chats.iter().find(|chat| chat.title == title);
    let id = chat.expect("the thread is there").id.clone();
    open(&mut app, &id).await;
    let messages = &app.chat().unwrap().messages;
    messages
        .iter()
        .map(|message| (message.content.clone(), message.status))
        .collect()
}

fn alive(pid: &str) -> bool {
    let ps = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output();
    let state = String::from_utf8(ps.unwrap().stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

#[test]
fn ca7_the_question_counts_the_agents() {
    assert_eq!(close_dialog::title(1), "1 agent is still working");
    assert_eq!(close_dialog::title(2), "2 agents are still working");
}

#[tokio::test]
async fn ca7_without_agents_running_it_closes_without_asking() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    finish(&mut app, sending).await;
    close(&mut app).await;
    assert!(app.exiting());
}

#[tokio::test]
async fn ca7_one_writing_and_one_waiting_for_an_approval_ask_before_closing() {
    let _alone = alone().await;
    for message in [
        Message::CloseRequested(Id::unique()),
        Message::QuitRequested,
    ] {
        let mut working = two_working("lento", "pide permiso").await;
        send(&mut working.app, message).await;
        assert!(!working.app.exiting());
        for text in [
            "2 agents are still working",
            "Closing agent-deck stops them. Replies so far are kept.",
            "Cancel",
            "Stop and Close",
        ] {
            assert!(shows(&working.app, text), "{text}");
        }
        end(working).await;
    }
}

#[tokio::test]
async fn ca8_cancel_and_esc_close_the_question_and_stop_nothing() {
    let _alone = alone().await;
    let mut working = two_working("lento", "pide permiso").await;
    let app = &mut working.app;
    for answer in ["Cancel", "Esc"] {
        close(app).await;
        let message = if answer == "Esc" {
            Message::Escape
        } else {
            let mut screen = simulator(app.view());
            screen.click("Cancel").unwrap();
            screen.into_messages().next().expect("it is a button")
        };
        send(app, message).await;
        assert!(!shows(app, "2 agents are still working"), "{answer}");
        assert!(!app.exiting());
        assert!(app.is_running(), "{answer}");
        assert_eq!(app.approvals(&working.ids[1]).len(), 1, "{answer}");
    }
    // Both go on: they are still two.
    close(app).await;
    assert!(shows(app, "2 agents are still working"));
    end(working).await;
}

#[tokio::test]
async fn ca7_nothing_is_sent_while_it_asks() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    open(&mut app, &ids[1]).await;
    assert!(app.can_send());
    close(&mut app).await;
    assert!(!app.can_send());
    send(&mut app, Message::Escape).await;
    assert!(app.can_send());
    finish(&mut app, sending).await;
}

#[tokio::test]
async fn ca7_it_closes_when_the_last_agent_ends_while_it_asks() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    close(&mut app).await;
    assert!(shows(&app, "1 agent is still working"));
    assert!(!app.exiting());
    finish(&mut app, sending).await;
    assert!(app.exiting());
}

/// Each agent has a command that ignores every polite signal. The app closes when the processes are
/// gone.
#[tokio::test]
async fn ca8_stop_and_close_leaves_no_process_and_the_replies_interrupted() {
    let _alone = alone().await;
    let before = pids().len();
    let mut working = two_working("terco lento", "terco permiso").await;
    let started = pids().split_off(before);
    assert!(started.len() >= 4, "two agents and two commands");
    close(&mut working.app).await;

    let mut screen = simulator(working.app.view());
    screen.click("Stop and Close").unwrap();
    let message = screen.into_messages().next().expect("it is a button");
    let stopping = outputs(working.app.update(message));
    assert!(shows(&working.app, "Stopping…"));
    // Too late to go back, or to close by another way.
    send(&mut working.app, Message::Escape).await;
    close(&mut working.app).await;
    assert!(shows(&working.app, "2 agents are still working"));
    assert!(!working.app.exiting());

    let mut tasks = std::mem::take(&mut working.sending);
    tasks.push(stopping);
    until_exit(&mut working.app, tasks).await;

    let left: Vec<_> = started.iter().filter(|pid| alive(pid)).collect();
    assert!(left.is_empty(), "still there: {left:?}");

    let Working { dir, app, ids, .. } = working;
    drop(app);
    let mut app = boot(dir.path().to_path_buf()).await;
    for (id, text) in ids.iter().zip(["Pensando", "Voy a probar."]) {
        open(&mut app, id).await;
        let reply = app.chat().unwrap().messages.last().unwrap();
        assert_eq!(reply.content, text);
        assert_eq!(reply.status, MessageStatus::Interrupted);
        assert!(shows(&app, "Interrupted"));
    }
}

/// Makes `claude --version` never answer, until it is dropped.
struct Slow;

impl Slow {
    fn new() -> Self {
        std::fs::write(fake().join("slow"), "").unwrap();
        Self
    }
}

impl Drop for Slow {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(fake().join("slow"));
    }
}

fn kept(text: &str) -> Vec<(String, MessageStatus)> {
    vec![
        (text.to_owned(), MessageStatus::Completed),
        (String::new(), MessageStatus::Interrupted),
    ]
}

#[tokio::test]
async fn ca8_a_message_claude_has_not_taken_yet_is_there_after_a_restart() {
    let _alone = alone().await;
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let slow = Slow::new();
    let before = pids().len();
    let mut sending = start(&mut app, "no me pierdas");
    // It is asking for `claude`'s version.
    while pids().len() == before {
        let wait = tokio::time::timeout(Duration::from_millis(10), sending.next());
        assert!(wait.await.is_err(), "nothing is told yet");
    }
    close(&mut app).await;
    let stop = outputs(app.update(Message::StopAndClose));
    until_exit(&mut app, vec![sending, stop]).await;
    drop(slow);

    assert!(pids()[before..].iter().all(|pid| !alive(pid)));
    drop(app);
    assert_eq!(reopened(&dir, "A").await, kept("no me pierdas"));
}

/// The thread of a new message is created while the agents stop, before and after they did.
#[tokio::test]
async fn ca8_a_new_thread_created_while_it_stops_is_there_after_a_restart() {
    let _alone = alone().await;
    for stopped_first in [false, true] {
        let (dir, mut app, ids) = chats(&["A"]).await;
        open(&mut app, &ids[0]).await;
        let mut sending = start(&mut app, "lento");
        for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
            let _ = app.update(message);
        }
        send(&mut app, Message::NewConversation).await;
        let mut creating = start(&mut app, "no me pierdas");
        let created = creating.next().await.unwrap();
        assert!(matches!(created, Message::ConversationCreated(Ok(_))));

        close(&mut app).await;
        assert!(shows(&app, "2 agents are still working"));
        let mut tasks = vec![outputs(app.update(Message::StopAndClose))];
        if stopped_first {
            tasks.push(sending);
            let mut all = select_all(std::mem::take(&mut tasks));
            loop {
                let message = all.next().await.unwrap();
                let stopped = matches!(message, Message::AgentsStopped);
                let task = outputs(app.update(message));
                if stopped {
                    tasks.push(task);
                    tasks.push(all.boxed());
                    break;
                }
                all.push(task);
            }
            assert!(!app.exiting(), "a message is not saved yet");
        } else {
            tasks.push(sending);
        }
        tasks.push(outputs(app.update(created)));
        until_exit(&mut app, tasks).await;

        drop(app);
        assert_eq!(reopened(&dir, "no me pierdas").await, kept("no me pierdas"));
    }
}

/// A thread that is being created has a message to run: closing asks too.
#[tokio::test]
async fn ca7_a_new_thread_that_is_being_created_counts() {
    let _alone = alone().await;
    let (_dir, mut app, _) = chats(&[]).await;
    let creating = start(&mut app, "hola");
    close(&mut app).await;
    assert!(!app.exiting());
    assert!(shows(&app, "1 agent is still working"));
    let stop = outputs(app.update(Message::StopAndClose));
    until_exit(&mut app, vec![creating, stop]).await;
}

/// Its text goes back to the field, so the app does not close with it.
#[tokio::test]
async fn ca7_it_does_not_close_when_the_last_agent_fails_while_it_asks() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "muere");
    close(&mut app).await;
    finish(&mut app, sending).await;
    assert!(!app.exiting());
    assert!(!shows(&app, "Stop and Close"));
    assert!(app.chat().unwrap().error.is_some());
    assert_eq!(app.composer_text().trim(), "muere");
}

/// The text of the first is still in its field when the second ends well, so the app stays open,
/// also if closing was asked again meanwhile.
#[tokio::test]
async fn ca7_it_does_not_close_when_an_agent_failed_and_the_last_one_ends_well() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let failing = start(&mut app, "muere");
    open(&mut app, &ids[1]).await;
    let ending = start(&mut app, "hola");
    close(&mut app).await;
    assert!(shows(&app, "2 agents are still working"));
    finish(&mut app, failing).await;
    assert!(shows(&app, "1 agent is still working"));
    close(&mut app).await;
    finish(&mut app, ending).await;
    assert!(!app.exiting());
    assert!(!shows(&app, "Stop and Close"));
    open(&mut app, &ids[0]).await;
    assert_eq!(app.composer_text().trim(), "muere");
    // What was given back does not count for the next question.
    open(&mut app, &ids[1]).await;
    let sending = start(&mut app, "hola");
    close(&mut app).await;
    finish(&mut app, sending).await;
    assert!(app.exiting());
}

/// Every reply ended, but what the agents left is still being stopped: quitting has to wait.
#[tokio::test]
async fn ca8_quitting_again_waits_until_the_agents_are_stopped() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    assert!(!app.is_busy());
    open(&mut app, &ids[0]).await;
    let mut sending = start(&mut app, "lento");
    for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
        let _ = app.update(message);
    }
    close(&mut app).await;
    let stopping = outputs(app.update(Message::StopAndClose));
    let ended = Message::Finished {
        conversation_id: ids[0].clone(),
        error: None,
    };
    let _ = app.update(ended);
    assert!(app.is_busy());
    send(&mut app, Message::QuitRequested).await;
    assert!(!app.exiting());
    until_exit(&mut app, vec![stopping, sending]).await;
}

/// iced's `gain_focus` does nothing in a hidden app, so the question must not depend on it.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn ca7_the_question_brings_the_window_to_the_front_also_when_the_app_is_hidden() {
    use iced_runtime::window::Action as Window;

    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    let _ = app.update(Message::WindowOpened(Id::unique()));
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    let task = app.update(Message::QuitRequested);
    let mut actions = iced_runtime::task::into_stream(task).unwrap();
    let mut asked = Vec::new();
    // The native call has no window to run on here, so its task does not end.
    while let Some(Some(action)) = iced::futures::FutureExt::now_or_never(actions.next()) {
        if let iced_runtime::Action::Window(action) = action {
            asked.push(match action {
                Window::Run(..) => "native",
                Window::GainFocus(_) => "gain_focus",
                _ => "other",
            });
        }
    }
    assert_eq!(asked, ["native"]);
    drop(actions);
    send(&mut app, Message::Escape).await;
    finish(&mut app, sending).await;
}

fn pids() -> Vec<String> {
    let pids = Path::new(fake()).join("pids");
    let pids = std::fs::read_to_string(pids).unwrap_or_default();
    pids.lines().map(str::to_owned).collect()
}
