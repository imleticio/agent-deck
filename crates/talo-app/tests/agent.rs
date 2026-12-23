//! S3/S7: sending a message and stopping a run, against a fake OpenCode server.
//!
//! `AGENT_DECK_OPENCODE_ENDPOINT` is process-wide and read by `Core::initialize`, so every test that
//! talks to OpenCode lives in this binary and shares one fake server, started once (see
//! [`fake`]) before any test creates a `Core`. The unavailable case needs a different endpoint
//! and `PATH`, so it has its own binary (`tests/opencode_unavailable.rs`).

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use axum::Router;
use axum::response::sse::{Event, Sse};
use axum::routing::{get, post};
use common::{boot_with_agent_check, run};
use iced::Task;
use iced::futures::stream::{self, BoxStream};
use iced::futures::{StreamExt, future};
use iced::keyboard::{Key, Modifiers, key};
use iced::widget::text_editor::{self, Binding, Edit, KeyPress, Status};
use iced_runtime::Action;
use serde_json::json;
use talo_app::{App, Message, composer_binding, shortcut, status_label};
use talo_core::Core;
use talo_core::models::{MessageRole, MessageStatus};
use tempfile::tempdir;
use tokio::sync::broadcast;

struct Fake {
    /// The body of every prompt received, from every test of this binary.
    prompts: Arc<Mutex<Vec<String>>>,
    aborted: Arc<Mutex<Vec<String>>>,
}

/// Fake OpenCode on its own thread and runtime, so it outlives each test's runtime. Each
/// `POST /session` gets a new id. A prompt streams `Hola` and ` mundo` and goes idle, except a
/// prompt containing `lento`, which streams `Pensando` and never finishes (until aborted).
fn fake() -> &'static Fake {
    static FAKE: OnceLock<Fake> = OnceLock::new();
    FAKE.get_or_init(|| {
        let aborted = Arc::new(Mutex::new(Vec::new()));
        let recorded = aborted.clone();
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let recorded_prompts = prompts.clone();
        let (url_sender, url) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                url_sender
                    .send(format!("http://{}", listener.local_addr().unwrap()))
                    .unwrap();
                axum::serve(listener, router(recorded, recorded_prompts))
                    .await
                    .unwrap();
            });
        });
        let url = url.recv().unwrap();
        // SAFETY: set once, inside the OnceLock, before any test of this binary creates a Core
        // (every test calls `fake()` first); nothing else in this process reads it meanwhile.
        // The terminal test below starts a shell: /bin/sh with an empty HOME, so no user rc or
        // terminal config is read.
        unsafe {
            std::env::set_var("AGENT_DECK_AGENT", "opencode");
        std::env::set_var("AGENT_DECK_OPENCODE_ENDPOINT", &url);
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("HOME", "/var/empty");
        }
        Fake { prompts, aborted }
    })
}

