//! HU #35: following the replies, copying from them and opening their links, in a window without
//! a screen that keeps its scroll (`common/window.rs`).

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::boot;
use common::window::Window;
use iced::Size;
use iced_test::selector::id;
use talo_app::reading::{BLOCKED_LINK, Event, Follow, JUMP, Position};
use talo_app::{App, Message};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{Message as ChatMessage, MessageRole, MessageStatus};
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1200.0, 700.0);
const REPLY: &str = "Run **this**:\n```sh\ncargo test\n  --workspace\n```";

struct Thread {
    dir: TempDir,
    window: Window,
    id: String,
    messages: Vec<ChatMessage>,
}

/// `count` messages of mine, `line 0`, `line 1`…, then a reply being written.
async fn long_thread(count: usize) -> Thread {
    let mut messages: Vec<(MessageRole, String, MessageStatus)> = (0..count)
        .map(|n| {
            let content = format!("line {n}");
            (MessageRole::User, content, MessageStatus::Completed)
        })
        .collect();
    messages.push((
        MessageRole::Assistant,
        "Working".into(),
        MessageStatus::Streaming,
    ));
    thread(messages).await
}

async fn thread(messages: Vec<(MessageRole, String, MessageStatus)>) -> Thread {
    thread_with(messages, |app, _| app).await
}

async fn reply(content: &str, status: MessageStatus) -> Thread {
    thread(vec![(MessageRole::Assistant, content.into(), status)]).await
}

async fn thread_with(
    messages: Vec<(MessageRole, String, MessageStatus)>,
    prepare: impl FnOnce(App, &Path) -> App,
) -> Thread {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let id = core
        .create_conversation(None, "Reading".into(), None)
        .await
        .unwrap()
        .id;
    let messages = messages
        .into_iter()
        .enumerate()
        .map(|(index, (role, content, status))| ChatMessage {
            id: format!("m{index}"),
            conversation_id: id.clone(),
            sequence: index as i64 + 1,
            role,
            content,
            status,
            model_id: None,
            created_at: String::new(),
            updated_at: String::new(),
        })
        .collect();
    let app = prepare(boot(dir.path().to_path_buf()).await, dir.path());
    let mut thread = Thread {
        window: Window::open(app, SIZE).await,
        dir,
        id,
        messages,
    };
    thread.open().await;
    thread
}

impl Thread {
    async fn open(&mut self) {
        self.window.send(Message::Open(self.id.clone())).await;
        let loaded = Message::MessagesLoaded {
            conversation_id: self.id.clone(),
            result: Ok(self.messages.clone().into()),
        };
        self.window.send(loaded).await;
    }

    async fn event(&mut self, event: AgentEvent) {
        let next = common::next_event(&self.window.app, event);
        self.window.send(next).await;
    }

    /// `count` more lines of the reply arrive and are drawn.
    async fn write(&mut self, count: usize) {
        let text = "\n\nanother line".repeat(count);
        self.event(AgentEvent::Delta { text }).await;
        self.window.send(Message::FlushMarkdown).await;
        // Its words arrive, and the reply grows with them.
        while self.window.moves() {
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.window.wait(Duration::from_millis(1)).await;
        }
    }

    fn jump_shown(&mut self) -> bool {
        self.window.visible(JUMP).is_some()
    }
}

#[tokio::test]
async fn ca4_a_thread_opens_at_its_end() {
    let mut thread = long_thread(40).await;
    assert!(thread.window.scrolled().0 > 0.0);
    assert!(thread.window.at_end());
    assert!(!thread.jump_shown());

    thread.window.wheel(400.0).await;
    assert!(!thread.window.at_end());
    thread.open().await;
    assert!(thread.window.at_end());
    assert!(!thread.jump_shown());
}

#[tokio::test]
async fn ca4_what_fits_whole_has_no_button_even_when_it_did_not_fit_before() {
    let mut thread = long_thread(1).await;
    assert!(!thread.jump_shown());

    let mut thread = long_thread(10).await;
    thread.window.wheel(200.0).await;
    assert!(thread.jump_shown());
    thread.window.resize(Size::new(1200.0, 2000.0)).await;
    assert!(!thread.jump_shown());
    // And it follows again when it stops fitting.
    thread.window.resize(SIZE).await;
    assert!(thread.window.at_end());
}

