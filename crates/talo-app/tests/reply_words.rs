//! The words of a reply arrive one after the other, from blurred to sharp; what a thread already had
//! when it was opened is there.

mod common;

use std::time::{Duration, Instant};

use common::window::Window;
use common::{boot, next_event};
use iced::Size;
use iced_test::selector::id;
use talo_app::Message;
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{Message as ChatMessage, MessageRole, MessageStatus};
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(900.0, 640.0);
const SHORT: Duration = Duration::from_millis(16);
const LATER: Duration = Duration::from_secs(3);
const TEXT: &str = "Hi! The **side panel** opens with `cmd shift e` and\nkeeps its [width](https://a.b) \
    in every thread, also after the app is closed and opened again, so nothing has to be put back in its place.\n\n\
    ## What changes\n\n- One tab per file\n- The last one stays\n\n```rust\nfn main() {\n    run();\n}\n```\n";

/// An open thread whose reply goes on after `said`.
async fn thread(said: &str) -> (TempDir, Window) {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let thread = core.create_conversation(None, "Words".into(), None).await.unwrap();
    let app = boot(dir.path().to_path_buf()).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(thread.id.clone())).await;
    let message = |sequence, role, content: &str, status| ChatMessage {
        id: format!("m{sequence}"),
        conversation_id: thread.id.clone(),
        sequence,
        role,
        content: content.into(),
        status,
        model_id: None,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let messages = vec![
        message(1, MessageRole::User, "hello", MessageStatus::Completed),
        message(2, MessageRole::Assistant, said, MessageStatus::Streaming),
    ];
    let conversation_id = thread.id.clone();
    window.send(Message::MessagesLoaded { conversation_id, result: Ok(messages.into()) }).await;
    (dir, window)
}

async fn says(window: &mut Window, text: &str) {
    let event = next_event(&window.app, AgentEvent::Delta { text: text.into() });
    let _ = window.app.update(event);
    let _ = window.app.update(Message::FlushMarkdown);
}

/// Whether a word is on its way at `now`.
fn goes_on(window: &mut Window, now: Instant) -> bool {
    window.next_frame(now).is_some_and(|next| next - now == SHORT)
}

#[tokio::test]
async fn new_words_come_little_by_little_and_end_as_any_text() {
    let (_whole, mut whole) = thread(TEXT).await;
    let (_dir, mut window) = thread("").await;
    says(&mut window, TEXT).await;
    let now = Instant::now();
    let (start, next) = window.picture(now);
    assert_eq!(next, Some(now + SHORT));
    let (middle, _) = window.picture(now + Duration::from_millis(300));
    let (end, _) = window.picture(now + LATER);
    let (still, _) = whole.picture(now + LATER);
    assert!(start != middle && middle != end);
    assert!(end == still, "it ends as a text that was there");
    assert!(!goes_on(&mut window, now + LATER), "at rest there are no frames");
}

#[tokio::test]
async fn a_line_that_is_there_is_whole_while_the_next_one_comes() {
    let (_dir, mut window) = thread("").await;
    says(&mut window, TEXT.split("\n\n").next().unwrap()).await;
    let now = Instant::now();
    // The first line has the inline code, whose background goes a bit under it.
    let row = SIZE.width as usize * 2 * 4;
    let (coming, _) = window.picture(now + Duration::from_millis(1600));
    let reply = window.visible(id("reply")).unwrap();
    let first = reply.y as usize * 2 * row..(reply.y + 25.0) as usize * 2 * row;
    let (end, _) = window.picture(now + LATER);
    assert!(coming != end, "the second line still comes");
    assert!(coming[first.clone()] == end[first]);
}

/// A reply longer than the window, told in one go, as Claude does now and then.
fn burst() -> String {
    let line = "The panel opens beside the thread and keeps its width after the app is closed. ".repeat(4);
    (1..=12).map(|part| format!("## Part {part}\n\n{line}\n\n- One {line}\n- Two\n\n")).collect()
}

