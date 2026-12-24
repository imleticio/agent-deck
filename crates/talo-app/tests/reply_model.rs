//! Over each reply, Claude's logo and the model that wrote it, against the fake `claude` of
//! `common/claude.rs`.

mod common;

use common::claude::{chats, fake, open, pull_until, send, start};
use common::window::Window;
use common::{boot, claude};
use iced::Size;
use iced::widget::Id;
use talo_app::choices::model_name;
use talo_app::icons::Icon;
use talo_app::{App, Message};
use talo_core::models::MessageRole;

const SIZE: Size = Size::new(1100.0, 700.0);

/// Who wrote each reply, as shown.
fn writers(app: &App) -> Vec<String> {
    let messages = &app.chat().unwrap().messages;
    let replies = messages.iter().filter(|each| matches!(each.role, MessageRole::Assistant));
    replies.map(|reply| app.writer(reply)).collect()
}

#[tokio::test]
async fn each_reply_says_its_model_while_it_runs_and_after_a_restart() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let mut run = start(&mut app, "hola");
    // Before Claude says which one it is.
    assert_eq!(writers(&app), ["Claude"]);
    for message in pull_until(&mut run, |message| message.contains("Model {")).await {
        send(&mut app, message).await;
    }
    assert!(app.is_running());
    assert_eq!(writers(&app), ["Opus 5.5"]);
    // Another thread opened meanwhile, and this one again.
    send(&mut app, Message::NewConversation).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(writers(&app), ["Opus 5.5"]);
    claude::finish(&mut app, run).await;
    assert_eq!(writers(&app), ["Opus 5.5"]);

    // The next one has another model; the first one keeps its own.
    std::fs::write(fake().join("model"), "claude-haiku-4-5-20251001").unwrap();
    let run = start(&mut app, "hola");
    claude::finish(&mut app, run).await;
    std::fs::remove_file(fake().join("model")).unwrap();
    assert_eq!(writers(&app), ["Opus 5.5", "Haiku 4.5"]);
    drop(app);

    let mut app = boot(dir.path().into()).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(writers(&app), ["Opus 5.5", "Haiku 4.5"]);
    assert_eq!(app.model_mark(), Some(Icon::Claude));
    let mut window = Window::open(app, SIZE).await;
    assert_eq!(window.count("Haiku 4.5"), 1);
    // On the left, over the reply; my message has none.
    let writer = window.visible(Id::new("writer")).unwrap();
    let reply = window.visible(Id::new("reply")).unwrap();
    assert_eq!(writer.x, reply.x);
    assert!(writer.y + writer.height <= reply.y, "{writer:?} {reply:?}");
    // `Copy` is under each message, on the right.
    let mine = window.visible(Id::new("bubble")).unwrap();
    let copy = window.visible(Id::new("copy-message")).unwrap();
    assert!(copy.y >= mine.y + mine.height, "{copy:?} {mine:?}");
    assert!(copy.x + copy.width <= mine.x + mine.width + 0.5, "{copy:?} {mine:?}");
    // The level is on the left of the message field; the model, next to the button that sends.
    let field = window.visible(Id::new("composer")).unwrap();
    let level = window.visible("Accept edits".to_owned()).unwrap();
    let model = window.visible("Claude default".to_owned()).unwrap();
    let send = window.visible(Id::new("composer-action")).unwrap();
    assert!(level.x < field.center_x() && model.x > field.center_x());
    assert!(model.x + model.width < send.x, "{model:?} {send:?}");
}

#[test]
fn a_model_is_named_as_in_claudes_list() {
    for (id, name) in [
        ("claude-opus-5-5", "Opus 5.5"),
        ("claude-sonnet-5", "Sonnet 5"),
        ("claude-haiku-4-5-20251001", "Haiku 4.5"),
        ("claude-3-5-sonnet-20241022", "Sonnet 3.5"),
        ("claude-opus-5-5[1m]", "Opus 5.5"),
        // Not like the ones known: as it is.
        ("opus", "opus"),
        ("claude-", "claude-"),
        ("claude-opus", "claude-opus"),
        ("claude-opus-5-fast", "claude-opus-5-fast"),
        ("gpt-5", "gpt-5"),
    ] {
        assert_eq!(model_name(id), name);
    }
}
