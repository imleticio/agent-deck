//! HU #15 S4 (CA4): how the chat shows its messages and the send button, through the app's
//! state and `App::update`, without a window.

mod common;

use common::{boot, run};
use iced::widget::markdown::Item;
use talo_app::{App, ComposerAction, Message, MessageLayout, message_layout};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{Message as ChatMessage, MessageRole, MessageStatus};
use tempfile::tempdir;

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
async fn s4_a_streaming_reply_is_parsed_again_on_every_delta() {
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
    let mut app = boot(dir.path().to_path_buf()).await;
    // No conversation open.
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: false }
    );

    send(&mut app, Message::Open(chat.id)).await;
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: true }
    );

    send(
        &mut app,
        Message::AgentStatus(Some("OpenCode no está disponible: sin PATH".into())),
    )
    .await;
    assert_eq!(
        app.composer_action(),
        ComposerAction::Send { enabled: false }
    );
}
