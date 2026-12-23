//! HU #36 CA7 and CA8: deleting a thread, never one whose agent works, with an agent that waits
//! where each test tells it to.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rusqlite::Connection;
use talo_core::agents::{
    AgentAdapter, AgentEvent, AgentInfo, AgentModel, AgentModelChoice, AgentSkill, AgentUpdate,
    EventStream, PromptAttachments,
};
use talo_core::database::Database;
use talo_core::errors::{AppError, AppResult};
use talo_core::models::{Message, MessageStatus};
use talo_core::services::agent::{AgentNotification, AgentService};
use talo_core::services::persistence;
use tempfile::{TempDir, tempdir};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;

type Updates = mpsc::UnboundedSender<AppResult<AgentUpdate>>;

/// Follows a session until its test says something.
struct Gated {
    updates: Mutex<Vec<Updates>>,
    /// The messages it got: session and text.
    received: Mutex<Vec<(String, String)>>,
    /// A send that has been checked waits for a permit before it begins.
    gate: Semaphore,
    /// One permit for each send that got to the gate.
    waiting: Semaphore,
    /// Replies at once to what it gets.
    replies: bool,
}

impl Gated {
    /// An event of the reply to the last message it got.
    fn say(&self, session: &str, event: AgentEvent) {
        let reply = format!("reply {}", self.received.lock().unwrap().len());
        self.updates.lock().unwrap().retain(|updates| {
            let update = AgentUpdate {
                session_id: session.into(),
                message_id: Some(reply.clone()),
                part_id: None,
                snapshot: false,
                response_model: None,
                event: event.clone(),
            };
            updates.send(Ok(update)).is_ok()
        });
    }

    fn reply(&self, session: &str) {
        self.say(session, AgentEvent::Started);
        self.say(session, AgentEvent::Delta { text: "Done".into() });
        self.say(session, AgentEvent::Completed);
    }
}

#[async_trait]
impl AgentAdapter for Gated {
    fn provider(&self) -> &'static str {
        "gated"
    }
    fn name(&self) -> &'static str {
        "Gated"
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
    async fn create_session(&self, title: &str) -> AppResult<String> {
        Ok(format!("session of {title}"))
    }
    async fn get_session(&self, id: &str) -> AppResult<String> {
        Ok(id.into())
    }
    async fn send_message(
        &self,
        session: &str,
        content: &str,
        _: Option<&AgentModelChoice>,
    ) -> AppResult<()> {
        let message = (session.to_owned(), content.to_owned());
        self.received.lock().unwrap().push(message);
        if self.replies {
            self.reply(session);
        }
        Ok(())
    }
    async fn send_with_attachments(
        &self,
        session: &str,
        content: &str,
        model: Option<&AgentModelChoice>,
        _: &PromptAttachments,
    ) -> AppResult<()> {
        self.send_message(session, content, model).await
    }
    async fn cancel(&self, _: &str) -> AppResult<()> {
        Ok(())
    }
    async fn events(&self) -> AppResult<EventStream> {
        let (sender, mut updates) = mpsc::unbounded_channel();
        self.updates.lock().unwrap().push(sender);
        self.waiting.add_permits(1);
        self.gate.acquire().await.unwrap().forget();
        Ok(Box::pin(async_stream::stream! {
            while let Some(update) = updates.recv().await {
                yield update;
            }
        }))
    }
    async fn shutdown(&self) -> AppResult<()> {
        Ok(())
    }
}

struct Setup {
    data: TempDir,
    db: Database,
    agent: Arc<Gated>,
    service: Arc<AgentService>,
}

struct Run {
    task: JoinHandle<AppResult<Message>>,
    events: mpsc::UnboundedReceiver<AgentNotification>,
}

/// `open`: how many sends begin without waiting.
fn setup(open: usize, replies: bool) -> Setup {
    let data = tempdir().unwrap();
    let db = Database::initialize(data.path()).unwrap();
    let agent = Arc::new(Gated {
        updates: Mutex::default(),
        received: Mutex::default(),
        gate: Semaphore::new(open),
        waiting: Semaphore::new(0),
        replies,
    });
    Setup {
        service: Arc::new(AgentService::new(db.clone(), agent.clone())),
        data,
        db,
        agent,
    }
}

