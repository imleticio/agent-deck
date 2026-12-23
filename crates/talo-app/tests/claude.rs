//! HU #25: chats with Claude Code in the app, against talo-core's fake `claude`, first on `PATH`.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use common::{boot_with_agent_check, run};
use iced::Task;
use iced::futures::stream::{self, BoxStream};
use iced::futures::{StreamExt, future};
use iced::widget::text_editor::{Action, Edit};
use iced_runtime::Action as RuntimeAction;
use talo_app::{App, Approval, Message, status_label};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use tempfile::{TempDir, tempdir};

/// Puts the fake `claude` first on `PATH`, once for this binary.
fn fake() -> &'static Path {
    static FAKE: OnceLock<TempDir> = OnceLock::new();
    FAKE.get_or_init(|| {
        let bin = tempdir().unwrap();
        let fake = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../talo-core/tests/fixtures/fake-claude.sh");
        let program = bin.path().join("claude");
        std::fs::copy(fake, &program).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap();
        // SAFETY: set once, inside the OnceLock, before any test of this binary creates a Core.
        unsafe { std::env::set_var("PATH", format!("{}:{path}", bin.path().display())) };
        bin
    })
    .path()
}

async fn chats(titles: &[&str]) -> (TempDir, Core, App, Vec<String>) {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut ids = Vec::new();
    for title in titles {
        let chat = core.create_conversation(None, (*title).into(), None).await;
        ids.push(chat.unwrap().id);
    }
    let app = boot_with_agent_check(dir.path().to_path_buf()).await;
    (dir, core, app, ids)
}

fn outputs(task: Task<Message>) -> BoxStream<'static, Message> {
    match iced_runtime::task::into_stream(task) {
        Some(actions) => actions
            .filter_map(|action| {
                future::ready(match action {
                    RuntimeAction::Output(message) => Some(message),
                    _ => None,
                })
            })
            .boxed(),
        None => stream::empty().boxed(),
    }
}

async fn send(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

/// Types `text` and sends it; the run is left to drive.
fn start(app: &mut App, text: &str) -> BoxStream<'static, Message> {
    let _ = app.update(Message::Edit(Action::Edit(Edit::Paste(Arc::new(
        text.to_owned(),
    )))));
    outputs(app.update(Message::Send))
}

/// Drives a run until its conversation waits for an approval.
async fn until_asked(app: &mut App, id: &str, sending: &mut BoxStream<'static, Message>) {
    while app.approvals(id).is_empty() {
        let message = sending.next().await.expect("the agent asks before ending");
        let _ = app.update(message);
    }
}

async fn finish(app: &mut App, mut sending: BoxStream<'static, Message>) {
    while let Some(message) = sending.next().await {
        send(app, message).await;
    }
}

fn answer(id: &str, approval: &Approval, allow: bool) -> Message {
    Message::Respond {
        conversation_id: id.to_owned(),
        request_id: approval.id.clone(),
        allow,
    }
}

fn reply(app: &App) -> String {
    app.chat().unwrap().messages.last().unwrap().content.clone()
}

#[tokio::test]
async fn ca1_a_new_chat_talks_to_claude() {
    let (_dir, _core, mut app, _) = chats(&[]).await;
    assert_eq!(app.agent_error(), None);
    assert_eq!(app.agent_label(), "Claude · ready");

    let creating = start(&mut app, "hola");
    finish(&mut app, creating).await;

    assert_eq!(app.chat().unwrap().error, None);
    assert_eq!(reply(&app), "Hola mundo");
}

#[tokio::test]
async fn ca5_the_exact_command_waits_for_my_answer() {
    for (allow, outcome, line) in [
        (true, "permitido", "Ran touch a.txt && echo ok"),
        (false, "negado", "Declined · touch a.txt && echo ok"),
    ] {
        let (_dir, _core, mut app, ids) = chats(&["A"]).await;
        let id = &ids[0];
        send(&mut app, Message::Open(id.clone())).await;
        let mut sending = start(&mut app, "pide permiso");
        until_asked(&mut app, id, &mut sending).await;

        let approvals = app.approvals(id).to_vec();
        assert_eq!(approvals.len(), 1);
        assert_eq!(approvals[0].title, "Run this command?");
        assert_eq!(approvals[0].detail, "touch a.txt && echo ok");
        assert_eq!(app.activity(), ["Running touch a.txt && echo ok"]);
        assert!(app.is_running());

        send(&mut app, answer(id, &approvals[0], allow)).await;
        assert!(app.approvals(id).is_empty());
        finish(&mut app, sending).await;

        assert_eq!(app.chat().unwrap().error, None);
        assert_eq!(reply(&app), format!("Voy a probar.\n\n{outcome}"));
        // One line per tool, updated when it ends.
        assert_eq!(app.activity(), [line]);
        // A second click finds nothing to answer and breaks nothing.
        assert!(
            iced_runtime::task::into_stream(app.update(answer(id, &approvals[0], true))).is_none()
        );
    }
}