#[tokio::test]
async fn ca4_sending_goes_to_the_end() {
    let mut thread = long_thread(40).await;
    thread.messages.pop();
    thread.open().await;
    thread.window.wheel(400.0).await;
    assert!(thread.jump_shown());
    use iced::widget::text_editor::{Action, Edit};
    let typed = Edit::Paste(std::sync::Arc::new("go on".into()));
    let _ = thread.window.app.update(Message::Edit(Action::Edit(typed)));
    // Its run is not started: only what sending does at once, and its scroll.
    let sent = thread.window.app.update(Message::Send);
    drop(sent);
    thread.window.send(Message::FlushMarkdown).await;
    assert_eq!(thread.window.app.chat().unwrap().messages.len(), 42);
    assert!(thread.window.at_end());
    assert!(!thread.jump_shown());
}

#[tokio::test]
async fn ca1_the_end_stays_in_sight_with_text_activity_and_another_size() {
    let mut thread = long_thread(40).await;
    for _ in 0..3 {
        let before = thread.window.scrolled().2;
        thread.write(20).await;
        assert!(thread.window.scrolled().2 > before);
        assert!(thread.window.at_end());
    }
    let status = AgentEvent::Status {
        text: "Thinking".into(),
    };
    thread.event(status).await;
    assert!(thread.window.visible("Thinking").is_some());
    for size in [
        Size::new(900.0, 400.0),
        Size::new(1500.0, 900.0),
        Size::new(1000.0, 500.0),
    ] {
        thread.window.resize(size).await;
        assert!(thread.window.at_end(), "{size:?}");
    }
    assert!(!thread.jump_shown());
}

#[tokio::test]
async fn ca1_48_px_from_the_end_still_follow_and_49_do_not() {
    let mut thread = long_thread(40).await;
    thread.window.wheel(48.0).await;
    assert!(!thread.jump_shown());
    thread.write(1).await;
    assert!(thread.window.at_end());

    thread.window.wheel(49.0).await;
    assert!(thread.jump_shown());
    thread.write(1).await;
    assert!(!thread.window.at_end());
}

#[tokio::test]
async fn ca2_what_is_read_does_not_move_while_the_reply_goes_on() {
    let mut thread = long_thread(60).await;
    thread.window.wheel(1500.0).await;
    let (offset, ..) = thread.window.scrolled();
    let (line, before) = (0..60)
        .map(|n| format!("line {n}"))
        .find_map(|line| {
            let bounds = thread.window.visible(line.as_str())?;
            (bounds.y > 100.0).then_some((line, bounds))
        })
        .unwrap();
    thread.write(50).await;
    let title = "cargo test".to_owned();
    thread.event(AgentEvent::Status { text: title }).await;
    assert_eq!(thread.window.scrolled().0, offset);
    assert_eq!(thread.window.visible(line.as_str()), Some(before));
    assert!(thread.jump_shown());
}

#[tokio::test]
async fn ca3_the_button_goes_to_the_end_and_follows_again() {
    let mut thread = long_thread(40).await;
    thread.window.wheel(600.0).await;
    let button = thread.window.visible(JUMP).unwrap();
    let field = thread.window.visible(id("composer")).unwrap();
    assert!(button.y + button.height < field.y);
    // Its icon goes before the text: the button is centered, the text a bit to the right.
    assert!((button.center_x() - field.center_x()).abs() < 12.0);

    thread.window.press(JUMP).await;
    assert!(thread.window.at_end());
    assert!(!thread.jump_shown());
    thread.write(20).await;
    assert!(thread.window.at_end());
}

#[tokio::test]
async fn ca3_scrolling_to_the_end_by_hand_follows_again() {
    let mut thread = long_thread(40).await;
    thread.window.wheel(600.0).await;
    thread.window.wheel(-900.0).await;
    assert!(!thread.jump_shown());
    thread.write(20).await;
    assert!(thread.window.at_end());
}

