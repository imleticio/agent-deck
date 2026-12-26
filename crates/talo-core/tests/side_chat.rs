//! S10: a conversation beside a thread. It starts from what was said in the thread and changes nothing
//! in it, against `fixtures/fake-claude.sh` and a small OpenCode server.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::response::sse::{Event, Sse};
use axum::routing::{get, post};
use axum::{Json, Router, extract};
use futures_util::StreamExt;
use serde_json::{Value, json};
use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::opencode::OpenCodeAdapter;
use talo_core::agents::{
    AgentAdapter, AgentEvent, AgentModelChoice, PermissionLevel, PromptContext,
};
use talo_core::database::Database;
use talo_core::errors::AppResult;
use talo_core::models::{Conversation, Message, NewConversation};
use talo_core::services::agent::AgentService;
use talo_core::services::persistence;
use tempfile::{TempDir, tempdir};
use tokio::sync::{broadcast, mpsc};

struct Setup {
    db: Database,
    service: Arc<AgentService>,
    /// The fake `claude`, its log and its sessions.
    bin: TempDir,
    data: TempDir,
    repo: TempDir,
}

fn setup() -> Setup {
    let (bin, data, repo) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let program = bin.path().join("claude");
    std::fs::copy(fake, &program).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let db = Database::initialize(data.path()).unwrap();
    let claude = ClaudeAdapter::with_program(data.path().join("scratch"), program.into());
    let service = Arc::new(AgentService::new(db.clone(), Arc::new(claude)));
    Setup { db, service, bin, data, repo }
}

/// A process per message, so each one reads its session again.
fn setup_without_waiting() -> Setup {
    let mut setup = setup();
    let program = setup.bin.path().join("claude");
    let claude = ClaudeAdapter::with_program(setup.data.path().join("scratch"), program.into());
    let claude = claude.waiting(Duration::from_secs(600), 0);
    setup.service = Arc::new(AgentService::new(setup.db.clone(), Arc::new(claude)));
    setup
}

impl Setup {
    /// A thread with a project, a model and full access.
    fn thread(&self) -> Conversation {
        let project = self.db.create_project("api", None).unwrap();
        let new = NewConversation {
            project_id: Some(project.id),
            title: "Fix login".into(),
            repository_path: Some(self.repo.path().to_str().unwrap().to_owned()),
            model: Some(AgentModelChoice {
                provider_id: "claude".into(),
                model_id: "opus".into(),
                variant: Some("low".into()),
            }),
            permission: PermissionLevel::FullAccess,
            terminal: None,
        };
        persistence::insert_conversation(&self.db, new, Some("main")).unwrap()
    }

    fn side(&self, thread: &str) -> Conversation {
        persistence::create_side_conversation(&self.db, thread.to_owned()).unwrap()
    }

    fn start(
        &self,
        id: &str,
        text: &str,
    ) -> (tokio::task::JoinHandle<AppResult<Message>>, mpsc::UnboundedReceiver<AgentEvent>) {
        let (sender, events) = mpsc::unbounded_channel();
        let service = self.service.clone();
        let context = PromptContext {
            directory: Some(self.repo.path().to_str().unwrap().to_owned()),
            // A side conversation does not take it.
            permission: Some(PermissionLevel::FullAccess),
            ..PromptContext::default()
        };
        let (id, text) = (id.to_owned(), text.to_owned());
        let run = tokio::spawn(async move {
            let emit = move |update: talo_core::services::agent::AgentNotification| {
                let _ = sender.send(update.event);
            };
            service.send_with_context(id, text, None, Some(context), emit).await
        });
        (run, events)
    }

    async fn send(&self, id: &str, text: &str) -> AppResult<Message> {
        let (run, _events) = self.start(id, text);
        tokio::time::timeout(Duration::from_secs(20), run).await.expect("it ends").unwrap()
    }

    fn session(&self, id: &str) -> String {
        self.db.external_session(id, "claude").unwrap().external_id
    }

    /// The arguments of each turn.
    fn turns(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.bin.path().join("log")).unwrap_or_default();
        log.lines().filter_map(|line| Some(line.strip_prefix("args ")?.to_owned())).collect()
    }
}

async fn until(events: &mut mpsc::UnboundedReceiver<AgentEvent>, what: fn(&AgentEvent) -> bool) {
    let wait = async { while !what(&events.recv().await.expect("the run goes on")) {} };
    tokio::time::timeout(Duration::from_secs(20), wait).await.expect("it is told");
}