fn router(aborted: Arc<Mutex<Vec<String>>>, prompts: Arc<Mutex<Vec<String>>>) -> Router {
    let (events, _) = broadcast::channel::<String>(64);
    let prompt_events = events.clone();
    let sessions = Arc::new(AtomicUsize::new(0));
    Router::new()
        .route(
            "/global/health",
            get(|| async { axum::Json(json!({"healthy": true, "version": "test"})) }),
        )
        .route(
            "/session",
            post(move || {
                let id = sessions.fetch_add(1, Ordering::SeqCst) + 1;
                async move { axum::Json(json!({"id": format!("ses_{id}")})) }
            }),
        )
        .route(
            "/session/{id}",
            get(|axum::extract::Path(id): axum::extract::Path<String>| async move {
                axum::Json(json!({"id": id}))
            }),
        )
        .route(
            "/session/{id}/prompt_async",
            post(
                move |axum::extract::Path(id): axum::extract::Path<String>, body: String| async move {
                    let turn = {
                        let mut prompts = prompts.lock().unwrap();
                        prompts.push(body.clone());
                        prompts.len()
                    };
                    let message = format!("msg_{turn}");
                    let info = json!({"id": message, "sessionID": id, "role": "assistant"});
                    let delta = |text: &str| json!({"type":"message.part.delta","properties":{"sessionID": id,"messageID": message,"partID":"part_1","field":"text","delta": text}});
                    let mut sent = vec![json!({"type":"message.updated","properties":{"info": info}})];
                    if body.contains("falla") {
                        return axum::http::StatusCode::INTERNAL_SERVER_ERROR;
                    }
                    if body.contains("lento") {
                        sent.push(delta("Pensando"));
                    } else {
                        sent.push(delta("Hola"));
                        sent.push(delta(" mundo"));
                        sent.push(json!({"type":"session.idle","properties":{"sessionID": id}}));
                    }
                    for event in sent {
                        let _ = prompt_events.send(event.to_string());
                    }
                    axum::http::StatusCode::NO_CONTENT
                },
            ),
        )
        .route(
            "/session/{id}/abort",
            post(move |axum::extract::Path(id): axum::extract::Path<String>| async move {
                aborted.lock().unwrap().push(id);
                axum::Json(json!(true))
            }),
        )
        .route(
            "/event",
            get(move || {
                let mut receiver = events.subscribe();
                async move {
                    Sse::new(async_stream::stream! {
                        yield Ok::<_, std::convert::Infallible>(Event::default().data(json!({"type":"server.connected","properties":{}}).to_string()));
                        while let Ok(event) = receiver.recv().await {
                            yield Ok(Event::default().data(event));
                        }
                    })
                }
            }),
        )
}

fn outputs(task: Task<Message>) -> BoxStream<'static, Message> {
    match iced_runtime::task::into_stream(task) {
        Some(actions) => actions
            .filter_map(|action| {
                future::ready(match action {
                    Action::Output(message) => Some(message),
                    _ => None,
                })
            })
            .boxed(),
        None => stream::empty().boxed(),
    }
}

fn type_text(app: &mut App, value: &str) {
    let _ = app.update(Message::Edit(text_editor::Action::Edit(Edit::Paste(
        Arc::new(value.to_owned()),
    ))));
}

fn shown(app: &App) -> Vec<(MessageRole, String, MessageStatus)> {
    app.chat()
        .unwrap()
        .messages
        .iter()
        .map(|message| (message.role, message.content.clone(), message.status))
        .collect()
}

fn roles_and_text(app: &App) -> Vec<(talo_app::MessageLayout, String)> {
    shown(app)
        .into_iter()
        .map(|(role, content, _)| (talo_app::message_layout(role), content))
        .collect()
}

async fn open(app: &mut App, id: &str) {
    let task = app.update(Message::Open(id.to_owned()));
    run(app, task).await;
}

#[tokio::test]
async fn s3_sending_shows_my_message_at_once_streams_the_reply_and_keeps_both_saved() {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Charla".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    assert_eq!(app.agent_error(), None);
    open(&mut app, &chat.id).await;
    assert!(app.can_send());

    type_text(&mut app, "hola");
    assert_eq!(app.composer_text(), "hola");
    let mut sending = outputs(app.update(Message::Send));

    // My message is shown before anything comes back, and the reply starts empty.
    assert_eq!(
        roles_and_text(&app),
        vec![
            (talo_app::MessageLayout::Bubble, "hola".into()),
            (talo_app::MessageLayout::Prose, String::new())
        ]
    );
    assert_eq!(app.composer_text(), "");
    assert!(app.is_running());
    assert!(!app.can_send());

    // The reply grows with each Delta.
    let mut replies = Vec::new();
    let mut follow_up = Vec::new();
    while let Some(message) = sending.next().await {
        follow_up.push(app.update(message));
        let reply = shown(&app).last().unwrap().1.clone();
        if replies.last() != Some(&reply) {
            replies.push(reply);
        }
    }
    assert_eq!(replies, vec!["", "Hola", "Hola mundo"]);
    for task in follow_up {
        run(&mut app, task).await;
    }

    assert!(!app.is_running());
    assert!(app.can_send());
    assert_eq!(app.chat().unwrap().error, None);
    let expected = vec![
        (
            MessageRole::User,
            "hola".to_owned(),
            MessageStatus::Completed,
        ),
        (
            MessageRole::Assistant,
            "Hola mundo".to_owned(),
            MessageStatus::Completed,
        ),
    ];
    let as_tuple = |messages: Vec<talo_core::models::Message>| {
        messages
            .into_iter()
            .map(|message| (message.role, message.content, message.status))
            .collect::<Vec<_>>()
    };
    let saved = core.list_messages(chat.id.clone()).await.unwrap();
    assert_eq!(format!("{:?}", as_tuple(saved)), format!("{expected:?}"));
    assert_eq!(format!("{:?}", shown(&app)), format!("{expected:?}"));

    // A fresh app shows the same conversation.
    let mut reopened = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut reopened, &chat.id).await;
    assert_eq!(format!("{:?}", shown(&reopened)), format!("{expected:?}"));
}

