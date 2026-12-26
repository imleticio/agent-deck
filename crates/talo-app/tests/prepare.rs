//! Claude Code is started when a message begins to be written, against talo-core's fake `claude`.

mod common;

use std::time::Duration;

use common::boot;
use common::claude::{chats, fake, finish, open, send, start};
use iced::widget::text_editor::{Action, Edit};
use talo_app::Message;

fn lines(file: &str) -> usize {
    std::fs::read_to_string(fake().join(file)).unwrap_or_default().lines().count()
}

fn key(letter: char) -> Message {
    Message::Edit(Action::Edit(Edit::Insert(letter)))
}

#[tokio::test]
async fn the_first_letter_starts_the_process_that_takes_the_message() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    // Without a session there is nothing to go on with.
    send(&mut app, key('h')).await;
    assert_eq!(lines("pids"), 0);
    let sending = start(&mut app, "ola");
    finish(&mut app, sending).await;
    assert_eq!(lines("pids"), 1);

    drop(app);
    let mut app = boot(dir.path().to_path_buf()).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(lines("pids"), 1, "opening a thread starts nothing");
    send(&mut app, key('h')).await;
    send(&mut app, key('o')).await;
    let ready = async {
        while lines("ready") < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), ready).await.expect("it starts");
    assert_eq!(lines("prompts"), 1, "nothing is sent for me");

    let sending = start(&mut app, "la");
    finish(&mut app, sending).await;
    assert_eq!((lines("prompts"), lines("pids")), (2, 2));
}
