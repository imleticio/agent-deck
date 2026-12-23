//! HU #15 S4 (CA4): how the chat shows its messages and the send button, through the app's
//! state and `App::update`, without a window.

mod common;

use std::sync::Arc;

use common::{boot, run};
use iced::widget::markdown;
use iced::widget::markdown::Item;
use iced::widget::text_editor::{Action, Edit};
use talo_app::{App, Body, ComposerAction, Message, MessageLayout, message_layout};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{Message as ChatMessage, MessageRole, MessageStatus};
use tempfile::tempdir;

fn type_text(app: &mut App) {
    let text = Edit::Paste(Arc::new("hola".to_owned()));
    let _ = app.update(Message::Edit(Action::Edit(text)));
}

async fn send(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

fn message(sequence: i64, role: MessageRole, content: &str, status: MessageStatus) -> ChatMessage {
    ChatMessage {
        id: format!("m{sequence}"),
        conversation_id: String::new(),
        sequence,
        role,
        content: content.into(),
        status,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

/// An app with one open conversation whose messages are `messages`.
async fn open_with(messages: Vec<ChatMessage>) -> (tempfile::TempDir, App) {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Charla".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    send(&mut app, Message::Open(chat.id.clone())).await;
    send(
        &mut app,
        Message::MessagesLoaded {
            conversation_id: chat.id,
            result: Ok(messages),
        },
    )
    .await;
    (dir, app)
}

const REPLY: &str =
    "Agregá un `Cargo.toml`:\n\n```toml\n[workspace]\nresolver = \"3\"\n```\n\nListo.";

#[tokio::test]
async fn s4_assistant_replies_are_parsed_as_markdown_with_code_blocks_and_mine_are_not() {
    let (_dir, app) = open_with(vec![
        message(
            1,
            MessageRole::User,
            "¿Cómo creo un `workspace`?",
            MessageStatus::Completed,
        ),
        message(2, MessageRole::Assistant, REPLY, MessageStatus::Completed),
    ])
    .await;
    let chat = app.chat().unwrap();

    assert!(chat.markdown(0).is_empty(), "my message is plain text");
    let items = chat.markdown(1);
    assert_eq!(items.len(), 3, "{items:?}");
    assert!(matches!(items[0], Item::Paragraph(_)));
    assert!(matches!(
        &items[1],
        Item::CodeBlock { language: Some(language), code, .. }
            if language == "toml" && code == "[workspace]\nresolver = \"3\"\n"
    ));
    assert!(matches!(items[2], Item::Paragraph(_)));
}

#[tokio::test]
async fn s4_a_streaming_reply_is_parsed_again_as_it_grows() {
    let (_dir, mut app) = open_with(vec![
        message(1, MessageRole::User, "hola", MessageStatus::Completed),
        message(2, MessageRole::Assistant, "", MessageStatus::Streaming),
    ])
    .await;
    assert!(app.chat().unwrap().markdown(1).is_empty());
    let id = app.chat().unwrap().conversation.id.clone();

    for delta in ["Mirá:\n\n```toml\n", "a = 1\n", "```\n"] {
        send(
            &mut app,
            Message::Agent {
                conversation_id: id.clone(),
                event: AgentEvent::Delta { text: delta.into() },
            },
        )
        .await;
    }
    // Short deltas wait for the flush tick (see the batching test below).
    send(&mut app, Message::FlushMarkdown).await;

    let items = app.chat().unwrap().markdown(1);
    assert!(matches!(items[0], Item::Paragraph(_)), "{items:?}");
    assert!(matches!(
        &items[1],
        Item::CodeBlock { language: Some(language), code, .. }
            if language == "toml" && code == "a = 1\n"
    ));
}

#[test]
fn s4_my_messages_are_bubbles_and_the_rest_are_prose() {
    assert_eq!(message_layout(MessageRole::User), MessageLayout::Bubble);
    assert_eq!(message_layout(MessageRole::Assistant), MessageLayout::Prose);
    assert_eq!(message_layout(MessageRole::System), MessageLayout::Prose);
    assert_eq!(message_layout(MessageRole::Tool), MessageLayout::Prose);
}

#[tokio::test]
async fn s4_the_send_button_is_enabled_only_when_a_message_can_be_sent() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Charla".into(), None)
        .await
        .unwrap();
    // Nothing open (no data): nothing to send.
    let (empty, _) = App::without_agent_check(None);
    assert_eq!(
        empty.composer_action(),
        ComposerAction::Send { enabled: false }
    );
    // Since HU #18 the app starts on a draft, whose first message can be sent.
    let mut app = boot(dir.path().to_path_buf()).await;
    assert!(app.draft().is_some());
    type_text(&mut app);
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: true }
    );

    send(&mut app, Message::Open(chat.id)).await;
    type_text(&mut app);
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: true }
    );

    send(
        &mut app,
        Message::AgentStatus(Some("Claude is not available: sin PATH".into())),
    )
    .await;
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: false }
    );
}

