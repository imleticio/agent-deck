//! HU #27 CA1–CA4: the shape of the messages and of the message field, laid out headless
//! (`iced_test`). Esc and stopping a real run are in `tests/agent.rs`, the empty thread in
//! `tests/new_conversation.rs`.

mod common;

use std::sync::Arc;

use common::{boot, run};
use iced::widget::text_editor::{self, Edit};
use iced::{Rectangle, Size, font};
use iced_test::Simulator;
use iced_test::selector::id;
use talo_app::{App, ComposerAction, Message, styles, theme};
use talo_core::Core;
use talo_core::agents::{AgentEvent, AgentTask};
use talo_core::models::{Message as ChatMessage, MessageRole, MessageStatus};
use tempfile::{TempDir, tempdir};

/// Wide enough for the column to reach its maximum.
const WINDOW: Size = Size::new(1400.0, 900.0);
const COLUMN: f32 = 736.0;
/// 14 px text with a line height of 1.625.
const LINE: f32 = 22.75;

async fn update(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

/// An empty message is a reply that did not say anything yet.
async fn thread(messages: &[(MessageRole, &str)]) -> (TempDir, App) {
    thread_in(WINDOW, messages).await
}

async fn thread_in(window: Size, messages: &[(MessageRole, &str)]) -> (TempDir, App) {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let thread = core
        .create_conversation(None, "Shape".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let resized = Message::WindowResized(iced::window::Id::unique(), window);
    update(&mut app, resized).await;
    update(&mut app, Message::Open(thread.id.clone())).await;
    let messages = messages
        .iter()
        .enumerate()
        .map(|(index, (role, content))| ChatMessage {
            id: format!("m{index}"),
            conversation_id: thread.id.clone(),
            sequence: index as i64 + 1,
            role: *role,
            content: (*content).into(),
            status: if content.is_empty() {
                MessageStatus::Streaming
            } else {
                MessageStatus::Completed
            },
            model_id: None,
            created_at: String::new(),
            updated_at: String::new(),
        })
        .collect::<Vec<_>>();
    let loaded = Message::MessagesLoaded {
        conversation_id: thread.id,
        result: Ok(messages.into()),
    };
    update(&mut app, loaded).await;
    (dir, app)
}

fn screen(app: &App) -> Simulator<'_, Message> {
    Simulator::with_size(iced::Settings::default(), app.window_size(), app.view())
}

fn bounds(app: &App, name: &'static str) -> Rectangle {
    screen(app)
        .find(id(name))
        .unwrap_or_else(|_| panic!("{name} is on screen"))
        .bounds()
}

fn text_at(app: &App, content: &str) -> Option<Rectangle> {
    screen(app).find(content).ok().map(|text| text.bounds())
}

fn type_text(app: &mut App, value: &str) {
    let _ = app.update(Message::Edit(text_editor::Action::Edit(Edit::Paste(
        Arc::new(value.to_owned()),
    ))));
}

fn near(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < 0.6
}

#[tokio::test]
async fn hu27_ca1_my_messages_are_bubbles_on_the_right_up_to_80_percent_of_a_736_px_column() {
    let long = "a long message ".repeat(40);
    let (_dir, app) = thread(&[(MessageRole::User, &long)]).await;
    let column = bounds(&app, "messages");
    assert_eq!(column.width, COLUMN);
    let bubble = bounds(&app, "bubble");
    assert!(bubble.width <= COLUMN * 0.8 && bubble.width > COLUMN * 0.7);
    assert!(near(bubble.x + bubble.width, column.x + column.width));

    let (_dir, app) = thread(&[(MessageRole::User, "hi")]).await;
    let bubble = bounds(&app, "bubble");
    let text = text_at(&app, "hi").unwrap();
    assert_eq!((text.x - bubble.x, text.y - bubble.y), (12.0, 12.0));
    assert!(near(bubble.height, LINE + 24.0), "{bubble:?}");
    assert!(near(bubble.x + bubble.width, column.x + column.width));
    let style = styles::bubble(&theme::DARK)(&iced::Theme::Dark);
    assert_eq!(style.border.radius, 16.into());
}

#[tokio::test]
async fn hu27_ca1_in_a_narrow_window_a_bubble_still_takes_80_percent_at_most() {
    let long = "a long message ".repeat(40);
    let window = Size::new(900.0, 700.0);
    let (_dir, app) = thread_in(window, &[(MessageRole::User, &long)]).await;
    let column = bounds(&app, "messages");
    assert!(column.width < COLUMN, "{column:?}");
    let bubble = bounds(&app, "bubble");
    assert!(bubble.width <= column.width * 0.8 + 0.5, "{bubble:?}");
    assert!(near(bubble.x + bubble.width, column.x + column.width));
}

#[tokio::test]
async fn hu27_ca1_replies_take_the_whole_column_without_a_bubble() {
    let reply = "a long reply ".repeat(60);
    let (_dir, app) = thread(&[(MessageRole::Assistant, &reply)]).await;
    let mut screen = screen(&app);
    assert!(screen.find(id("bubble")).is_err());
    drop(screen);
    assert_eq!(bounds(&app, "reply").width, COLUMN);
    let (_dir, app) = thread(&[(MessageRole::Assistant, "one line")]).await;
    assert!(near(bounds(&app, "reply").height, LINE));
}

#[tokio::test]
async fn hu27_ca2_a_code_block_names_its_language_or_says_code() {
    let (_dir, app) = thread(&[(MessageRole::Assistant, "```toml\na = 1\n```")]).await;
    assert!(text_at(&app, "toml").is_some());
    assert_eq!(text_at(&app, "Code"), None);
    let (_dir, app) = thread(&[(MessageRole::Assistant, "```\na = 1\n```")]).await;
    assert!(text_at(&app, "Code").is_some());

    for palette in [&theme::DARK, &theme::LIGHT] {
        let settings = talo_app::markdown_settings(palette);
        assert_eq!(settings.code_size, 13.into());
        assert_eq!(settings.style.code_block_font, font::Font::MONOSPACE);
        let style = styles::code_block(palette)(&iced::Theme::Dark);
        assert_eq!(style.border.radius, 8.into());
        assert_eq!(style.border.width, 1.0);
        assert!(style.border.color.a > 0.0);
    }
}

#[tokio::test]
async fn hu27_ca3_the_field_grows_from_2_lines_to_208_px() {
    let (_dir, mut app) = thread(&[]).await;
    assert_eq!(bounds(&app, "composer").width, COLUMN);
    assert_eq!(talo_app::PLACEHOLDER, "Ask anything…");
    assert!(near(bounds(&app, "composer-field").height, 2.0 * LINE));
    type_text(&mut app, "1\n2");
    assert!(near(bounds(&app, "composer-field").height, 2.0 * LINE));
    type_text(&mut app, "\n3\n4");
    assert!(near(bounds(&app, "composer-field").height, 4.0 * LINE));
    type_text(&mut app, &"\nmore".repeat(30));
    assert_eq!(bounds(&app, "composer-field").height, 208.0);
    let style = styles::composer_card(&theme::DARK, None)(&iced::Theme::Dark);
    assert_eq!(style.border.radius, 16.into());
}

#[tokio::test]
async fn hu27_ca4_the_send_circle_is_32_px_and_needs_text() {
    let (_dir, mut app) = thread(&[]).await;
    let action = bounds(&app, "composer-action");
    assert_eq!((action.width, action.height), (32.0, 32.0));
    let click = |app: &App| {
        let mut screen = screen(app);
        screen.click(id("composer-action")).unwrap();
        screen.into_messages().collect::<Vec<_>>()
    };
    for blank in ["", "  \n "] {
        type_text(&mut app, blank);
        assert_eq!(
            app.composer_action(),
            ComposerAction::Send { enabled: false }
        );
        assert!(click(&app).is_empty());
    }
    type_text(&mut app, "run the tests");
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: true }
    );
    assert!(matches!(click(&app)[..], [Message::Send]));
}