#[tokio::test]
async fn s10_its_first_message_copies_the_thread_s_session_and_the_next_ones_resume_the_copy() {
    let setup = setup_without_waiting();
    let thread = setup.thread();
    setup.send(&thread.id, "hola").await.unwrap();
    let before = format!("{:?}", setup.db.get_conversation(&thread.id).unwrap());
    let parent = setup.session(&thread.id);

    let side = setup.side(&thread.id);
    assert_eq!(side.project_id, thread.project_id);
    assert_eq!(side.repository_path, thread.repository_path);
    assert_eq!((&side.branch, &side.model), (&thread.branch, &thread.model));
    assert_eq!(side.permission, PermissionLevel::AskFirst);
    assert_eq!(setup.db.side_of(&side.id).unwrap(), Some(thread.id.clone()));
    assert_eq!(setup.db.side_of(&thread.id).unwrap(), None);

    assert_eq!(setup.send(&side.id, "hola").await.unwrap().content, "Hola mundo");
    let own = setup.session(&side.id);
    assert_ne!(own, parent);
    setup.send(&side.id, "hola").await.unwrap();
    let turns = setup.turns();
    let copies = format!("--resume {parent} --fork-session --session-id {own}");
    assert!(turns[1].contains(&copies), "{}", turns[1]);
    assert!(turns[2].contains(&format!("--resume {own}")), "{}", turns[2]);
    assert!(!turns[2].contains("--fork-session"));
    for turn in &turns[1..] {
        assert!(turn.contains(r#"--settings {"permissions":{"ask":["Edit","#), "{turn}");
    }
    assert!(!turns[0].contains("--settings"));

    // Nothing of the thread changed, and it goes on in its own session.
    assert_eq!(format!("{:?}", setup.db.get_conversation(&thread.id).unwrap()), before);
    assert_eq!(setup.db.list_messages(&thread.id).unwrap().len(), 2);
    setup.send(&thread.id, "hola").await.unwrap();
    assert!(setup.turns()[3].contains(&format!("--resume {parent}")));
    assert!(!setup.turns()[3].contains("--fork-session"));
}

#[tokio::test]
async fn s10_it_answers_while_the_thread_works_and_asks_before_any_change() {
    let setup = setup();
    let thread = setup.thread();
    let (working, mut events) = setup.start(&thread.id, "lento");
    until(&mut events, |event| matches!(event, AgentEvent::Delta { .. })).await;
    let side = setup.side(&thread.id);
    assert_eq!(setup.send(&side.id, "hola").await.unwrap().content, "Hola mundo");
    assert!(!working.is_finished());

    // The thread has full access; its side conversation asks even what is sent with it.
    let (asking, mut asked) = setup.start(&side.id, "edita:/tmp/a.txt");
    until(&mut asked, |event| matches!(event, AgentEvent::Approval { .. })).await;
    setup.service.respond(side.id.clone(), "req_toolu_1".into(), false).await.unwrap();
    assert_eq!(asking.await.unwrap().unwrap().content, "negado");
    assert!(!working.is_finished());
    setup.service.cancel(thread.id, |_| {}).await.unwrap();
    assert_eq!(working.await.unwrap().unwrap_err().kind, "cancelled");
}

#[tokio::test]
async fn s10_without_a_session_to_copy_it_says_so_and_can_be_tried_again() {
    let setup = setup_without_waiting();
    let thread = setup.thread();
    let side = setup.side(&thread.id);
    assert_eq!(setup.send(&side.id, "hola").await.unwrap_err().kind, "not_found");
    // It has an id, but Claude knows nothing of it yet.
    setup.service.create_session(thread.id.clone()).await.unwrap();
    let error = setup.send(&side.id, "hola").await.unwrap_err();
    assert!(error.message.contains("nothing of this thread to go on from yet"), "{error}");
    assert!(setup.db.list_messages(&side.id).unwrap().is_empty());
    assert!(setup.turns().is_empty());

    setup.send(&thread.id, "hola").await.unwrap();
    setup.send(&side.id, "hola").await.unwrap();
    // Its own copy is gone: it is made again from the thread, not empty.
    std::fs::remove_file(setup.bin.path().join(format!("session-{}", setup.session(&side.id)))).unwrap();
    setup.send(&side.id, "hola").await.unwrap();
    let parent = setup.session(&thread.id);
    assert!(setup.turns().last().unwrap().contains(&format!("--resume {parent} --fork-session")));
    // And with the thread's gone too, nothing answers without knowing it.
    for id in [&side.id, &thread.id] {
        std::fs::remove_file(setup.bin.path().join(format!("session-{}", setup.session(id)))).unwrap();
    }
    let error = setup.send(&side.id, "hola").await.unwrap_err();
    assert!(error.message.contains("nothing of this thread"), "{error}");
}

#[tokio::test]
async fn s10_no_list_has_it_and_it_goes_with_its_thread() {
    let setup = setup();
    let thread = setup.thread();
    setup.send(&thread.id, "hola").await.unwrap();
    let side = setup.side(&thread.id);
    setup.send(&side.id, "hola").await.unwrap();
    for project in [None, thread.project_id.clone()] {
        let listed = persistence::list_conversations(&setup.db, project).unwrap();
        assert_eq!(listed.iter().map(|one| &one.id).collect::<Vec<_>>(), [&thread.id]);
    }
    // Only threads have one.
    let error = persistence::create_side_conversation(&setup.db, side.id.clone()).unwrap_err();
    assert_eq!(error.kind, "not_found");

    let (working, mut events) = setup.start(&side.id, "lento");
    until(&mut events, |event| matches!(event, AgentEvent::Delta { .. })).await;
    setup.service.delete_conversation(thread.id.clone()).await.unwrap();
    assert_eq!(working.await.unwrap().unwrap_err().kind, "cancelled");
    for id in [&thread.id, &side.id] {
        assert_eq!(setup.db.get_conversation(id).unwrap_err().kind, "not_found");
    }
}

#[tokio::test]
async fn s10_ending_it_stops_its_work_and_deletes_only_it() {
    let setup = setup();
    let thread = setup.thread();
    setup.send(&thread.id, "hola").await.unwrap();
    let side = setup.side(&thread.id);
    let (working, mut events) = setup.start(&side.id, "lento");
    until(&mut events, |event| matches!(event, AgentEvent::Delta { .. })).await;
    setup.service.end_side_conversation(side.id.clone()).await.unwrap();
    assert_eq!(working.await.unwrap().unwrap_err().kind, "cancelled");
    assert_eq!(setup.db.get_conversation(&side.id).unwrap_err().kind, "not_found");
    // Again it is nothing, and a thread is never taken for one.
    setup.service.end_side_conversation(side.id).await.unwrap();
    let refused = setup.service.end_side_conversation(thread.id.clone()).await.unwrap_err();
    assert_eq!(refused.kind, "validation");
    assert_eq!(setup.db.list_messages(&thread.id).unwrap().len(), 2);
}

#[tokio::test]
async fn s10_none_is_left_after_a_restart() {
    let setup = setup();
    let thread = setup.thread();
    setup.send(&thread.id, "hola").await.unwrap();
    let side = setup.side(&thread.id);
    setup.send(&side.id, "hola").await.unwrap();
    let db = Database::initialize(setup.data.path()).unwrap();
    assert_eq!(db.get_conversation(&side.id).unwrap_err().kind, "not_found");
    assert_eq!(db.external_session(&side.id, "claude").unwrap_err().kind, "not_found");
    assert_eq!(db.list_messages(&thread.id).unwrap().len(), 2);
}

#[tokio::test]
async fn s10_opencode_copies_the_session_and_takes_the_tools_that_change_files_away() {
    let (events, _) = broadcast::channel::<String>(16);
    let asked: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let (said, noted) = (events.clone(), asked.clone());
    let prompt = move |extract::Path(id): extract::Path<String>, Json(body): Json<Value>| async move {
        noted.lock().unwrap().push((id.clone(), body));
        let info = json!({"id": format!("msg_{id}"), "sessionID": id, "role": "assistant"});
        let part = json!({"id": "p", "sessionID": id, "messageID": format!("msg_{id}"), "type": "text",
            "text": "Hello"});
        for event in [
            json!({"type": "message.updated", "properties": {"info": info}}),
            json!({"type": "message.part.updated", "properties": {"part": part}}),
            json!({"type": "session.idle", "properties": {"sessionID": id}}),
        ] {
            let _ = said.send(event.to_string());
        }
    };
    let listen = move || {
        let events = told(events.subscribe());
        async move { Sse::new(events) }
    };
    let router = Router::new()
        .route("/global/health", get(|| async { Json(json!({"healthy": true, "version": "1.18.32"})) }))
        .route("/session", post(|| async { Json(json!({"id": "ses_thread"})) }))
        .route("/session/{id}", get(|id: extract::Path<String>| async move { Json(json!({"id": id.0})) }))
        .route(
            "/session/{id}/fork",
            post(|id: extract::Path<String>| async move { Json(json!({"id": format!("{}_copy", id.0)})) }),
        )
        .route("/session/{id}/prompt_async", post(prompt))
        .route("/event", get(listen));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let data = tempdir().unwrap();
    let db = Database::initialize(data.path()).unwrap();
    let opencode = OpenCodeAdapter::with_endpoint(data.path().to_path_buf(), url).unwrap();
    assert!(opencode.forks());
    let service = AgentService::new(db.clone(), Arc::new(opencode));
    let thread = persistence::create_conversation(&db, None, "Fix login".into()).unwrap();
    service.send(thread.id.clone(), "hi".into(), None, |_| {}).await.unwrap();
    let side = persistence::create_side_conversation(&db, thread.id.clone()).unwrap();
    service.send(side.id.clone(), "why?".into(), None, |_| {}).await.unwrap();
    assert_eq!(db.external_session(&side.id, "opencode").unwrap().external_id, "ses_thread_copy");
    assert_eq!(db.external_session(&thread.id, "opencode").unwrap().external_id, "ses_thread");
    let asked = asked.lock().unwrap();
    assert_eq!((asked[0].0.as_str(), asked[1].0.as_str()), ("ses_thread", "ses_thread_copy"));
    assert!(asked[0].1.get("tools").is_none());
    let off = json!({"bash": false, "edit": false, "patch": false, "write": false});
    assert_eq!(asked[1].1["tools"], off);
    server.abort();
}

fn told(
    receiver: broadcast::Receiver<String>,
) -> impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>> {
    futures_util::stream::unfold(receiver, |mut receiver| async {
        let event = receiver.recv().await.ok()?;
        Some((Ok(Event::default().data(event)), receiver))
    })
    .boxed()
}