impl Setup {
    async fn thread(&self, title: &str) -> String {
        let chat = persistence::create_conversation(&self.db, None, title.into()).unwrap();
        self.service.create_session(chat.id.clone()).await.unwrap();
        chat.id
    }

    fn send(&self, id: &str, text: &str) -> Run {
        let (sender, events) = mpsc::unbounded_channel();
        let (service, id, text) = (self.service.clone(), id.to_owned(), text.to_owned());
        let task = tokio::spawn(async move {
            service
                .send(id, text, None, move |event| {
                    let _ = sender.send(event);
                })
                .await
        });
        Run { task, events }
    }

    async fn delete(&self, id: &str) -> AppResult<()> {
        let delete = self.service.delete_conversation(id.into());
        tokio::time::timeout(Duration::from_secs(20), delete)
            .await
            .expect("it does not wait for the agent")
    }

    /// Everything stored of a thread.
    fn stored(&self, id: &str) -> AppResult<String> {
        let chat = persistence::get_conversation(&self.db, id.into())?;
        let messages = persistence::list_messages(&self.db, id.into())?;
        Ok(format!("{chat:?} {messages:?}"))
    }

    async fn get(&self, messages: usize) {
        let got = async {
            while self.received() < messages {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), got)
            .await
            .expect("the agent gets it");
    }

    fn received(&self) -> usize {
        self.agent.received.lock().unwrap().len()
    }
}

impl Run {
    /// Waits for the event `is` names.
    async fn until(&mut self, is: impl Fn(&AgentEvent) -> bool) {
        let found = async {
            while !is(&self.events.recv().await.expect("the run goes on").event) {}
        };
        tokio::time::timeout(Duration::from_secs(20), found)
            .await
            .expect("it arrives");
    }

    async fn end(self) -> AppResult<Message> {
        tokio::time::timeout(Duration::from_secs(20), self.task)
            .await
            .expect("it ends")
            .unwrap()
    }
}

fn kind<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.map_err(|error: AppError| error.kind).unwrap_err()
}