#[tokio::test]
async fn s3_stop_cancels_the_run_and_leaves_the_reply_interrupted() {
    let fake = fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Lenta".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;

    type_text(&mut app, "algo lento");
    let mut sending = outputs(app.update(Message::Send));
    let mut follow_up = Vec::new();
    while shown(&app).last().unwrap().1 != "Pensando" {
        let message = sending
            .next()
            .await
            .expect("the run streams before finishing");
        follow_up.push(app.update(message));
    }
    assert!(app.is_running());

    let cancel = app.update(Message::Stop);
    run(&mut app, cancel).await;
    while let Some(message) = sending.next().await {
        follow_up.push(app.update(message));
    }
    for task in follow_up {
        run(&mut app, task).await;
    }

    let session = core.agents().get_session(chat.id.clone()).await.unwrap();
    // Other tests of this binary abort their own sessions on the same server.
    assert!(fake.aborted.lock().unwrap().contains(&session.external_id));
    assert!(!app.is_running());
    assert!(app.can_send());
    assert_eq!(app.chat().unwrap().error, None);
    let reply = app.chat().unwrap().messages.last().unwrap().clone();
    assert_eq!(reply.content, "Pensando");
    assert_eq!(status_label(reply.status), Some("Interrupted"));
    let saved = core.list_messages(chat.id.clone()).await.unwrap();
    assert_eq!(saved.last().unwrap().status, MessageStatus::Interrupted);
}

#[tokio::test]
async fn s3_stop_does_nothing_when_no_run_is_active() {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Quieta".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;

    let stop = app.update(Message::Stop);
    run(&mut app, stop).await;

    assert!(!app.is_running());
    assert_eq!(app.chat().unwrap().error, None);
}

#[tokio::test]
async fn s3_an_empty_message_is_not_sent() {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Vacía".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;

    type_text(&mut app, "  \n ");
    let send = app.update(Message::Send);
    run(&mut app, send).await;

    assert!(shown(&app).is_empty());
    assert!(!app.is_running());
    assert!(
        core.list_messages(chat.id.clone())
            .await
            .unwrap()
            .is_empty()
    );
}

fn press(named: key::Named, modifiers: Modifiers) -> KeyPress {
    KeyPress {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: key::Physical::Code(match named {
            key::Named::Enter => key::Code::Enter,
            _ => key::Code::Escape,
        }),
        modifiers,
        text: None,
        status: Status::Focused { is_hovered: false },
    }
}

#[test]
fn s3_enter_sends_shift_enter_adds_a_line_and_escape_is_its_own_message() {
    assert!(matches!(
        composer_binding(press(key::Named::Enter, Modifiers::empty())),
        Some(Binding::Custom(Message::Send))
    ));
    assert!(matches!(
        composer_binding(press(key::Named::Enter, Modifiers::SHIFT)),
        Some(Binding::Enter)
    ));
    assert!(matches!(
        composer_binding(press(key::Named::Escape, Modifiers::empty())),
        Some(Binding::Custom(Message::Escape))
    ));
}

