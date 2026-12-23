//! HU #28: what a thread's events and its snapshot say while its agent works, with an agent that
//! says exactly what each test tells it to.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use talo_core::agents::{
    AgentAdapter, AgentEvent, AgentInfo, AgentModel, AgentModelChoice, AgentSkill, AgentTask,
    AgentUpdate, EventStream, PromptAttachments, RunLimits,
};
use talo_core::database::Database;
use talo_core::errors::AppResult;
use talo_core::models::{Message, MessageStatus};
use talo_core::services::agent::{AgentNotification, AgentService};
use talo_core::services::persistence;
use talo_core::services::turns::{ThreadSnapshot, TurnSnapshot};
use tempfile::{TempDir, tempdir};
use tokio::sync::mpsc;

type Updates = mpsc::UnboundedSender<AppResult<AgentUpdate>>;

/// Says what the test sends through `updates`.
#[derive(Default)]
struct Scripted {
    updates: Mutex<Vec<Updates>>,
    limits: Option<RunLimits>,
    /// The sessions it was told to stop.
    stopped: Mutex<Vec<String>>,
    /// The sessions ended by force.
    killed: Mutex<Vec<String>>,
    /// It never stops when it is told to.
    deaf: std::sync::atomic::AtomicBool,
}

impl Scripted {
    fn say(&self, reply: &str, event: AgentEvent) {
        self.updates.lock().unwrap().retain(|updates| {
            updates
                .send(Ok(AgentUpdate {
                    session_id: "session".into(),
                    message_id: Some(reply.into()),
                    part_id: None,
                    snapshot: false,
                    response_model: None,
                    event: event.clone(),
                }))
                .is_ok()
        });
    }

    fn text(&self, reply: &str, text: &str) {
        self.say(reply, AgentEvent::Delta { text: text.into() });
    }
}

