//! Drives the app the way iced would, without a window.
// Each test binary uses only some of these helpers.
#![allow(dead_code)]

pub mod claude;
pub mod window;

use std::path::PathBuf;

use iced::Task;
use iced::futures::StreamExt;
use iced_runtime::Action;
use talo_app::{App, Message};
use talo_core::agents::AgentEvent;
use talo_core::services::agent::AgentNotification;

/// `event` as the next one of the open thread's last reply.
pub fn next_event(app: &App, event: AgentEvent) -> Message {
    next_event_of(app, None, event)
}

/// The same, about block `part` of the reply.
pub fn next_event_of(app: &App, part: Option<&str>, event: AgentEvent) -> Message {
    let chat = app.chat().expect("a thread is open");
    Message::Agent(AgentNotification {
        conversation_id: chat.conversation.id.clone(),
        message_id: chat.messages.last().map(|reply| reply.id.clone()).unwrap_or_default(),
        number: chat.last_event() + 1,
        part_id: part.map(str::to_owned),
        event,
    })
}

/// Runs a task the way iced would and feeds every message it produces back into `update`.
pub async fn run(app: &mut App, task: Task<Message>) {
    let mut pending = vec![task];
    while let Some(task) = pending.pop() {
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        while let Some(action) = stream.next().await {
            if let Action::Output(message) = action {
                pending.push(app.update(message));
            }
        }
    }
}

/// The app on `dir` with its startup tasks run, without the OpenCode check: it never runs
/// `opencode` nor contacts an OpenCode server, so tests do not depend on this machine.
pub async fn boot(dir: PathBuf) -> App {
    let (mut app, task) = App::without_agent_check(Some(dir));
    run(&mut app, task).await;
    app
}

/// `App::new` on `dir`, OpenCode check included, with its startup tasks run.
pub async fn boot_with_agent_check(dir: PathBuf) -> App {
    let (mut app, task) = App::new(Some(dir));
    run(&mut app, task).await;
    app
}