/// Starts a \`lento\` run and drives it until the reply shows \`Pensando\`.
async fn start_slow_run(
    app: &mut App,
    text: &str,
) -> (BoxStream<'static, Message>, Vec<Task<Message>>) {
    type_text(app, text);
    let mut sending = outputs(app.update(Message::Send));
    let mut follow_up = Vec::new();
    while shown(app).last().unwrap().1 != "Pensando" {
        let message = sending
            .next()
            .await
            .expect("the run streams before finishing");
        follow_up.push(app.update(message));
    }
    (sending, follow_up)
}

#[tokio::test]
async fn hu27_ca5_ca6_esc_stops_the_reply_only_with_an_empty_field() {
    let fake = fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Esc".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;
    let (mut sending, mut follow_up) = start_slow_run(&mut app, "otro lento").await;
    assert!(app.is_running());

    // The field stays enabled (an iced text_editor without on_action ignores every key, Esc
    // included), so I can type the next message; Enter does not send it while running.
    assert!(app.composer_enabled());
    type_text(&mut app, "siguiente");
    let before = shown(&app).len();
    let send = app.update(Message::Send);
    assert!(iced_runtime::task::into_stream(send).is_none());
    assert_eq!(shown(&app).len(), before);
    assert_eq!(app.composer_text(), "siguiente");

    // Esc is the same in the focused field and anywhere in the window.
    let esc = KeyPress {
        key: Key::Named(key::Named::Escape),
        modified_key: Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        modifiers: Modifiers::empty(),
        text: None,
        status: Status::Focused { is_hovered: false },
    };
    let Some(Binding::Custom(in_field)) = composer_binding(esc) else {
        panic!("Esc in the field is a message");
    };
    assert!(matches!(in_field, Message::Escape));
    let window_esc = iced::keyboard::Event::KeyPressed {
        key: Key::Named(key::Named::Escape),
        modified_key: Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: iced::keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    };
    assert!(matches!(shortcut(window_esc), Some(Message::Escape)));

    // CA5: with text in the field the reply goes on and the text stays.
    let nothing = app.update(in_field);
    assert!(iced_runtime::task::into_stream(nothing).is_none());
    assert!(app.is_running());
    assert_eq!(app.composer_text(), "siguiente");

    // CA6: a field with only spaces is empty, so Esc stops the reply.
    let _ = app.update(Message::Edit(text_editor::Action::SelectAll));
    type_text(&mut app, "  \n ");
    let cancel = app.update(Message::Escape);
    run(&mut app, cancel).await;
    while let Some(message) = sending.next().await {
        follow_up.push(app.update(message));
    }
    for task in follow_up {
        run(&mut app, task).await;
    }

    let session = core.agents().get_session(chat.id.clone()).await.unwrap();
    assert!(fake.aborted.lock().unwrap().contains(&session.external_id));
    assert!(!app.is_running());
    let reply = app.chat().unwrap().messages.last().unwrap();
    assert_eq!(reply.content, "Pensando");
    assert_eq!(status_label(reply.status), Some("Interrupted"));
}

#[tokio::test]
async fn s3_a_failed_send_gives_the_text_back_and_shows_the_error() {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Falla".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;

    type_text(&mut app, "esto falla");
    let send = app.update(Message::Send);
    assert_eq!(app.composer_text(), "");
    run(&mut app, send).await;

    assert!(!app.is_running());
    assert_eq!(app.composer_text(), "esto falla");
    let error = app
        .chat()
        .unwrap()
        .error
        .clone()
        .expect("the error is shown");
    assert!(
        error.starts_with("Could not send the message: "),
        "error: {error}"
    );
}

#[tokio::test]
async fn s3_esc_in_a_focused_terminal_goes_to_the_shell_not_to_stop() {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Terminal".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;
    let (mut sending, mut follow_up) = start_slow_run(&mut app, "lento con terminal").await;

    // The terminal's wake-ups are not needed here.
    let _terminal = app.update(Message::ToggleTerminal);
    let session = app.terminal(&chat.id).unwrap().id();
    assert!(app.terminal(&chat.id).unwrap().is_focused());
    let stop = app.update(Message::Escape);
    assert!(iced_runtime::task::into_stream(stop).is_none());
    assert!(app.is_running());

    // A click outside the terminal blurs it (talo-terminal); then Stop (the button) cancels.
    let _ = app.update(Message::Terminal(talo_terminal::Event {
        id: session,
        kind: talo_terminal::EventKind::Blur,
    }));
    let cancel = app.update(Message::Escape);
    run(&mut app, cancel).await;
    while let Some(message) = sending.next().await {
        follow_up.push(app.update(message));
    }
    for task in follow_up {
        run(&mut app, task).await;
    }
    assert!(!app.is_running());
}