#[async_trait]
impl AgentAdapter for Scripted {
    fn provider(&self) -> &'static str {
        "scripted"
    }
    fn name(&self) -> &'static str {
        "Scripted"
    }
    fn limits(&self) -> Option<RunLimits> {
        self.limits
    }
    async fn info(&self) -> AppResult<AgentInfo> {
        unimplemented!()
    }
    async fn ensure_available(&self) -> AppResult<()> {
        Ok(())
    }
    async fn models(&self) -> AppResult<Vec<AgentModel>> {
        Ok(Vec::new())
    }
    async fn skills(&self, _: Option<&str>) -> AppResult<Vec<AgentSkill>> {
        Ok(Vec::new())
    }
    async fn files(&self, _: &str, _: &str) -> AppResult<Vec<String>> {
        Ok(Vec::new())
    }
    async fn create_session(&self, _: &str) -> AppResult<String> {
        Ok("session".into())
    }
    async fn get_session(&self, id: &str) -> AppResult<String> {
        Ok(id.into())
    }
    async fn send_message(&self, _: &str, _: &str, _: Option<&AgentModelChoice>) -> AppResult<()> {
        Ok(())
    }
    async fn send_with_attachments(
        &self,
        _: &str,
        _: &str,
        _: Option<&AgentModelChoice>,
        _: &PromptAttachments,
    ) -> AppResult<()> {
        Ok(())
    }
    async fn cancel(&self, session: &str) -> AppResult<()> {
        self.stopped.lock().unwrap().push(session.into());
        if self.deaf.load(std::sync::atomic::Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
    async fn kill(&self, session: &str) -> AppResult<()> {
        self.killed.lock().unwrap().push(session.into());
        Ok(())
    }
    async fn events(&self) -> AppResult<EventStream> {
        let (sender, mut updates) = mpsc::unbounded_channel();
        self.updates.lock().unwrap().push(sender);
        Ok(Box::pin(async_stream::stream! {
            while let Some(update) = updates.recv().await {
                yield update;
            }
        }))
    }
    async fn shutdown(&self) -> AppResult<()> {
        if self.deaf.load(std::sync::atomic::Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
}

struct Setup {
    data: TempDir,
    agent: Arc<Scripted>,
    service: Arc<AgentService>,
    id: String,
}

struct Run {
    task: tokio::task::JoinHandle<AppResult<Message>>,
    events: mpsc::UnboundedReceiver<AgentNotification>,
}

async fn setup() -> Setup {
    setup_with(None).await
}

async fn setup_with(limits: Option<RunLimits>) -> Setup {
    let data = tempdir().unwrap();
    let db = Database::initialize(data.path()).unwrap();
    let agent = Arc::new(Scripted {
        limits,
        ..Scripted::default()
    });
    let service = Arc::new(AgentService::new(db.clone(), agent.clone()));
    let chat = persistence::create_conversation(&db, None, "Thread".into()).unwrap();
    service.create_session(chat.id.clone()).await.unwrap();
    Setup {
        data,
        agent,
        service,
        id: chat.id,
    }
}

impl Setup {
    /// Sends `text`; the run started and its agent has said nothing.
    async fn start(&self, text: &str) -> (Run, String) {
        let (sender, events) = mpsc::unbounded_channel();
        let (service, id, text) = (self.service.clone(), self.id.clone(), text.to_owned());
        let task = tokio::spawn(async move {
            service
                .send(id, text, None, move |event| {
                    let _ = sender.send(event);
                })
                .await
        });
        let mut run = Run { task, events };
        let started = run.next().await;
        assert_eq!(started.event, AgentEvent::Started);
        (run, started.message_id)
    }

    fn sqlite(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.data.path().join("talo.db")).unwrap()
    }

    /// From now on, a reply whose text contains `text` cannot be saved.
    fn refuse(&self, text: &str) {
        let trigger = format!(
            "CREATE TRIGGER refuse BEFORE UPDATE ON messages WHEN NEW.content LIKE '%{text}%'
             BEGIN SELECT RAISE(ABORT, 'disk full'); END"
        );
        self.sqlite().execute_batch(&trigger).unwrap();
    }

    async fn thread(&self) -> ThreadSnapshot {
        self.service.thread(self.id.clone()).await.unwrap()
    }
}

impl Run {
    async fn next(&mut self) -> AgentNotification {
        tokio::time::timeout(Duration::from_secs(20), self.events.recv())
            .await
            .expect("an event arrives")
            .expect("the run goes on")
    }

    async fn end(self) -> (AppResult<Message>, Vec<AgentNotification>) {
        let mut events = self.events;
        let mut rest = Vec::new();
        while let Some(event) = events.recv().await {
            rest.push(event);
        }
        (self.task.await.unwrap(), rest)
    }
}

fn tool(id: &str, state: &str) -> AgentEvent {
    AgentEvent::Tool {
        id: id.into(),
        name: "Bash".into(),
        state: state.into(),
        action: "command".into(),
        title: format!("Bash · {id}"),
        path: None,
        command: Some("ls".into()),
        output: None,
        exit_code: Some(0),
        files: vec!["a.txt".into()],
    }
}

fn approval(id: &str) -> AgentEvent {
    AgentEvent::Approval {
        id: id.into(),
        title: "Run this command?".into(),
        detail: "ls".into(),
    }
}

#[tokio::test]
async fn ca2_a_snapshot_says_which_events_it_includes() {
    let setup = setup().await;
    assert_eq!(setup.thread().await.last_event, 0);
    let (mut run, reply) = setup.start("hello").await;
    setup.agent.say("r1", AgentEvent::Started);
    setup.agent.text("r1", "Ho");
    setup.agent.text("r1", "la");
    assert_eq!(run.next().await.number, 2);
    let third = run.next().await;
    assert_eq!((third.number, third.message_id.as_str()), (3, &*reply));
    assert_eq!(third.event, AgentEvent::Delta { text: "la".into() });

    // The text is saved before it is told: a history read in between does not get ahead.
    let db = setup.sqlite();
    db.execute(
        "UPDATE messages SET content = 'Hola mundo' WHERE id = ?1",
        [&reply],
    )
    .unwrap();
    let loaded = setup.thread().await;

    assert_eq!(loaded.last_event, 3);
    assert_eq!(loaded.messages[1].id, reply);
    assert_eq!(loaded.messages[1].content, "Hola");
    assert_eq!(loaded.messages[1].status, MessageStatus::Streaming);
    setup.agent.text("r1", " mundo");
    let fourth = run.next().await;
    assert_eq!(fourth.number, 4);
    assert_eq!(
        fourth.event,
        AgentEvent::Delta {
            text: " mundo".into()
        }
    );
    // Numbers go on in the next turn.
    setup.agent.say("r1", AgentEvent::Completed);
    let (result, rest) = run.end().await;
    assert_eq!(result.unwrap().content, "Hola mundo");
    assert_eq!(rest.last().unwrap().number, 5);
    let (sender, mut started) = mpsc::unbounded_channel();
    let (service, id) = (setup.service.clone(), setup.id.clone());
    let second = tokio::spawn(async move {
        let emit = move |event: AgentNotification| sender.send(event.number).unwrap();
        service.send(id, "again".into(), None, emit).await
    });
    assert_eq!(started.recv().await, Some(6));
    second.abort();
}

#[tokio::test]
async fn ca1_a_snapshot_has_the_turns_tools_and_approvals() {
    let setup = setup().await;
    let (mut run, reply) = setup.start("hello").await;
    setup.agent.say("r1", AgentEvent::Started);
    setup.agent.text("r1", "Voy.");
    setup.agent.say("r1", tool("one", "running"));
    setup.agent.say("r1", tool("two", "running"));
    setup.agent.say("r1", tool("one", "completed"));
    setup.agent.say("r1", approval("a"));
    setup.agent.say("r1", approval("b"));
    setup
        .agent
        .say("r1", AgentEvent::AttentionResolved { id: "a".into() });
    while !matches!(run.next().await.event, AgentEvent::AttentionResolved { .. }) {}

    let turn = setup.thread().await.turn.unwrap();

    assert!(turn.is_running());
    assert_eq!((turn.message_id, turn.text), (reply, "Voy.".to_owned()));
    // One per tool, where it started and as it last was.
    assert_eq!(
        turn.activity,
        [tool("one", "completed"), tool("two", "running")]
    );
    assert_eq!(turn.approvals, [approval("b")]);

    setup.agent.say("r1", AgentEvent::Completed);
    run.end().await.0.unwrap();
    let ended = setup.thread().await;
    let turn = ended.turn.unwrap();
    assert_eq!(turn.status, MessageStatus::Completed);
    assert!(turn.approvals.is_empty());
    assert_eq!(turn.activity.len(), 2);
    assert_eq!(ended.messages[1].status, MessageStatus::Completed);
}

#[tokio::test]
async fn ca3_what_an_earlier_reply_says_late_does_not_reach_the_new_one() {
    let setup = setup().await;
    let (run, first) = setup.start("one").await;
    setup.agent.say("r1", AgentEvent::Started);
    setup.agent.text("r1", "Uno");
    setup.agent.say("r1", AgentEvent::Completed);
    run.end().await.0.unwrap();
    let (mut run, second) = setup.start("two").await;
    assert_ne!(first, second);

    // Before the new reply starts, and after it.
    for _ in 0..2 {
        setup.agent.text("r1", " tarde");
        setup.agent.say("r1", approval("late"));
        setup.agent.say(
            "r1",
            AgentEvent::Error {
                message: "late".into(),
            },
        );
        setup.agent.say("r1", AgentEvent::Completed);
        setup.agent.say("r2", AgentEvent::Started);
    }
    setup.agent.text("r2", "Dos");

    let event = run.next().await;
    assert_eq!(event.message_id, second);
    assert_eq!(event.event, AgentEvent::Delta { text: "Dos".into() });
    setup.agent.say("r2", AgentEvent::Completed);
    let (result, _) = run.end().await;
    assert_eq!(result.unwrap().content, "Dos");
    let contents: Vec<String> = setup
        .thread()
        .await
        .messages
        .into_iter()
        .map(|message| message.content)
        .collect();
    assert_eq!(contents, ["one", "Uno", "two", "Dos"]);
}

/// A part whose text is replaced, not extended: the reply is told whole, not added again.
#[tokio::test]
async fn ca2_a_reply_that_is_rewritten_is_not_repeated() {
    let setup = setup().await;
    let (mut run, _) = setup.start("hello").await;
    setup.agent.say("r1", AgentEvent::Started);
    setup.agent.text("r1", "Holaa");
    for updates in setup.agent.updates.lock().unwrap().iter() {
        let _ = updates.send(Ok(AgentUpdate {
            session_id: "session".into(),
            message_id: Some("r1".into()),
            part_id: None,
            snapshot: true,
            response_model: None,
            event: AgentEvent::Delta {
                text: "Hola".into(),
            },
        }));
    }
    assert_eq!(
        run.next().await.event,
        AgentEvent::Delta {
            text: "Holaa".into()
        }
    );
    let rewritten = AgentEvent::Rewritten {
        text: "Hola".into(),
    };
    assert_eq!(run.next().await.event, rewritten);
    assert_eq!(setup.thread().await.messages[1].content, "Hola");
    run.task.abort();
}

#[tokio::test]
async fn ca5_a_thread_without_events_or_waiting_for_an_approval_goes_on() {
    // The control: one with a limit fails, so the others had the time to fail too.
    let short = Duration::from_millis(100);
    let limited = setup_with(Some(RunLimits {
        silence: short,
        total: short,
    }))
    .await;
    let (silent, waiting) = (setup().await, setup().await);
    let (silent_run, _) = silent.start("hello").await;
    let (mut waiting_run, _) = waiting.start("hello").await;
    waiting.agent.say("r1", AgentEvent::Started);
    waiting.agent.say("r1", approval("a"));
    assert_eq!(waiting_run.next().await.event, approval("a"));

    let (limited_run, _) = limited.start("hello").await;
    assert_eq!(limited_run.end().await.0.unwrap_err().kind, "timeout");

    for (setup, run) in [(&silent, &silent_run), (&waiting, &waiting_run)] {
        assert!(!run.task.is_finished());
        let thread = setup.thread().await;
        assert!(thread.turn.unwrap().is_running());
        assert_eq!(thread.messages[1].status, MessageStatus::Streaming);
    }
}

#[test]
fn numbered_events_and_turns_can_be_written_and_read_back() {
    let events = [
        AgentEvent::Started,
        AgentEvent::Delta { text: "a\n".into() },
        AgentEvent::Rewritten { text: "b".into() },
        tool("one", "completed"),
        AgentEvent::Tasks {
            tasks: vec![AgentTask {
                id: "1".into(),
                label: "Test".into(),
                state: "pending".into(),
            }],
        },
        AgentEvent::Status { text: "s".into() },
        AgentEvent::Attention {
            id: "x".into(),
            title: "t".into(),
            detail: None,
        },
        approval("a"),
        AgentEvent::AttentionResolved { id: "a".into() },
        AgentEvent::FilesChanged {
            files: vec!["a".into()],
        },
        AgentEvent::Completed,
        AgentEvent::Error {
            message: "e".into(),
        },
        AgentEvent::Cancelled,
    ];
    for (index, event) in events.iter().enumerate() {
        let notification = AgentNotification {
            conversation_id: "c".into(),
            message_id: "m".into(),
            number: index as u64 + 1,
            event: event.clone(),
        };
        let written = serde_json::to_string(&notification).unwrap();
        let read: AgentNotification = serde_json::from_str(&written).unwrap();
        assert_eq!(read, notification, "{written}");
    }
    let turn = TurnSnapshot {
        message_id: "m".into(),
        status: MessageStatus::Streaming,
        text: "Hola".into(),
        activity: events.to_vec(),
        approvals: vec![approval("a")],
    };
    let written = serde_json::to_string(&turn).unwrap();
    assert_eq!(
        serde_json::from_str::<TurnSnapshot>(&written).unwrap(),
        turn
    );
}

#[tokio::test]
async fn ca6_a_lost_connection_stops_the_agent_and_keeps_the_text() {
    let setup = setup().await;
    let (mut run, reply) = setup.start("hello").await;
    setup.agent.say("r1", AgentEvent::Started);
    setup.agent.text("r1", "Hola");
    run.next().await;

    setup.agent.updates.lock().unwrap().clear();

    let (result, rest) = run.end().await;
    let error = result.unwrap_err();
    assert_eq!(error.message, "Scripted event stream disconnected");
    assert_eq!(*setup.agent.stopped.lock().unwrap(), ["session"]);
    let message = error.message;
    assert_eq!(rest.last().unwrap().event, AgentEvent::Error { message });
    let thread = setup.thread().await;
    assert_eq!(thread.messages[1].id, reply);
    assert_eq!(thread.messages[1].content, "Hola");
    assert_eq!(thread.messages[1].status, MessageStatus::Failed);
}

#[tokio::test]
async fn ca6_a_reply_that_cannot_be_saved_stops_the_agent_and_keeps_what_was() {
    // The second one cannot even be marked as failed.
    for refused in ["mundo", "Hola"] {
        let setup = setup().await;
        let (mut run, _) = setup.start("hello").await;
        setup.agent.say("r1", AgentEvent::Started);
        setup.agent.text("r1", "Hola");
        run.next().await;
        setup.refuse(refused);

        setup.agent.text("r1", " mundo");

        let (result, rest) = run.end().await;
        let error = result.unwrap_err();
        assert!(error.message.contains("constraint failed"), "{error}");
        assert_eq!(*setup.agent.stopped.lock().unwrap(), ["session"]);
        let message = error.message;
        assert_eq!(rest.last().unwrap().event, AgentEvent::Error { message });
        let thread = setup.thread().await;
        assert_eq!(thread.messages[1].content, "Hola");
        assert_eq!(thread.messages[1].status, MessageStatus::Failed);
        // The thread takes another message.
        setup.sqlite().execute_batch("DROP TRIGGER refuse").unwrap();
        let (run, _) = setup.start("again").await;
        run.task.abort();
    }
}

#[tokio::test]
async fn ca6_an_agent_that_ended_by_itself_is_not_told_to_stop() {
    let setup = setup().await;
    let (run, _) = setup.start("hello").await;
    setup.agent.say("r1", AgentEvent::Started);
    setup.agent.say(
        "r1",
        AgentEvent::Error {
            message: "no credit".into(),
        },
    );
    assert_eq!(run.end().await.0.unwrap_err().message, "no credit");
    assert!(setup.agent.stopped.lock().unwrap().is_empty());
}

/// A stop that could not be saved does not leave the thread busy.
#[tokio::test]
async fn ca6_a_stop_that_cannot_be_saved_ends_the_run() {
    let setup = setup().await;
    let (mut run, _) = setup.start("hello").await;
    setup.agent.say("r1", AgentEvent::Started);
    setup.agent.text("r1", "Hola");
    run.next().await;
    setup.refuse("Hola");

    let stopped = setup.service.cancel(setup.id.clone(), |_| {}).await;

    assert!(stopped.unwrap_err().message.contains("constraint failed"));
    assert_eq!(run.end().await.0.unwrap_err().kind, "cancelled");
    setup.sqlite().execute_batch("DROP TRIGGER refuse").unwrap();
    let (run, _) = setup.start("again").await;
    run.task.abort();
}

#[tokio::test]
async fn ca8_an_agent_that_does_not_stop_is_ended_by_force() {
    let setup = setup().await;
    let (mut run, _) = setup.start("hello").await;
    setup.agent.say("r1", AgentEvent::Started);
    setup.agent.text("r1", "Hola");
    run.next().await;
    setup
        .agent
        .deaf
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let closed = setup.service.shutdown(Duration::from_millis(50));
    tokio::time::timeout(Duration::from_secs(20), closed)
        .await
        .expect("closing does not wait for it for ever");

    assert_eq!(*setup.agent.killed.lock().unwrap(), ["session"]);
    let thread = setup.thread().await;
    assert_eq!(thread.messages[1].content, "Hola");
    assert_eq!(thread.messages[1].status, MessageStatus::Interrupted);
    assert_eq!(run.end().await.0.unwrap_err().kind, "cancelled");
}

#[tokio::test]
async fn ca8_nothing_is_sent_once_the_app_closes() {
    let setup = setup().await;
    setup.service.shutdown(Duration::from_secs(5)).await;
    let sent = setup
        .service
        .send(setup.id.clone(), "hello".into(), None, |_| {});
    assert_eq!(sent.await.unwrap_err().kind, "closing");
    assert!(setup.thread().await.messages.is_empty());
}