#[tokio::test]
async fn a_long_text_told_at_once_takes_its_place_line_by_line() {
    let text = burst();
    let (_whole, mut whole) = thread(&text).await;
    let (_, _, full) = whole.scrolled();
    let (_dir, mut window) = thread("").await;
    says(&mut window, &text).await;
    let now = Instant::now();
    let mut heights = Vec::new();
    for step in 0..6 {
        window.next_frame(now + Duration::from_millis(400) * step);
        heights.push(window.scrolled().2);
    }
    assert!(heights.is_sorted() && heights[1] < heights[5], "{heights:?}");
    assert!(heights[5] < full * 0.6, "not all at once: {heights:?} of {full}");
    window.next_frame(now + Duration::from_secs(60));
    assert_eq!(window.scrolled().2, full);
    assert!(!goes_on(&mut window, now + Duration::from_secs(60)));
}

#[tokio::test]
async fn a_long_text_goes_on_arriving_after_its_reply_ends() {
    let text = burst();
    let (_whole, mut whole) = thread(&text).await;
    let (_, _, full) = whole.scrolled();
    let (_dir, mut window) = thread("").await;
    says(&mut window, &text).await;
    let now = Instant::now();
    window.next_frame(now + Duration::from_millis(400));
    let chat = window.app.chat().unwrap();
    let conversation_id = chat.conversation.id.clone();
    let mut messages = chat.messages.clone();
    messages.last_mut().unwrap().status = MessageStatus::Completed;
    let _ = window.app.update(Message::Finished { conversation_id: conversation_id.clone(), error: None });
    let _ = window.app.update(Message::MessagesLoaded { conversation_id, result: Ok(messages.into()) });
    assert!(goes_on(&mut window, now + Duration::from_millis(450)));
    let height = window.scrolled().2;
    assert!(height < full * 0.6, "{height} of {full}");
}

#[tokio::test]
async fn what_a_thread_had_when_it_was_opened_does_not_move() {
    let (_dir, mut window) = thread(TEXT).await;
    let now = Instant::now();
    assert!(!goes_on(&mut window, now));
    // What comes after it does.
    says(&mut window, "One more thing.").await;
    assert!(goes_on(&mut window, Instant::now()));
}

#[tokio::test]
async fn with_less_motion_the_words_are_there_at_once() {
    let (_dir, mut window) = thread("").await;
    let less = Message::ByProject(talo_app::by_project::Event::LessMotion(true));
    window.send(less).await;
    says(&mut window, TEXT).await;
    assert!(!goes_on(&mut window, Instant::now()));
}

/// Writes the frames of an arrival to `TALO_FRAMES`, to look at them.
#[tokio::test]
#[ignore = "only to look at it"]
async fn frames() {
    let Ok(folder) = std::env::var("TALO_FRAMES") else {
        return;
    };
    let (_dir, mut window) = thread("").await;
    // The first pictures are slow.
    for _ in 0..3 {
        window.picture(Instant::now());
    }
    // As an agent says it: some 30 words a second.
    let mut words = TEXT.split_inclusive(' ').peekable();
    let start = Instant::now();
    let mut said = 0;
    let mut pictures = Vec::new();
    while start.elapsed() < Duration::from_millis(4200) {
        let began = Instant::now();
        while said < (began - start).as_millis() / 33 && words.peek().is_some() {
            said += 1;
            says(&mut window, words.next().unwrap()).await;
        }
        pictures.push(window.picture(began).0);
        println!("frame {} {:?}", (began - start).as_secs_f32(), began.elapsed());
        std::thread::sleep(SHORT.saturating_sub(began.elapsed()));
    }
    for (step, picture) in pictures.into_iter().enumerate() {
        let (width, height) = (SIZE.width as u32 * 2, SIZE.height as u32 * 2);
        let picture = image::RgbaImage::from_raw(width, height, picture).unwrap();
        picture.save(format!("{folder}/{step:03}.png")).unwrap();
    }
}