#[tokio::test]
async fn s4_the_send_button_turns_into_stop_while_the_reply_runs() {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Botón".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;
    type_text(&mut app, "algo lento");
    assert_eq!(
        app.composer_action(),
        talo_app::ComposerAction::Send { enabled: true }
    );
    let mut sending = outputs(app.update(Message::Send));
    let mut follow_up = Vec::new();
    while shown(&app).last().unwrap().1 != "Pensando" {
        let message = sending
            .next()
            .await
            .expect("the run streams before finishing");
        follow_up.push(app.update(message));
    }
    assert_eq!(app.composer_action(), talo_app::ComposerAction::Stop);

    // HU #27 CA4: the red circle takes its place, and it stops the reply with text written too.
    type_text(&mut app, "luego corre los tests");
    let mut screen = iced_test::simulator(app.view());
    let action = || iced_test::selector::id("composer-action");
    let circle = screen.find(action()).unwrap().bounds();
    assert_eq!((circle.width, circle.height), (32.0, 32.0));
    screen.click(action()).unwrap();
    let mut clicked: Vec<Message> = screen.into_messages().collect();
    assert!(matches!(clicked[..], [Message::Stop]));
    let cancel = app.update(clicked.remove(0));
    run(&mut app, cancel).await;
    while let Some(message) = sending.next().await {
        follow_up.push(app.update(message));
    }
    for task in follow_up {
        run(&mut app, task).await;
    }
    assert_eq!(
        app.composer_action(),
        talo_app::ComposerAction::Send { enabled: true }
    );
    assert_eq!(app.composer_text(), "luego corre los tests");
}

/// A git repo on branch `main` with one commit.
fn git_repo() -> tempfile::TempDir {
    let repo = tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(repo.path())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "inicio"]);
    repo
}

/// Sends the draft's text and drives the run to its end, collecting the reply as it grows.
async fn send_draft(app: &mut App) -> Vec<String> {
    let mut creating = outputs(app.update(Message::Send));
    // Nothing is sent twice while the conversation is created.
    assert_eq!(app.composer_text(), "");
    assert!(!app.can_send());
    let created = creating.next().await.expect("the conversation is created");
    assert!(matches!(created, Message::ConversationCreated(Ok(_))));
    assert!(creating.next().await.is_none());
    let mut sending = outputs(app.update(created));
    let mut replies = Vec::new();
    let mut follow_up = Vec::new();
    while let Some(message) = sending.next().await {
        follow_up.push(app.update(message));
        if let Some(reply) = app.chat().and_then(|chat| chat.messages.last())
            && replies.last() != Some(&reply.content)
        {
            replies.push(reply.content.clone());
        }
    }
    for task in follow_up {
        run(app, task).await;
    }
    replies
}

