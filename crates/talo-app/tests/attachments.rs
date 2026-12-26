//! HU #48: images in the message field and in the messages, with the fake `claude`.

mod common;

use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;

use common::boot;
use common::claude::{chats, fake, finish, open, send, start, type_text};
use common::window::Window;
use iced::Size;
use iced_test::selector::id;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use talo_app::attachments::Event;
use talo_app::viewer;
use talo_app::{App, ComposerAction, Message};
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1200.0, 800.0);
const ONLY: &str = "Only PNG, JPEG, GIF and WebP images can be attached.";
const UNSUPPORTED: &str = "This model does not support images.";

fn picture(format: ImageFormat) -> Vec<u8> {
    let image = RgbImage::from_fn(40, 20, |x, _| Rgb([(x * 6) as u8, 90, 200]));
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::from(image).write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

struct Files(TempDir);

impl Files {
    fn new() -> Self {
        Self(tempdir().unwrap())
    }

    fn with(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn png(&self, name: &str) -> PathBuf {
        self.with(name, &picture(ImageFormat::Png))
    }
}

async fn drop_file(app: &mut App, file: PathBuf) {
    send(app, Message::Attach(Event::Dropped(file))).await;
}

fn can_send(app: &App) -> bool {
    app.composer_action() == ComposerAction::Send { enabled: true }
}

#[tokio::test]
async fn ca5_the_four_formats_are_attached_by_dropping_or_choosing_them() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let files = Files::new();
    let formats = [
        ("a.png", ImageFormat::Png),
        ("b.JPG", ImageFormat::Jpeg),
        ("c.gif", ImageFormat::Gif),
    ];
    for (name, format) in formats {
        drop_file(&mut app, files.with(name, &picture(format))).await;
    }
    let chosen = vec![files.with("d.webp", &picture(ImageFormat::WebP)), files.png("e.png")];
    send(&mut app, Message::Attach(Event::Picked(chosen))).await;
    assert_eq!(app.attached(), 5);
    assert!(app.attach_notices().is_empty());
}

#[tokio::test]
async fn ca5_each_has_a_thumbnail_and_its_x_takes_it_out() {
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    assert!(window.visible(id("attach")).is_some());
    let before = window.visible(id("composer")).unwrap();
    let files = Files::new();
    let picked = vec![files.png("a.png"), files.png("b.png")];
    window.send(Message::Attach(Event::Picked(picked))).await;
    window.wait(Duration::from_millis(400)).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    window.wait(Duration::from_millis(50)).await;

    assert!(window.visible(id("attached")).is_some());
    assert!(window.visible(id("composer")).unwrap().height > before.height + 50.0);
    window.press(id("remove-image")).await;
    assert_eq!(window.app.attached(), 1);
    window.press(id("remove-image")).await;
    assert_eq!(window.app.attached(), 0);
    tokio::time::sleep(Duration::from_millis(500)).await;
    window.wait(Duration::from_millis(50)).await;
    assert_eq!(window.visible(id("composer")).unwrap().height, before.height);
}

/// The example of the issue.
#[tokio::test]
async fn ca6_what_cannot_be_attached_is_said_and_the_rest_stays() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let files = Files::new();
    let mut large = picture(ImageFormat::Png);
    large.resize(51 * 1024 * 1024, 0);
    drop_file(&mut app, files.png("foto.png")).await;
    drop_file(&mut app, files.with("video.mp4", b"video")).await;
    drop_file(&mut app, files.with("grande.png", &large)).await;
    assert_eq!(app.attached(), 1);
    assert_eq!(app.attach_notices(), [ONLY, "grande.png is larger than 50 MB."]);

    // Another type under a known extension, and one that starts well and is broken.
    let gif = picture(ImageFormat::Gif);
    for bytes in [&gif[..], b"\x89PNG\r\n\x1a\nbroken"] {
        let chosen = vec![files.with("other.png", bytes)];
        send(&mut app, Message::Attach(Event::Picked(chosen))).await;
        assert_eq!(app.attached(), 1);
        assert!(app.attach_notices().contains(&ONLY));
    }
    type_text(&mut app, "x");
    assert!(app.attach_notices().is_empty());
}

