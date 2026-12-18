//! Drives the app the way iced would, without a window.

use std::path::PathBuf;

use iced::Task;
use iced::futures::StreamExt;
use iced_runtime::Action;
use talo_app::{App, Message};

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

/// `App::new` on `dir`, with its startup tasks run.
pub async fn boot(dir: PathBuf) -> App {
    let (mut app, task) = App::new(Some(dir));
    run(&mut app, task).await;
    app
}