#[tokio::test]
async fn ca4_ca5_the_first_send_of_a_draft_creates_the_conversation_and_streams_the_reply() {
    fake();
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let api = core.create_project("api".into(), None).await.unwrap();
    core.create_conversation(Some(api.id.clone()), "Vieja".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    let new_chat = app.update(Message::NewConversation);
    run(&mut app, new_chat).await;
    let select = app.update(Message::SelectProject(Some(api.id.clone())));
    run(&mut app, select).await;
    let picked = app.update(Message::FolderPicked(Some(repo.path().to_path_buf())));
    run(&mut app, picked).await;
    type_text(&mut app, "  Armá un README\ncon ejemplos");

    let replies = send_draft(&mut app).await;

    assert_eq!(replies, vec!["", "Hola", "Hola mundo"]);
    assert!(app.draft().is_none());
    assert_eq!(app.notice(), None);
    let chat = app.chat().expect("the new conversation is open").clone();
    assert_eq!(chat.error, None);
    assert_eq!(chat.conversation.title, "Armá un README");
    assert_eq!(
        chat.conversation.project_id.as_deref(),
        Some(api.id.as_str())
    );
    assert_eq!(chat.conversation.branch.as_deref(), Some("main"));
    let root = chat.conversation.repository_path.clone().unwrap();
    assert_eq!(
        std::path::Path::new(&root).canonicalize().unwrap(),
        repo.path().canonicalize().unwrap()
    );
    // Open, highlighted and first in `Threads`.
    assert_eq!(app.selected(), Some(chat.conversation.id.as_str()));
    let recent: Vec<&str> = app
        .sidebar()
        .recent_chats()
        .iter()
        .map(|conversation| conversation.title.as_str())
        .collect();
    assert_eq!(recent, vec!["Armá un README", "Vieja"]);
    let saved: Vec<(MessageRole, String)> = core
        .list_messages(chat.conversation.id.clone())
        .await
        .unwrap()
        .into_iter()
        .map(|message| (message.role, message.content))
        .collect();
    assert_eq!(
        format!("{saved:?}"),
        format!(
            "{:?}",
            vec![
                (MessageRole::User, "Armá un README\ncon ejemplos".to_owned()),
                (MessageRole::Assistant, "Hola mundo".to_owned()),
            ]
        )
    );
    assert_eq!(roles_and_text(&app).len(), 2);
}

#[tokio::test]
async fn ca4_without_a_project_or_repo_a_long_line_is_cut_to_72_characters() {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    assert!(app.draft().is_some(), "the app starts on a draft");
    let text = "b".repeat(100);
    type_text(&mut app, &text);

    let replies = send_draft(&mut app).await;

    assert_eq!(replies.last().map(String::as_str), Some("Hola mundo"));
    let conversation = app.chat().unwrap().conversation.clone();
    assert_eq!(conversation.title, "b".repeat(72));
    assert_eq!(conversation.project_id, None);
    assert_eq!(conversation.repository_path, None);
    assert_eq!(conversation.branch, None);
    let saved = core.list_conversations(None).await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(app.sidebar().unassigned.len(), 1);
    assert_eq!(app.selected(), Some(conversation.id.as_str()));
}

/// HU #22: the prompts received that contain `text`.
fn prompts_with(fake: &Fake, text: &str) -> Vec<String> {
    let prompts = fake.prompts.lock().unwrap();
    prompts
        .iter()
        .filter(|prompt| prompt.contains(text))
        .cloned()
        .collect()
}

fn root(repo: &tempfile::TempDir) -> String {
    let root = repo.path().canonicalize().unwrap();
    root.to_str().unwrap().to_owned()
}

#[tokio::test]
async fn hu22_ca1_every_message_carries_its_own_conversation_repository() {
    let fake = fake();
    let dir = tempdir().unwrap();
    let (api, web) = (git_repo(), git_repo());
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut ids = Vec::new();
    for repo in [Some(&api), Some(&web), None] {
        let path = repo.map(|repo| repo.path().display().to_string());
        let chat = core.create_conversation(None, "Repo".into(), path).await;
        ids.push(chat.unwrap().id);
    }
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;

    for (id, value) in ids.iter().zip(["ca1-api", "ca1-web", "ca1-ninguno"]) {
        open(&mut app, id).await;
        type_text(&mut app, value);
        let send = app.update(Message::Send);
        run(&mut app, send).await;
        assert_eq!(app.chat().unwrap().error, None);
    }

    let sent = |text| {
        let prompts = prompts_with(fake, text);
        assert_eq!(prompts.len(), 1, "{text}");
        prompts[0].clone()
    };
    let (to_api, to_web, to_none) = (sent("ca1-api"), sent("ca1-web"), sent("ca1-ninguno"));
    assert!(
        to_api.contains(&root(&api)) && !to_api.contains(&root(&web)),
        "{to_api}"
    );
    assert!(
        to_web.contains(&root(&web)) && !to_web.contains(&root(&api)),
        "{to_web}"
    );
    assert!(!to_none.contains("project directory"), "{to_none}");
}

#[tokio::test]
async fn hu22_ca1_the_first_message_of_a_draft_carries_its_repository() {
    let fake = fake();
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    let picked = app.update(Message::FolderPicked(Some(repo.path().to_path_buf())));
    run(&mut app, picked).await;
    type_text(&mut app, "ca1-borrador");

    send_draft(&mut app).await;

    let prompts = prompts_with(fake, "ca1-borrador");
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains(&root(&repo)), "{}", prompts[0]);
    // Sending empties the draft.
    let new_chat = app.update(Message::NewConversation);
    run(&mut app, new_chat).await;
    assert_eq!(app.composer_text().trim(), "");
}