#[tokio::test]
async fn ca6_an_approval_that_arrives_with_another_chat_open_is_kept() {
    let (_dir, _core, mut app, ids) = chats(&["A", "B"]).await;
    send(&mut app, Message::Open(ids[0].clone())).await;
    let mut sending = start(&mut app, "pide permiso");
    send(&mut app, Message::Open(ids[1].clone())).await;

    until_asked(&mut app, &ids[0], &mut sending).await;

    assert!(app.approvals(&ids[1]).is_empty());
    send(&mut app, Message::Open(ids[0].clone())).await;
    let approval = app.approvals(&ids[0])[0].clone();
    send(&mut app, answer(&ids[0], &approval, true)).await;
    finish(&mut app, sending).await;
    assert_eq!(reply(&app), "Voy a probar.\n\npermitido");
}

#[tokio::test]
async fn ca8_stopping_drops_the_approval_and_the_chat_goes_on() {
    let (_dir, _core, mut app, ids) = chats(&["A"]).await;
    send(&mut app, Message::Open(ids[0].clone())).await;
    let mut sending = start(&mut app, "pide permiso");
    until_asked(&mut app, &ids[0], &mut sending).await;

    let stop = app.update(Message::Stop);
    run(&mut app, stop).await;
    finish(&mut app, sending).await;

    assert!(app.approvals(&ids[0]).is_empty());
    assert!(!app.is_running());
    let last = app.chat().unwrap().messages.last().unwrap().clone();
    assert_eq!(last.content, "Voy a probar.");
    assert_eq!(status_label(last.status), Some("Interrupted"));
    let again = start(&mut app, "hola");
    finish(&mut app, again).await;
    assert_eq!(reply(&app), "Hola mundo");
}

#[tokio::test]
async fn ca9_a_crash_shows_its_error_and_gives_the_text_back() {
    let (_dir, _core, mut app, ids) = chats(&["A"]).await;
    send(&mut app, Message::Open(ids[0].clone())).await;
    let sending = start(&mut app, "muere");
    finish(&mut app, sending).await;

    let error = app.chat().unwrap().error.clone().unwrap();
    assert!(error.contains("se rompió algo"), "{error}");
    assert_eq!(app.composer_text(), "muere");
}

#[tokio::test]
async fn ca9_an_answer_that_nobody_waits_for_shows_an_error() {
    let (_dir, _core, mut app, ids) = chats(&["A"]).await;
    send(&mut app, Message::Open(ids[0].clone())).await;

    send(
        &mut app,
        Message::Responded {
            conversation_id: ids[0].clone(),
            request_id: "gone".into(),
            error: Some("Claude is not waiting any more".into()),
        },
    )
    .await;

    assert_eq!(
        app.chat().unwrap().error.as_deref(),
        Some("The answer did not reach the agent: Claude is not waiting any more")
    );
}

#[tokio::test]
async fn ca5_a_double_click_does_not_answer_the_next_request() {
    let (_dir, _core, mut app, ids) = chats(&["A"]).await;
    let id = &ids[0];
    send(&mut app, Message::Open(id.clone())).await;
    let mut sending = start(&mut app, "pide permiso");
    until_asked(&mut app, id, &mut sending).await;
    let second = AgentEvent::Approval {
        id: "second".into(),
        title: "Run this command?".into(),
        detail: "rm -rf build".into(),
        subagent: None,
    };
    let _ = app.update(common::next_event(&app, second));
    let both = app.approvals(id).to_vec();
    assert_eq!(both.len(), 2);

    let first = app.update(answer(id, &both[0], true));
    let _ = app.update(answer(id, &both[1], true));
    run(&mut app, first).await;
    assert_eq!(app.approvals(id), &both[1..]);

    // Withdrawn by the agent: the card goes away.
    let withdrawn = AgentEvent::AttentionResolved {
        id: "second".into(),
    };
    let _ = app.update(common::next_event(&app, withdrawn));
    assert!(app.approvals(id).is_empty());
    finish(&mut app, sending).await;
}

#[tokio::test]
async fn an_approval_of_a_chat_that_is_not_running_is_ignored() {
    let (_dir, _core, mut app, ids) = chats(&["A"]).await;
    send(&mut app, Message::Open(ids[0].clone())).await;
    let sending = start(&mut app, "hola");
    finish(&mut app, sending).await;
    let late = AgentEvent::Approval {
        id: "late".into(),
        title: "Run this command?".into(),
        detail: "ls".into(),
        subagent: None,
    };
    let _ = app.update(common::next_event(&app, late));
    assert!(app.approvals(&ids[0]).is_empty());
}