#[tokio::test]
async fn ca7_a_thread_and_its_messages_go_and_the_others_stay() {
    let setup = setup(100, true);
    let (gone, stays) = (setup.thread("A").await, setup.thread("B").await);
    for id in [&gone, &stays] {
        setup.send(id, "hello").end().await.unwrap();
    }
    let before = setup.stored(&stays).unwrap();
    setup.delete(&gone).await.unwrap();
    assert_eq!(kind(setup.stored(&gone)), "not_found");
    let messages: i64 = rusqlite::Connection::open(setup.data.path().join("talo.db"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
        .unwrap();
    assert_eq!(messages, 2);
    assert_eq!(setup.stored(&stays).unwrap(), before);
    setup.send(&stays, "again").end().await.unwrap();

    assert_eq!(kind(setup.delete(&gone).await), "not_found");
    assert_eq!(kind(setup.delete("not an id").await), "validation");
}

#[tokio::test]
async fn ca8_a_thread_that_works_or_waits_for_an_answer_is_busy_until_it_ends() {
    let setup = setup(100, false);
    for (messages, title, cancelled) in [(1, "A", false), (2, "B", true)] {
        let id = setup.thread(title).await;
        let session = format!("session of {title}");
        let mut run = setup.send(&id, "hello");
        run.until(|event| *event == AgentEvent::Started).await;
        let working = setup.stored(&id).unwrap();
        assert_eq!(kind(setup.delete(&id).await), "busy");
        assert_eq!(setup.stored(&id).unwrap(), working);

        setup.get(messages).await;
        setup.agent.say(&session, AgentEvent::Started);
        let request = AgentEvent::Approval {
            id: "a".into(),
            title: "Run this command?".into(),
            detail: "ls".into(),
            subagent: None,
        };
        setup.agent.say(&session, request);
        run.until(|event| matches!(event, AgentEvent::Approval { .. })).await;
        assert_eq!(kind(setup.delete(&id).await), "busy");

        // Another thread can go meanwhile, and this one goes on.
        let other = setup.thread("other").await;
        setup.delete(&other).await.unwrap();
        if cancelled {
            setup.service.cancel(id.clone(), |_| {}).await.unwrap();
            assert_eq!(kind(run.end().await), "cancelled");
        } else {
            setup.agent.reply(&session);
            assert_eq!(run.end().await.unwrap().status, MessageStatus::Completed);
        }
        setup.delete(&id).await.unwrap();
        assert_eq!(kind(setup.stored(&id)), "not_found");
    }
}

#[tokio::test]
async fn ca8_deleted_before_a_message_on_its_way_begins_the_agent_never_gets_it() {
    let setup = setup(0, true);
    let id = setup.thread("A").await;
    let run = setup.send(&id, "hello");
    // The message has been checked, and its run has not begun.
    setup.agent.waiting.acquire().await.unwrap().forget();
    setup.delete(&id).await.unwrap();
    setup.agent.gate.add_permits(1);
    assert!(run.end().await.is_err());
    assert_eq!(setup.received(), 0);
    assert_eq!(kind(setup.stored(&id)), "not_found");
    assert_eq!(kind(setup.delete(&id).await), "not_found");
}

#[tokio::test]
async fn ca8_a_message_that_begins_before_the_delete_keeps_its_thread() {
    let setup = setup(0, false);
    let id = setup.thread("A").await;
    let mut run = setup.send(&id, "hello");
    setup.agent.waiting.acquire().await.unwrap().forget();
    setup.agent.gate.add_permits(1);
    run.until(|event| *event == AgentEvent::Started).await;
    assert_eq!(kind(setup.delete(&id).await), "busy");
    setup.get(1).await;
    setup.agent.reply("session of A");
    assert_eq!(run.end().await.unwrap().content, "Done");
    assert!(setup.stored(&id).unwrap().contains("Done"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ca8_at_the_same_time_either_the_thread_goes_or_the_agent_works() {
    let setup = setup(0, false);
    for turn in 0..300 {
        let id = setup.thread(&format!("{turn}")).await;
        let before = setup.received();
        let run = setup.send(&id, "hello");
        setup.agent.waiting.acquire().await.unwrap().forget();
        setup.agent.gate.add_permits(1);
        // The run begins earlier or later than the delete.
        tokio::time::sleep(Duration::from_micros(turn % 30 * 20)).await;
        match setup.delete(&id).await {
            Ok(()) => {
                assert!(run.end().await.is_err());
                assert_eq!(setup.received(), before, "it works without a thread");
            }
            Err(error) => {
                assert_eq!(error.kind, "busy");
                setup.get(before + 1).await;
                setup.agent.reply(&format!("session of {turn}"));
                assert_eq!(run.end().await.unwrap().content, "Done");
                assert!(setup.stored(&id).unwrap().contains("Done"));
            }
        }
    }
}

#[tokio::test]
async fn the_name_of_a_threads_agent_is_shown_and_an_unknown_one_is_the_default() {
    let service = setup(0, false).service;
    for agent in [None, Some("gated"), Some("gone")] {
        assert_eq!(service.name_of(agent), "Gated");
    }
}

/// The lock of the runs is held from the check to the end of the delete: with the database locked
/// by another writer, nothing else that needs it goes on, and a send that waits gets no thread.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ca8_the_runs_stay_locked_until_the_delete_ends() {
    let setup = setup(0, true);
    let (id, other) = (setup.thread("A").await, setup.thread("B").await);
    let mut run = setup.send(&id, "hello");
    setup.agent.waiting.acquire().await.unwrap().forget();

    let writer = Connection::open(setup.data.path().join("talo.db")).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let service = setup.service.clone();
    let gone = id.clone();
    let deleting = tokio::spawn(async move { service.delete_conversation(gone).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!deleting.is_finished());
    // `cancel` of a thread without a run only needs the lock.
    let cancel = setup.service.cancel(other.clone(), |_| {});
    assert!(
        tokio::time::timeout(Duration::from_millis(300), cancel).await.is_err(),
        "the lock is free between the check and the delete"
    );
    setup.agent.gate.add_permits(1);
    tokio::time::sleep(Duration::from_millis(200)).await;
    writer.execute_batch("COMMIT").unwrap();
    deleting.await.unwrap().unwrap();
    assert!(run.events.recv().await.is_none(), "nothing was told");
    assert!(run.end().await.is_err());
    assert_eq!(setup.received(), 0);
    assert_eq!(kind(setup.stored(&id)), "not_found");
    assert_eq!(kind(setup.service.cancel(other, |_| {}).await), "not_found");
}