#[tokio::test]
async fn ca6_there_are_ten_at_most() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let files = Files::new();
    let chosen = (0..9).map(|n| files.png(&format!("{n}.png"))).collect();
    send(&mut app, Message::Attach(Event::Picked(chosen))).await;
    assert!(app.attach_notices().is_empty());
    let more = (0..2).map(|n| files.png(&format!("more{n}.png"))).collect();
    send(&mut app, Message::Attach(Event::Picked(more))).await;
    assert_eq!(app.attached(), 10);
    assert_eq!(app.attach_notices(), ["You can attach up to 10 images."]);
}

#[tokio::test]
async fn ca7_the_bubble_has_the_images_also_after_a_restart() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let files = Files::new();
    drop_file(&mut app, files.png("a.png")).await;
    drop_file(&mut app, files.png("b.png")).await;
    assert!(!can_send(&app), "a message needs text");
    let run = start(&mut app, "mira esto-ca7");
    let shown = |app: &App| {
        let pictures = app.chat().unwrap().pictures(0);
        pictures.iter().filter(|picture| picture.is_loaded()).count()
    };
    assert_eq!(app.attached(), 0);
    assert_eq!(shown(&app), 2, "at once");
    finish(&mut app, run).await;
    assert_eq!(app.chat().unwrap().error, None);
    assert_eq!(shown(&app), 2);
    let prompts = std::fs::read_to_string(fake().join("prompts")).unwrap();
    let prompt = prompts.lines().find(|line| line.contains("esto-ca7")).unwrap();
    assert_eq!(prompt.matches(r#""type":"image""#).count(), 2);

    drop(app);
    let app = boot(dir.path().to_path_buf()).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    window.wait(Duration::from_millis(500)).await;
    assert_eq!(shown(&window.app), 2);
    assert!(window.visible(id("picture")).is_some());
}

#[tokio::test]
async fn ca7_the_first_message_of_a_new_thread_takes_its_images() {
    let (_dir, mut app, _) = chats(&[]).await;
    let (_files, file) = files_png();
    drop_file(&mut app, file).await;
    assert_eq!(app.attached(), 1);
    let run = start(&mut app, "hola");
    finish(&mut app, run).await;
    assert_eq!(app.chat().unwrap().pictures(0).len(), 1);
    assert_eq!(app.attached(), 0);
}

fn files_png() -> (Files, PathBuf) {
    let files = Files::new();
    let file = files.png("a.png");
    (files, file)
}

#[tokio::test]
async fn ca7_if_it_fails_text_and_images_come_back() {
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let (_files, file) = files_png();
    drop_file(&mut app, file).await;
    std::fs::write(dir.path().join("attachments"), "in the way").unwrap();
    let run = start(&mut app, "mira");
    finish(&mut app, run).await;
    let error = app.chat().unwrap().error.clone().unwrap();
    assert!(error.starts_with("Could not send the message: Could not save the images"), "{error}");
    assert_eq!(app.composer_text().trim(), "mira");
    assert_eq!(app.attached(), 1);
    assert!(app.chat().unwrap().messages.is_empty());
}

#[tokio::test]
async fn the_images_not_sent_stay_with_their_thread() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let (_files, file) = files_png();
    // It is read while another thread is open, and it is still of the first.
    let reading = app.update(Message::Attach(Event::Dropped(file)));
    type_text(&mut app, "x");
    assert!(!can_send(&app), "it would go without its image");
    open(&mut app, &ids[1]).await;
    common::run(&mut app, reading).await;
    assert_eq!(app.attached(), 0);
    open(&mut app, &ids[0]).await;
    assert_eq!(app.attached(), 1);
    assert!(can_send(&app));
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.attached(), 0);
    open(&mut app, &ids[0]).await;
    assert_eq!(app.attached(), 1);
}