#[tokio::test]
async fn ca2_a_long_text_that_arrives_lets_go_of_who_scrolls_up() {
    let mut thread = long_thread(40).await;
    let text = "\n\nanother line".repeat(200);
    thread.event(AgentEvent::Delta { text }).await;
    thread.window.send(Message::FlushMarkdown).await;
    // As a finger on the trackpad: small steps, one after the other.
    for _ in 0..15 {
        thread.window.wheel(6.0).await;
    }
    assert!(thread.jump_shown());
    let (place, _, height) = thread.window.scrolled();
    tokio::time::sleep(Duration::from_millis(500)).await;
    thread.window.wait(Duration::from_millis(1)).await;
    let (still, _, more) = thread.window.scrolled();
    assert!(more > height, "it goes on arriving");
    assert_eq!(still, place);
}

#[tokio::test]
async fn ca2_scrolling_up_slowly_while_text_arrives_is_not_undone_forever() {
    let mut thread = long_thread(40).await;
    for _ in 0..3 {
        thread.window.wheel(20.0).await;
        thread.write(1).await;
    }
    assert!(thread.jump_shown());
    let place = thread.window.scrolled().0;
    thread.write(5).await;
    assert_eq!(thread.window.scrolled().0, place);

    // Small steps with rests in between do not add up.
    let mut thread = long_thread(40).await;
    for _ in 0..5 {
        thread.window.wheel(20.0).await;
        thread.write(1).await;
        thread.write(1).await;
        assert!(thread.window.at_end());
    }
}

#[tokio::test]
async fn ca2_the_first_step_up_after_opening_the_same_thread_again_counts() {
    let mut thread = long_thread(40).await;
    thread.open().await;
    thread.window.wheel(60.0).await;
    assert!(thread.jump_shown());
    assert!(!thread.window.at_end());
}

#[tokio::test]
async fn ca2_a_narrower_and_taller_window_keeps_the_place() {
    let long = "words that wrap in a narrow window ".repeat(25);
    let mut thread = reply(&long, MessageStatus::Completed).await;
    thread.window.resize(Size::new(1200.0, 360.0)).await;
    thread.window.wheel(1000.0).await;
    assert!(thread.jump_shown());
    let (_, _, content) = thread.window.scrolled();
    thread.window.resize(Size::new(560.0, 470.0)).await;
    let (offset, view, now) = thread.window.scrolled();
    assert!(content <= view && view < now, "{content} {view} {now}");
    assert_eq!(offset, 0.0);
    assert!(thread.jump_shown());
}

#[tokio::test]
async fn ca3_the_wheel_works_over_the_button() {
    let mut thread = long_thread(40).await;
    thread.window.wheel(600.0).await;
    let place = thread.window.scrolled().0;
    let button = thread.window.visible(JUMP).unwrap().center();
    thread.window.wheel_at(button, 100.0).await;
    assert_eq!(thread.window.scrolled().0, place - 100.0);
    thread.window.wheel_at(button, -30.0).await;
    assert_eq!(thread.window.scrolled().0, place - 70.0);
}

#[tokio::test]
async fn settings_and_the_sidebar_keep_the_place() {
    for reading in [false, true] {
        let mut thread = long_thread(40).await;
        if reading {
            thread.window.wheel(600.0).await;
        }
        let place = thread.window.scrolled().0;
        for message in [
            Message::OpenSettings,
            Message::CloseSettings,
            Message::ToggleSidebar,
            Message::ToggleSidebar,
        ] {
            thread.window.send(message.clone()).await;
            if matches!(message, Message::OpenSettings) {
                continue;
            }
            assert_eq!(thread.window.scrolled().0, place, "{message:?} {reading}");
            assert_eq!(thread.jump_shown(), reading);
        }
    }
}

#[test]
fn text_arriving_while_scrolling_up_does_not_pull_down() {
    let at = |offset, content| Position {
        offset,
        view: 500.0,
        content,
    };
    let mut follow = Follow::default();
    assert!(!follow.moved(at(1500.0, 2000.0)));
    // In one frame, 100 px up and 30 px of new text.
    assert!(!follow.moved(at(1400.0, 2030.0)));
    assert!(!follow.following());
    // Only new text.
    let mut follow = Follow::default();
    assert!(!follow.moved(at(1500.0, 2000.0)));
    assert!(follow.moved(at(1500.0, 2300.0)));
    assert!(follow.following());
}