#[tokio::test]
async fn hu27_ca8_the_texts_of_a_run_and_of_the_terminal_are_in_english() {
    let (_dir, mut app) = thread(&[(MessageRole::Assistant, "")]).await;
    let id = app.selected().unwrap().to_owned();
    let task = |label: &str| AgentTask {
        id: label.into(),
        label: label.into(),
        state: "pending".into(),
    };
    let tasks = vec![task("a"), task("b")];
    let tasks = common::next_event(&app, AgentEvent::Tasks { tasks });
    update(&mut app, tasks).await;
    assert!(text_at(&app, "Tasks 0/2").is_some());
    let failed = Message::Cancelled {
        conversation_id: id,
        error: Some("gone".into()),
    };
    update(&mut app, failed).await;
    assert!(text_at(&app, "Could not stop: gone").is_some());
    assert_eq!(
        talo_app::TERMINAL_CLOSED,
        "The terminal ended. Press Cmd+J twice to open another."
    );
}

/// The app's own texts, from the sources: string literals outside comments.
#[test]
fn hu27_ca8_no_text_of_the_app_is_in_spanish_or_says_chat() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for name in ["talo-app/src", "talo-terminal/src"] {
        for entry in std::fs::read_dir(crates.join(name)).unwrap() {
            files.push(entry.unwrap().path());
        }
    }
    let spanish = [
        "no se ",
        "solo ",
        "ventana",
        "carpeta",
        "terminó",
        "tareas",
        "chat",
        "conversation",
    ];
    let mut found = Vec::new();
    for file in files
        .iter()
        .filter(|file| file.extension().is_some_and(|e| e == "rs"))
    {
        for line in std::fs::read_to_string(file).unwrap().lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for literal in line.split('"').skip(1).step_by(2) {
                let lower = literal.to_lowercase();
                // A text has spaces or starts with a capital; the rest are ids and keys.
                let is_text = literal.contains(' ') || literal.starts_with(char::is_uppercase);
                let accented = lower.contains(['á', 'é', 'í', 'ó', 'ú', 'ñ', '¿', '¡']);
                if accented || is_text && spanish.iter().any(|word| lower.contains(word)) {
                    found.push(format!("{}: {literal}", file.display()));
                }
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}