#[tokio::test]
async fn ca8_an_agent_that_does_not_see_images_gets_none() {
    let (dir, app, ids) = chats(&["A"]).await;
    drop(app);
    let db = rusqlite::Connection::open(dir.path().join("talo.db")).unwrap();
    db.execute(
        "INSERT INTO external_sessions (id, conversation_id, provider, external_id, created_at) \
         VALUES ('s', ?1, 'opencode', 'x', '2026-01-01T00:00:00Z')",
        [&ids[0]],
    )
    .unwrap();
    drop(db);
    let app = boot(dir.path().to_path_buf()).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    assert!(!window.app.takes_images());
    assert!(window.visible(id("attach")).is_none());
    let (_files, file) = files_png();
    window.send(Message::Attach(Event::Dropped(file))).await;
    assert_eq!(window.app.attached(), 0);
    assert_eq!(window.app.attach_notices(), [UNSUPPORTED]);
    assert_eq!(window.count(UNSUPPORTED), 1);
}

#[tokio::test]
async fn a_file_dropped_over_the_side_panel_shows_the_field_it_goes_to() {
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    window.press(id("side-panel-toggle")).await;
    window.press(id("side-panel-maximize")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    window.wait(Duration::from_millis(50)).await;
    let covers = |window: &mut Window| {
        let panel = window.visible(id("side-panel")).unwrap();
        panel.width == window.visible(id("main")).unwrap().width
    };
    assert!(covers(&mut window));
    let (_files, file) = files_png();
    window.send(Message::Attach(Event::Dropped(file))).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    window.wait(Duration::from_millis(50)).await;
    assert_eq!(window.app.attached(), 1);
    assert!(!covers(&mut window));
}

/// A picture of noise, that no format makes small.
fn noise(width: u32, height: u32) -> DynamicImage {
    let mut seed = 7u32;
    let image = RgbImage::from_fn(width, height, |_, _| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [r, g, b, _] = seed.to_le_bytes();
        Rgb([r, g, b])
    });
    image.into()
}

fn smooth(width: u32, height: u32) -> DynamicImage {
    RgbImage::from_fn(width, height, |x, y| Rgb([(x / 4) as u8, (y / 3) as u8, 160])).into()
}

/// A screenshot of a Retina screen is easily larger than what can be sent.
#[tokio::test]
async fn an_image_too_large_to_be_sent_is_made_smaller() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let mut png = Cursor::new(Vec::new());
    noise(2000, 1300).write_to(&mut png, ImageFormat::Png).unwrap();
    let png = png.into_inner();
    assert!(png.len() > 5 * 1024 * 1024);
    let files = Files::new();
    drop_file(&mut app, files.with("screen.png", &png)).await;
    assert!(app.attach_notices().is_empty());
    assert_eq!(app.attached(), 1);
}

#[tokio::test]
async fn a_click_makes_an_image_large_and_another_or_esc_puts_it_back() {
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    let files = Files::new();
    let wide = files.with("wide.png", &{
        let mut bytes = Cursor::new(Vec::new());
        smooth(900, 600).write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    });
    window.send(Message::Attach(Event::Dropped(wide))).await;
    rest(&mut window).await;
    // From the message field.
    window.press(id("attached")).await;
    assert!(window.app.has_viewer());
    window.press(id("viewer")).await;
    rest(&mut window).await;
    assert!(!window.app.has_viewer());

    let run = start(&mut window.app, "mira");
    finish(&mut window.app, run).await;
    rest(&mut window).await;
    // Whole, over its words and not in their bubble.
    let picture = window.visible(id("picture")).unwrap();
    let bubble = window.visible(id("bubble")).unwrap();
    assert_eq!((picture.width, picture.height), (300.0, 200.0));
    assert!(picture.y + picture.height < bubble.y);
    assert_eq!(picture.x + picture.width, bubble.x + bubble.width);

    window.press(id("picture")).await;
    assert!(window.app.has_viewer());
    // Esc is for it, and not for the reply.
    window.send(Message::Escape).await;
    rest(&mut window).await;
    assert!(!window.app.has_viewer());
    // One that is not there opens nothing.
    let gone = viewer::What::Field(99);
    window.send(Message::Viewer(viewer::Event::Open(gone))).await;
    assert!(!window.app.has_viewer());
}

/// What moves gets to its place.
async fn rest(window: &mut Window) {
    window.wait(Duration::from_millis(20)).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    window.wait(Duration::from_millis(50)).await;
}