#[tokio::test]
async fn ca5_copy_takes_the_whole_message_as_written() {
    let mine = "  fix **it**\n".to_owned();
    let mut thread = thread(vec![(
        MessageRole::User,
        mine.clone(),
        MessageStatus::Completed,
    )])
    .await;
    thread.window.press(id("copy-message")).await;
    assert_eq!(thread.window.copied, [mine]);

    for status in [
        MessageStatus::Completed,
        MessageStatus::Interrupted,
        MessageStatus::Failed,
    ] {
        let mut thread = reply(REPLY, status).await;
        thread.window.press(id("copy-message")).await;
        assert_eq!(thread.window.copied, [REPLY]);
    }
}

#[tokio::test]
async fn ca5_no_copy_while_the_reply_is_written_nor_without_text() {
    let mut thread = reply(REPLY, MessageStatus::Streaming).await;
    assert!(thread.window.visible(id("copy-message")).is_none());
    let mut thread = reply("", MessageStatus::Interrupted).await;
    assert!(thread.window.visible("Interrupted").is_some());
    assert!(thread.window.visible(id("copy-message")).is_none());
}

#[tokio::test]
async fn ca5_copied_shows_for_2_seconds_on_the_last_one_pressed() {
    let mut thread = reply(REPLY, MessageStatus::Completed).await;
    assert!(thread.window.visible("Copied").is_none());
    thread.window.press(id("copy-message")).await;
    let start = std::time::Instant::now();
    assert!(thread.window.visible("Copied").is_some());
    // An older timer does not end a newer notice.
    thread.window.press(id("copy-code")).await;
    let old = Message::Reading(Event::CopyEnded { copy: 1 });
    thread.window.send(old).await;
    let copied = thread.window.visible("Copied").unwrap();
    let code = thread.window.visible(id("copy-code")).unwrap();
    assert!(code.contains(copied.center()));

    thread.window.wait(Duration::from_secs(3)).await;
    assert!(start.elapsed() >= Duration::from_secs(2));
    assert!(thread.window.visible("Copied").is_none());
}

#[tokio::test]
async fn ca6_a_block_copies_only_its_code() {
    let mut thread = reply(REPLY, MessageStatus::Completed).await;
    thread.window.press(id("copy-code")).await;
    assert_eq!(thread.window.copied, ["cargo test\n  --workspace"]);

    // Its own line breaks and tabs stay; only the one before the closing fence goes.
    let content = "- a list\n\n  ```\n  \tone\n\n  ```\n\n> ```rust\n> two\n> ```";
    let mut thread = reply(content, MessageStatus::Streaming).await;
    thread.window.press(id("copy-code")).await;
    let copied = thread.window.visible("Copied").unwrap();
    assert!(copied.y < thread.window.visible("rust").unwrap().y);
    assert_eq!(thread.window.copied, ["\tone\n"]);
}

/// A program that writes its arguments to `opened`, one per line, or fails with `failure`.
fn opener(dir: &Path, failure: Option<&str>) -> PathBuf {
    let path = dir.join("opener");
    let end = failure.map_or(String::new(), |text| format!("echo '{text}' >&2\nexit 1\n"));
    let opened = dir.join("opened");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\n{end}",
        opened.display()
    );
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

async fn link_thread(failure: Option<&'static str>) -> Thread {
    let messages = vec![(
        MessageRole::Assistant,
        "[docs](https://example.com/docs)".into(),
        MessageStatus::Completed,
    )];
    thread_with(messages, |app, dir| {
        app.with_link_opener(opener(dir, failure))
    })
    .await
}

fn opened(thread: &Thread) -> String {
    fs::read_to_string(thread.dir.path().join("opened")).unwrap_or_default()
}

