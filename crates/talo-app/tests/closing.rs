//! HU #28 CA7 and CA8: closing with agents running, against talo-core's fake `claude`, first on
//! `PATH`, whose processes are real.

mod common;

use std::path::Path;
use std::process::Command;

use common::claude::{chats, fake, finish, open, outputs, pull_until, send, start};
use common::{boot, run};
use iced::futures::StreamExt;
use iced::futures::stream::BoxStream;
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

/// Lets the runs go on, as iced does; the app does not hear of them.
fn drive(sending: Vec<BoxStream<'static, Message>>) {
    for sending in sending {
        tokio::spawn(sending.for_each(|_| async {}));
    }
}

/// Stops what is left, so no process outlives its test.
async fn end(mut working: Working) {
    drive(working.sending);
    let stop = working.app.update(Message::StopAndClose);
    run(&mut working.app, stop).await;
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
/// gone, even if it has not heard of the end of each reply.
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
    let mut stopping = outputs(working.app.update(message));
    assert!(shows(&working.app, "Stopping…"));
    // Too late to go back, or to close by another way.
    send(&mut working.app, Message::Escape).await;
    close(&mut working.app).await;
    assert!(shows(&working.app, "2 agents are still working"));
    assert!(!working.app.exiting());

    drive(std::mem::take(&mut working.sending));
    while let Some(message) = stopping.next().await {
        assert!(matches!(message, Message::AgentsStopped));
        send(&mut working.app, message).await;
    }

    assert!(working.app.exiting());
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

fn pids() -> Vec<String> {
    let pids = Path::new(fake()).join("pids");
    let pids = std::fs::read_to_string(pids).unwrap_or_default();
    pids.lines().map(str::to_owned).collect()
}