#[tokio::test]
async fn hu22_ca2_a_missing_folder_saves_and_sends_nothing_and_gives_the_text_back() {
    let fake = fake();
    let dir = tempdir().unwrap();
    let repo = git_repo();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let path = repo.path().display().to_string();
    let chat = core
        .create_conversation(None, "Borrada".into(), Some(path))
        .await
        .unwrap();
    let shown_path = chat.repository_path.clone().unwrap();
    drop(repo);
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;
    open(&mut app, &chat.id).await;
    type_text(&mut app, "ca2-sin-carpeta");

    let send = app.update(Message::Send);
    run(&mut app, send).await;

    assert_eq!(
        app.chat().unwrap().error.as_deref(),
        Some(
            format!(
                "Could not send the message: the project folder is not available: {shown_path}"
            )
            .as_str()
        )
    );
    assert_eq!(app.composer_text(), "ca2-sin-carpeta");
    assert!(app.chat().unwrap().messages.is_empty());
    assert!(core.list_messages(chat.id).await.unwrap().is_empty());
    assert!(prompts_with(fake, "ca2-sin-carpeta").is_empty());
}

#[tokio::test]
async fn hu22_ca5_a_failed_send_gives_the_text_back_to_its_own_chat() {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut ids = Vec::new();
    for title in ["A", "B"] {
        let chat = core.create_conversation(None, title.into(), None).await;
        ids.push(chat.unwrap().id);
    }
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;

    // B is open, with nothing typed, when A's send fails.
    open(&mut app, &ids[0]).await;
    type_text(&mut app, "esto falla en A");
    let send = app.update(Message::Send);
    open(&mut app, &ids[1]).await;
    run(&mut app, send).await;
    assert_eq!(app.composer_text().trim(), "");
    open(&mut app, &ids[0]).await;
    assert_eq!(app.composer_text().trim(), "esto falla en A");

    // Something typed in A meanwhile is not overwritten.
    let send = app.update(Message::Send);
    type_text(&mut app, "otra cosa");
    open(&mut app, &ids[1]).await;
    run(&mut app, send).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(app.composer_text().trim(), "otra cosa");
}

#[tokio::test]
async fn hu22_ca6_a_message_is_not_sent_while_the_history_loads() {
    let fake = fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Carga".into(), None)
        .await
        .unwrap();
    let mut app = boot_with_agent_check(dir.path().to_path_buf()).await;

    // Opened twice: both loads must end.
    let first = app.update(Message::Open(chat.id.clone()));
    let second = app.update(Message::Open(chat.id.clone()));
    type_text(&mut app, "ca6-temprano");
    for load in [first, second] {
        assert!(!app.can_send());
        assert!(app.composer_enabled(), "typing is still possible");
        let send = app.update(Message::Send);
        assert!(iced_runtime::task::into_stream(send).is_none());
        assert_eq!(app.composer_text(), "ca6-temprano");
        run(&mut app, load).await;
    }

    assert!(app.can_send());
    let send = app.update(Message::Send);
    run(&mut app, send).await;
    assert_eq!(prompts_with(fake, "ca6-temprano").len(), 1);
    assert_eq!(roles_and_text(&app).len(), 2);
}