/// Sends `text` as one `Delta` of the open conversation's run.
async fn delta(app: &mut App, text: &str) {
    let id = app.chat().unwrap().conversation.id.clone();
    send(
        app,
        Message::Agent {
            conversation_id: id,
            event: AgentEvent::Delta { text: text.into() },
        },
    )
    .await;
}

#[tokio::test]
async fn s4_small_deltas_are_parsed_in_batches_and_the_last_render_equals_a_full_parse() {
    let (_dir, mut app) = open_with(vec![
        message(1, MessageRole::User, "hola", MessageStatus::Completed),
        message(2, MessageRole::Assistant, "", MessageStatus::Streaming),
    ])
    .await;
    assert!(!app.markdown_pending());

    // 400 one-byte deltas: parsed once, when 256 bytes were waiting, not 400 times.
    let mut rendered = Vec::new();
    for _ in 0..400 {
        delta(&mut app, "a").await;
        let len = app.chat().unwrap().markdown_len(1);
        if rendered.last() != Some(&len) {
            rendered.push(len);
        }
    }
    assert_eq!(rendered, vec![Some(0), Some(256)]);
    assert!(app.markdown_pending(), "the tail waits for the flush tick");

    // The tick (`App::subscription` while pending) parses the rest.
    send(&mut app, Message::FlushMarkdown).await;
    assert!(!app.markdown_pending());
    let content = app.chat().unwrap().messages[1].content.clone();
    assert_eq!(app.chat().unwrap().markdown_len(1), Some(400));
    let full: Vec<markdown::Item> = markdown::parse(&content).collect();
    assert_eq!(
        format!("{:?}", app.chat().unwrap().markdown(1)),
        format!("{full:?}")
    );

    // Completion reloads the saved messages, which are parsed in full.
    let id = app.chat().unwrap().conversation.id.clone();
    let done = format!("{content} **fin**");
    send(
        &mut app,
        Message::MessagesLoaded {
            conversation_id: id,
            result: Ok(vec![
                message(1, MessageRole::User, "hola", MessageStatus::Completed),
                message(2, MessageRole::Assistant, &done, MessageStatus::Completed),
            ]),
        },
    )
    .await;
    let full: Vec<markdown::Item> = markdown::parse(&done).collect();
    assert_eq!(
        format!("{:?}", app.chat().unwrap().markdown(1)),
        format!("{full:?}")
    );
    assert!(!app.markdown_pending());
}

#[tokio::test]
async fn s4_a_message_without_parsed_markdown_is_drawn_as_plain_text_not_blank() {
    let (_dir, app) = open_with(vec![
        message(1, MessageRole::User, "hola", MessageStatus::Completed),
        message(2, MessageRole::Assistant, REPLY, MessageStatus::Completed),
    ])
    .await;
    let mut chat = app.chat().unwrap().clone();
    assert!(matches!(chat.body(0), Body::Bubble("hola")));
    assert!(matches!(chat.body(1), Body::Markdown(items) if items.len() == 3));

    // A message the markdown cache does not know (the two lists disagree).
    chat.messages.push(message(
        3,
        MessageRole::Assistant,
        "**sin parsear**",
        MessageStatus::Completed,
    ));
    assert!(matches!(chat.body(2), Body::Plain("**sin parsear**")));
}