#[tokio::test]
async fn ca7_a_click_on_a_web_link_opens_it() {
    let mut thread = link_thread(None).await;
    let reply = thread.window.visible(id("reply")).unwrap();
    let on_text = iced::Point::new(reply.x + 8.0, reply.y + 10.0);
    thread.window.click(on_text).await;
    thread.window.wait(Duration::from_secs(5)).await;
    assert_eq!(opened(&thread), "https://example.com/docs\n");
    let chat = thread.window.app.chat().unwrap();
    assert_eq!((chat.messages.len(), &chat.error), (1, &None));

    let shell = "HTTP://example.com/$(id)?a=1&b='2'";
    thread.window.send(Message::Link(shell.into())).await;
    thread.window.wait(Duration::from_secs(5)).await;
    let opened = opened(&thread);
    let last = opened.lines().last().unwrap();
    assert!(
        last.starts_with("http://example.com/$(id)?a=1&b="),
        "{last}"
    );
}

#[tokio::test]
async fn ca7_a_link_the_system_cannot_open_says_why() {
    let mut thread = link_thread(Some("No application")).await;
    let link = Message::Link("https://example.com".into());
    thread.window.send(link.clone()).await;
    thread.window.wait(Duration::from_secs(5)).await;
    let error = "Could not open the link: No application";
    assert!(thread.window.visible(error).is_some());
    // The late failure of another thread's link is not shown here.
    thread.open().await;
    assert!(thread.window.visible(error).is_none());
    let late = Event::LinkFailed {
        conversation_id: "another".into(),
        error: "No application".into(),
    };
    thread.window.send(Message::Reading(late)).await;
    assert!(thread.window.visible(error).is_none());

    let app = thread.window.app;
    thread.window = Window::open(app.with_link_opener("/no/such/opener"), SIZE).await;
    thread.window.send(link).await;
    thread.window.wait(Duration::from_secs(5)).await;
    let error = "Could not open the link: No such file or directory (os error 2)";
    assert!(thread.window.visible(error).is_some());
}

#[tokio::test]
async fn ca8_other_links_are_not_opened() {
    let mut thread = link_thread(None).await;
    for link in [
        "file:///etc/hosts",
        "javascript:alert(1)",
        "src/main.rs",
        "httpx://example.com",
        "-a",
        "",
    ] {
        thread.open().await;
        assert!(thread.window.visible(BLOCKED_LINK).is_none());
        thread.window.send(Message::Link(link.into())).await;
        assert!(thread.window.visible(BLOCKED_LINK).is_some(), "{link}");
        assert_eq!(opened(&thread), "");
    }
    // The next good one clears the notice.
    let link = Message::Link("https://example.com".into());
    thread.window.send(link).await;
    assert!(thread.window.visible(BLOCKED_LINK).is_none());
}

#[tokio::test]
async fn ca7_a_web_link_that_is_not_valid_says_why() {
    let mut thread = link_thread(None).await;
    for link in ["http://localhost:PORT/", "HTTPS://localhost:99999"] {
        thread.open().await;
        thread.window.send(Message::Link(link.into())).await;
        let error = "Could not open the link: invalid port number";
        assert!(thread.window.visible(error).is_some(), "{link}");
        assert_eq!(opened(&thread), "");
    }
}

#[test]
fn steps_up_in_the_same_frame_as_a_new_line_add_up_too() {
    // The scrollable goes to its new end by itself, and the finger goes up 6 from there.
    let mut follow = Follow::default();
    let (view, mut content) = (400.0, 1000.0);
    let _ = follow.moved(Position { offset: content - view, view, content });
    for _ in 0..9 {
        content += 35.0;
        let _ = follow.moved(Position { offset: content - view - 6.0, view, content });
        if !follow.following() {
            break;
        }
        let _ = follow.moved(Position { offset: content - view, view, content });
    }
    assert!(!follow.following());
}

#[test]
fn steps_up_in_the_same_frame_as_the_return_to_the_end_add_up_too() {
    let mut follow = Follow::default();
    let (view, mut content) = (400.0, 1000.0);
    let mut offset = content - view;
    let _ = follow.moved(Position { offset, view, content });
    for _ in 0..9 {
        // It grows below the visible part, which asks for the end, and that comes with the step.
        content += 35.0;
        if !follow.moved(Position { offset, view, content }) {
            break;
        }
        offset = content - view - 6.0;
        let _ = follow.moved(Position { offset, view, content });
    }
    assert!(!follow.following());
}
