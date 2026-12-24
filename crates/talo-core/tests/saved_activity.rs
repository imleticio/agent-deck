//! HU #32: what the agent did in each turn is still there after the app ends, with an agent that
//! says exactly what each test tells it to.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rusqlite::Connection;
use talo_core::agents::{
    AgentAdapter, AgentEvent, AgentInfo, AgentModel, AgentModelChoice, AgentSkill, AgentTask,
    AgentUpdate, EventStream, PromptAttachments, Question,
};
use talo_core::database::Database;
use talo_core::errors::{AppError, AppResult};
use talo_core::models::{Message, MessageStatus};
use talo_core::services::activity::{self, Entry};
use talo_core::services::agent::{AgentNotification, AgentService};
use talo_core::services::persistence;
use talo_core::services::turns::{ThreadSnapshot, TurnItem, TurnSnapshot};
use tempfile::{TempDir, tempdir};
use tokio::sync::mpsc;

type Updates = mpsc::UnboundedSender<AppResult<AgentUpdate>>;

/// Says what the test sends through `updates`.
#[derive(Default)]
struct Scripted {
    updates: Mutex<Vec<Updates>>,
}

#[async_trait]
impl AgentAdapter for Scripted {
    fn provider(&self) -> &'static str {
        "scripted"
    }
    fn name(&self) -> &'static str {
        "Scripted"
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
        Ok(title.into())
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
    async fn cancel(&self, _: &str) -> AppResult<()> {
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
        Ok(())
    }
}

/// The app on a data folder, until it ends.
struct Setup {
    data: Arc<TempDir>,
    db: Database,
    agent: Arc<Scripted>,
    service: Arc<AgentService>,
}

/// A turn that runs in the thread whose session is `session`.
struct Run {
    task: tokio::task::JoinHandle<AppResult<Message>>,
    events: mpsc::UnboundedReceiver<AgentNotification>,
    agent: Arc<Scripted>,
    session: String,
    reply: String,
}

fn open(data: Arc<TempDir>) -> Setup {
    let db = Database::initialize(data.path()).unwrap();
    let agent = Arc::new(Scripted::default());
    Setup {
        service: Arc::new(AgentService::new(db.clone(), agent.clone())),
        data,
        db,
        agent,
    }
}

fn setup() -> Setup {
    open(Arc::new(tempdir().unwrap()))
}

impl Setup {
    /// The app ends, or dies if something runs, and opens again.
    fn restart(self) -> Setup {
        open(self.data.clone())
    }

    /// A thread, whose title is its session.
    async fn thread(&self, title: &str) -> String {
        let chat = persistence::create_conversation(&self.db, None, title.into()).unwrap();
        self.service.create_session(chat.id.clone()).await.unwrap();
        chat.id
    }

    async fn start(&self, id: &str) -> Run {
        let session = persistence::get_conversation(&self.db, id.into()).unwrap().title;
        let (sender, events) = mpsc::unbounded_channel();
        let (service, id) = (self.service.clone(), id.to_owned());
        let task = tokio::spawn(async move {
            service
                .send(id, "hello".into(), None, move |event| {
                    let _ = sender.send(event);
                })
                .await
        });
        let mut run = Run {
            task,
            events,
            agent: self.agent.clone(),
            session,
            reply: uuid::Uuid::new_v4().to_string(),
        };
        assert_eq!(run.next().await, AgentEvent::Started);
        run.tell(None, AgentEvent::Started);
        run
    }

    async fn read(&self, id: &str) -> ThreadSnapshot {
        self.service.thread(id.into()).await.unwrap()
    }

    /// The only turn of a thread.
    async fn turn(&self, id: &str) -> TurnSnapshot {
        let mut turns = self.read(id).await.turns;
        assert_eq!(turns.len(), 1);
        turns.remove(0)
    }

    fn sqlite(&self) -> Connection {
        Connection::open(self.data.path().join("talo.db")).unwrap()
    }

    fn count(&self, query: &str) -> i64 {
        self.sqlite().query_row(query, [], |row| row.get(0)).unwrap()
    }

    /// Waits until `query` counts `count`: what the agent does is saved after it is told.
    async fn until(&self, query: &str, count: i64) {
        let saved = async {
            while self.count(query) != count {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), saved)
            .await
            .unwrap_or_else(|_| panic!("{query} never counts {count}"));
    }

    /// Notes the turns as they are saved, for [`Setup::undo`].
    fn keep(&self) {
        for table in TABLES {
            let copy = format!("CREATE TABLE kept_{table} AS SELECT * FROM {table}");
            self.sqlite().execute_batch(&copy).unwrap();
        }
    }

    fn undo(&self) {
        let sqlite = self.sqlite();
        sqlite.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        for table in TABLES {
            let undo = format!("DELETE FROM {table}; INSERT INTO {table} SELECT * FROM kept_{table}");
            sqlite.execute_batch(&undo).unwrap();
        }
    }

    /// Nobody else can write until this is dropped.
    fn lock(&self) -> Connection {
        let connection = self.sqlite();
        connection.execute_batch("BEGIN IMMEDIATE").unwrap();
        connection
    }

    /// From now on `what`, for instance `INSERT ON turn_items`, fails.
    fn refuse(&self, what: &str) {
        let trigger = format!(
            "CREATE TRIGGER refuse BEFORE {what} BEGIN SELECT RAISE(ABORT, 'disk full'); END"
        );
        self.sqlite().execute_batch(&trigger).unwrap();
    }
}

impl Run {
    fn tell(&self, part: Option<&str>, event: AgentEvent) {
        self.agent.updates.lock().unwrap().retain(|updates| {
            let update = AgentUpdate {
                session_id: self.session.clone(),
                message_id: Some(self.reply.clone()),
                part_id: part.map(str::to_owned),
                snapshot: false,
                response_model: None,
                event: event.clone(),
            };
            updates.send(Ok(update)).is_ok()
        });
    }

    async fn next(&mut self) -> AgentEvent {
        tokio::time::timeout(Duration::from_secs(20), self.events.recv())
            .await
            .expect("an event arrives")
            .expect("the run goes on")
            .event
    }

    /// The agent does this, and the service says it.
    async fn does(&mut self, event: AgentEvent) -> AgentEvent {
        self.tell(None, event);
        self.next().await
    }

    async fn says(&mut self, part: &str, text: &str) {
        self.tell(Some(part), AgentEvent::Delta { text: text.into() });
        self.next().await;
    }

    /// Its result, and what the service said until then.
    async fn end(self) -> (AppResult<Message>, Vec<AgentEvent>) {
        let result = tokio::time::timeout(Duration::from_secs(20), self.task)
            .await
            .expect("the run ends")
            .unwrap();
        let mut events = self.events;
        let mut rest = Vec::new();
        while let Some(event) = events.recv().await {
            rest.push(event.event);
        }
        (result, rest)
    }

    async fn completes(self) -> Vec<AgentEvent> {
        self.tell(None, AgentEvent::Completed);
        let (result, events) = self.end().await;
        result.unwrap();
        events
    }

    /// The app dies with it.
    async fn dies(self) {
        self.task.abort();
        assert!(self.task.await.unwrap_err().is_cancelled());
    }
}

const TABLES: [&str; 3] = ["turns", "turn_items", "turn_requests"];
const ITEMS: &str = "SELECT COUNT(*) FROM turn_items";
const REQUESTS: &str = "SELECT COUNT(*) FROM turn_requests";

/// An action: `kind` is `command`, `read`, `edit`…
fn action(id: &str, kind: &str, subject: &str, state: &str, output: Option<&str>) -> AgentEvent {
    let command = kind == "command";
    let file = kind == "edit" && state == "completed";
    AgentEvent::Tool {
        id: id.into(),
        name: "Name".into(),
        state: state.into(),
        action: kind.into(),
        title: subject.into(),
        path: matches!(kind, "read" | "edit").then(|| subject.into()),
        command: command.then(|| subject.into()),
        output: output.map(str::to_owned),
        exit_code: None,
        files: file.then(|| subject.into()).into_iter().collect(),
        approved: false,
    }
}

fn command(id: &str, state: &str, output: Option<&str>) -> AgentEvent {
    action(id, "command", id, state, output)
}

fn approval(id: &str, detail: &str) -> AgentEvent {
    AgentEvent::Approval {
        id: id.into(),
        title: "Run this command?".into(),
        detail: detail.into(),
        subagent: None,
    }
}

fn question(id: &str) -> AgentEvent {
    let question = |text: &str| Question {
        text: text.into(),
        options: Vec::new(),
        multiple: false,
    };
    AgentEvent::Question {
        id: id.into(),
        questions: vec![question("Which database?"), question("Which port?")],
        subagent: None,
    }
}

fn answered(question: &str, answer: Option<&str>) -> AgentEvent {
    AgentEvent::Answered {
        id: "q".into(),
        question: question.into(),
        answer: answer.map(str::to_owned),
    }
}

fn tasks() -> AgentEvent {
    let task = |label: &str, state: &str| AgentTask {
        id: label.into(),
        label: label.into(),
        state: state.into(),
    };
    AgentEvent::Tasks {
        tasks: vec![task("Read", "completed"), task("Write", "active")],
    }
}

/// The rows of a turn, as they read.
fn rows(turn: &TurnSnapshot) -> Vec<String> {
    activity::entries(turn, None)
        .iter()
        .filter_map(|entry| match entry {
            Entry::Row(row) => Some(row.line()),
            _ => None,
        })
        .collect()
}

/// The details of every row, `title | output`, with `Approved` when they say it.
fn details(turn: &TurnSnapshot) -> Vec<String> {
    let mut all = Vec::new();
    for entry in activity::entries(turn, None) {
        let Entry::Row(row) = entry else { continue };
        for detail in activity::details(turn, &row) {
            let output = detail.output.unwrap_or("No output");
            let approved = if detail.approved { " | Approved" } else { "" };
            all.push(format!("{} | {output}{approved}", detail.title));
        }
    }
    all
}

fn output(turn: &TurnSnapshot, item: usize) -> Option<&str> {
    match &turn.items[item] {
        TurnItem::Event(AgentEvent::Tool { output, .. }) => output.as_deref(),
        other => panic!("{other:?} is not an action"),
    }
}

fn outcome(turn: &TurnSnapshot) -> Option<String> {
    activity::outcome(turn, turn.took.expect("it ended"))
}

#[tokio::test]
async fn ca1_a_turn_is_the_same_after_a_restart_however_it_ended() {
    for ending in ["Worked for", "Stopped after", "Failed after"] {
        let app = setup();
        let id = app.thread("A").await;
        let mut run = app.start(&id).await;
        run.says("a", "Miro el código: ñ 🦀.").await;
        run.does(action("r", "read", "a.rs", "error", Some("not found"))).await;
        run.does(command("ls", "running", None)).await;
        run.does(command("ls", "completed", Some("a.rs\n\0b.rs"))).await;
        run.does(command("make", "completed", None)).await;
        run.says("b", "\n\nAhora escribo.").await;
        // An earlier block goes on.
        run.says("a", " ¿Sí?").await;
        run.does(tasks()).await;
        run.does(action("e", "edit", "src/b.rs", "completed", Some("ok"))).await;
        run.does(action("s", "subagent", "Review", "completed", Some("report"))).await;
        run.does(AgentEvent::Status { text: "Trying again…".into() }).await;
        run.does(AgentEvent::FilesChanged { files: vec!["c.rs".into()] }).await;
        run.does(command("sleep", "running", None)).await;
        run.does(approval("p", "touch a.txt")).await;
        run.says("b", " Listo.").await;
        match ending {
            "Worked for" => {
                run.does(AgentEvent::AttentionResolved { id: "p".into() }).await;
                run.completes().await;
            }
            "Stopped after" => {
                app.service.cancel(id.clone(), |_| {}).await.unwrap();
                run.end().await.0.unwrap_err();
            }
            _ => {
                run.tell(None, AgentEvent::Error { message: "no".into() });
                run.end().await.0.unwrap_err();
            }
        }
        let before = app.read(&id).await;
        let turn = &before.turns[0];
        assert!(outcome(turn).unwrap().starts_with(ending));
        assert!(outcome(turn).unwrap().ends_with(" · 1 failed"));
        assert_eq!(turn.requests.len(), usize::from(ending == "Failed after"));

        let app = app.restart();
        let after = app.read(&id).await;
        assert_eq!(after.turns, before.turns, "{ending}");
        assert_eq!(after.last_event, 0);
        let text = |thread: &ThreadSnapshot| format!("{:?}", thread.messages);
        assert_eq!(text(&after), text(&before));
        assert_eq!(after.turns[0].text(), after.messages[1].content);
        // And after another one: opening it changes nothing.
        assert_eq!(app.restart().read(&id).await.turns, before.turns);
    }
}

/// The example of the issue.
#[tokio::test]
async fn ca1_the_line_has_the_same_time_and_failures() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    for each in ["ls", "make", "make test"] {
        run.does(command(each, "completed", Some("ok"))).await;
    }
    for file in ["a.rs", "b.rs"] {
        run.does(action(file, "edit", file, "completed", None)).await;
    }
    run.does(action("r", "read", "c.rs", "error", None)).await;
    run.says("a", "Done").await;
    run.completes().await;
    // It began 130 seconds before it ended.
    app.sqlite()
        .execute_batch(
            "UPDATE turns SET started_at = '2026-12-23T10:00:00.400000Z', \
             ended_at = '2026-12-23T10:02:10.400000Z'",
        )
        .unwrap();
    let app = app.restart();
    let turn = app.turn(&id).await;
    assert_eq!(outcome(&turn).unwrap(), "Worked for 2m 10s · 1 failed");
    assert_eq!(
        rows(&turn),
        ["Ran 3 commands", "Changed 2 files", "Read c.rs · failed"]
    );
    let files = activity::changed(&turn, None);
    assert_eq!(activity::changed_label(files.len()), "Changed 2 files");
}

#[tokio::test]
async fn ca1_a_thread_goes_on_after_its_saved_turns() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.does(command("first", "completed", None)).await;
    run.says("a", "One").await;
    run.completes().await;

    let app = app.restart();
    let mut run = app.start(&id).await;
    run.does(command("second", "running", None)).await;
    let thread = app.read(&id).await;
    assert_eq!(thread.last_event, 2);
    let shown: Vec<_> = thread.turns.iter().flat_map(rows).collect();
    assert_eq!(shown, ["Ran first", "Running second"]);
    let replies = [&thread.messages[1].id, &thread.messages[3].id];
    let turns: Vec<_> = thread.turns.iter().map(|turn| &turn.message_id).collect();
    assert_eq!(turns, replies);
    run.says("b", "Two").await;
    run.completes().await;
    let before = app.read(&id).await.turns;
    assert_eq!(app.restart().read(&id).await.turns, before);
}

#[tokio::test]
async fn ca2_my_decisions_are_still_there() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.does(command("touch a.txt", "declined", Some("no"))).await;
    let mut allowed = command("cargo test", "completed", Some("ok"));
    if let AgentEvent::Tool { approved, .. } = &mut allowed {
        *approved = true;
    }
    run.does(allowed).await;
    run.does(command("ls", "completed", None)).await;
    run.does(answered("Which database?", Some("PostgreSQL"))).await;
    run.does(answered("Which port?", None)).await;
    run.says("a", "Done").await;
    run.completes().await;

    let app = app.restart();
    let turn = app.turn(&id).await;
    assert_eq!(
        rows(&turn),
        [
            "Declined · touch a.txt",
            "Ran 2 commands",
            "Answered · Which database? · PostgreSQL",
            "Skipped · Which port?",
        ]
    );
    assert_eq!(
        details(&turn),
        [
            "touch a.txt | no",
            "cargo test | ok | Approved",
            "ls | No output",
            "Which database? | PostgreSQL",
            "Which port? | Skipped",
        ]
    );
}

const VERSION_7: [&str; 7] = [
    include_str!("../src/database/migrations/001_core.sql"),
    include_str!("../src/database/migrations/002_external_sessions.sql"),
    include_str!("../src/database/migrations/003_message_streaming_order.sql"),
    include_str!("../src/database/migrations/004_conversation_model.sql"),
    include_str!("../src/database/migrations/005_conversation_branch.sql"),
    include_str!("../src/database/migrations/006_seen_results.sql"),
    include_str!("../src/database/migrations/007_organized_threads.sql"),
];

/// Every value of the tables of version 7.
fn everything(connection: &Connection) -> Vec<String> {
    let mut all = Vec::new();
    for table in ["projects", "conversations", "external_sessions", "messages"] {
        let query = format!("SELECT * FROM {table} ORDER BY id");
        let mut statement = connection.prepare(&query).unwrap();
        // The later versions add their columns at the end.
        let columns = match table {
            "conversations" => statement
                .column_names()
                .iter()
                .position(|name| *name == "chosen_provider_id")
                .unwrap_or(statement.column_count()),
            _ => statement.column_count(),
        };
        let read = statement.query_map([], |row| {
            (0..columns)
                .map(|column| row.get::<_, rusqlite::types::Value>(column))
                .collect::<Result<Vec<_>, _>>()
        });
        all.extend(read.unwrap().map(|row| format!("{table} {:?}", row.unwrap())));
    }
    all
}

#[tokio::test]
async fn ca3_a_version_7_database_keeps_everything_and_its_replies_have_no_turn() {
    let data = Arc::new(tempdir().unwrap());
    let connection = Connection::open(data.path().join("talo.db")).unwrap();
    for migration in VERSION_7 {
        connection.execute_batch(migration).unwrap();
    }
    let (thread, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    connection
        .execute_batch(&format!(
            "PRAGMA user_version = 7;
             INSERT INTO projects VALUES ('p', 'Api', 'x', 'a', 'b');
             INSERT INTO conversations VALUES
               ('{thread}', 'p', 'A', 'a', 'b', 'anthropic', 'opus', '/dev/api', 'main', 2, 'c', NULL),
               ('{other}', NULL, 'Other', 'a', 'c', NULL, NULL, NULL, NULL, 0, NULL, 'd');
             INSERT INTO external_sessions VALUES ('s', '{thread}', 'scripted', 'A', 'a');
             INSERT INTO messages VALUES
               ('1', '{thread}', 1, 'user', 'hi', 'completed', 'a', 'a'),
               ('2', '{thread}', 2, 'assistant', 'héllo', 'completed', 'a', 'b'),
               ('3', '{thread}', 3, 'user', 'more', 'completed', 'c', 'c'),
               ('4', '{thread}', 4, 'assistant', 'hal', 'interrupted', 'c', 'd'),
               ('5', '{other}', 1, 'user', 'hi', 'completed', 'a', 'a'),
               ('6', '{other}', 2, 'assistant', '', 'failed', 'a', 'a');"
        ))
        .unwrap();
    let before = everything(&connection);
    assert_eq!(before.len(), 10);
    drop(connection);

    let mut app = open(data);
    for _ in 0..2 {
        assert_eq!(everything(&app.sqlite()), before);
        assert_eq!(app.count("PRAGMA user_version"), 10);
        for (id, messages) in [(thread, 4), (other, 2)] {
            let snapshot = app.read(&id.to_string()).await;
            assert_eq!(snapshot.messages.len(), messages);
            assert!(snapshot.turns.is_empty());
        }
        app = app.restart();
    }

    // Its next message has a turn, and the earlier replies still have none.
    let id = thread.to_string();
    let mut run = app.start(&id).await;
    run.does(command("ls", "completed", None)).await;
    run.says("a", "Done").await;
    run.completes().await;
    let app = app.restart();
    let snapshot = app.read(&id).await;
    assert_eq!(snapshot.messages.len(), 6);
    assert_eq!(snapshot.turns.len(), 1);
    assert_eq!(snapshot.turns[0].message_id, snapshot.messages[5].id);
}

#[tokio::test]
async fn ca3_every_older_version_opens() {
    for version in 0..=7 {
        let data = Arc::new(tempdir().unwrap());
        let connection = Connection::open(data.path().join("talo.db")).unwrap();
        for migration in &VERSION_7[..version] {
            connection.execute_batch(migration).unwrap();
        }
        connection
            .pragma_update(None, "user_version", version as u32)
            .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        if version > 0 {
            let columns = "id, conversation_id, role, content, status, created_at, updated_at";
            let (sequence, value) = if version >= 3 { (", sequence", ", 1") } else { ("", "") };
            connection
                .execute_batch(&format!(
                    "INSERT INTO conversations (id, title, created_at, updated_at) \
                        VALUES ('{id}', 'T', 'a', 'a');
                     INSERT INTO messages ({columns}{sequence}) \
                        VALUES ('m', '{id}', 'assistant', 'hi', 'completed', 'a', 'a'{value});"
                ))
                .unwrap();
        }
        drop(connection);
        let app = open(data).restart();
        assert_eq!(app.count("PRAGMA user_version"), 10, "from {version}");
        if version > 0 {
            let thread = app.read(&id).await;
            assert_eq!(thread.messages[0].content, "hi", "from {version}");
            assert!(thread.turns.is_empty());
        }
    }
}

#[tokio::test]
async fn ca4_a_long_output_keeps_its_start_and_its_end() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    let long = format!("{}{}{}", "a".repeat(2_000), "-".repeat(45_120), "z".repeat(6_000));
    assert_eq!(long.len(), 53_120);
    // Two and four bytes each: what counts is the characters.
    let exact = "ñ".repeat(8_000);
    let one_more = format!("{}é{}", "🦀".repeat(2_000), "ñ".repeat(6_000));
    let outputs = [&long, &exact, &one_more, &"x".repeat(8_000)];
    for (n, output) in outputs.iter().enumerate() {
        run.does(command(&n.to_string(), "completed", Some(output))).await;
    }
    run.says("a", "Done").await;
    run.completes().await;

    let expected = [
        format!(
            "{}\nOutput shortened: 45120 characters hidden\n{}",
            "a".repeat(2_000),
            "z".repeat(6_000)
        ),
        exact.clone(),
        format!(
            "{}\nOutput shortened: 1 characters hidden\n{}",
            "🦀".repeat(2_000),
            "ñ".repeat(6_000)
        ),
        "x".repeat(8_000),
    ];
    // While the app is open too.
    let live = app.turn(&id).await;
    let app = app.restart();
    for turn in [live, app.turn(&id).await] {
        for (item, expected) in expected.iter().enumerate() {
            assert!(output(&turn, item) == Some(expected), "output {item}");
        }
    }
}

#[tokio::test]
async fn ca5_past_1_mb_the_next_actions_keep_everything_but_their_output() {
    const NOT_SAVED: &str = "Output not saved: this turn is too large";
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    // Bytes, not characters: 31 of 32,000 and one of 8,000 are 1 MB, not more.
    for n in 0..31 {
        run.does(command(&n.to_string(), "completed", Some(&"🦀".repeat(8_000)))).await;
    }
    run.does(command("31", "completed", Some(&"x".repeat(8_000)))).await;
    run.does(command("crosses", "completed", Some("the last one"))).await;
    run.does(command("after", "running", None)).await;
    run.does(command("after", "error", Some("why"))).await;
    run.does(command("silent", "completed", Some(" \n"))).await;
    run.does(command("none", "completed", None)).await;
    // One that was kept is told again.
    run.does(command("crosses", "completed", Some("the last one"))).await;
    run.says("a", "Done").await;
    run.completes().await;

    let live = app.turn(&id).await;
    let app = app.restart();
    let saved = app.turn(&id).await;
    assert_eq!(saved, live);
    assert_eq!(output(&saved, 31).unwrap().len(), 8_000);
    assert_eq!(output(&saved, 32), Some("the last one"));
    assert_eq!(output(&saved, 33), Some(NOT_SAVED));
    assert_eq!(output(&saved, 34), Some(" \n"));
    assert_eq!(output(&saved, 35), None);
    assert_eq!(rows(&saved), ["Ran 36 commands · 1 failed"]);
    let details = details(&saved);
    assert_eq!(details[33], format!("after | {NOT_SAVED}"));
    assert_eq!(details[34], "silent | No output");

    // The next turn starts from nothing.
    let mut run = app.start(&id).await;
    run.does(command("ls", "completed", Some("a.rs"))).await;
    run.says("a", "Done").await;
    run.completes().await;
    let app = app.restart();
    assert_eq!(output(&app.read(&id).await.turns[1], 0), Some("a.rs"));
}

#[tokio::test]
async fn ca6_after_a_crash_what_was_going_on_is_interrupted_and_what_waited_expired() {
    let app = setup();
    let id = app.thread("A").await;
    // An earlier turn that failed with a command running: it did end.
    let mut run = app.start(&id).await;
    run.does(command("sleep", "running", None)).await;
    run.tell(None, AgentEvent::Error { message: "no".into() });
    run.end().await.0.unwrap_err();

    let mut run = app.start(&id).await;
    run.says("a", "I look.").await;
    run.does(command("ls", "completed", Some("a.rs"))).await;
    run.does(action("r", "read", "a.rs", "error", None)).await;
    run.does(action("s", "subagent", "Review", "pending", None)).await;
    run.does(command("cargo build", "running", None)).await;
    run.does(approval("p", "touch a.txt\nls")).await;
    run.does(question("q")).await;
    run.says("b", "\n\nIt goes").await;
    run.says("b", " on ñ.").await;
    // `sleep` is of the earlier turn.
    app.until(ITEMS, 1 + 6).await;
    app.until(REQUESTS, 2).await;
    run.dies().await;

    let app = app.restart();
    let thread = app.read(&id).await;
    let turn = &thread.turns[1];
    assert_eq!(thread.messages[3].status, MessageStatus::Interrupted);
    assert_eq!(thread.messages[3].content, "I look.\n\nIt goes on ñ.");
    assert_eq!(turn.text(), thread.messages[3].content);
    // The text that came last is after what was before it.
    let last = turn.items.last().unwrap();
    assert!(matches!(last, TurnItem::Text { text, .. } if text == "\n\nIt goes on ñ."));
    assert_eq!(turn.status, MessageStatus::Interrupted);
    assert_eq!(turn.requests.len(), 2);
    assert_eq!(
        rows(turn),
        [
            "Ran ls",
            "Read a.rs · failed",
            "Review · Interrupted",
            "cargo build · Interrupted",
            "Expired · Run this command? · touch a.txt …",
            "Expired · Which database?",
        ]
    );
    assert_eq!(
        details(turn)[4..],
        [
            "touch a.txt\nls | Expired",
            "Which database? | Expired",
            "Which port? | Expired",
        ]
    );
    let line = outcome(turn).unwrap();
    assert!(line.starts_with("Stopped after "), "{line}");
    assert_eq!(rows(&thread.turns[0]), ["Stopped sleep"]);

    // It is recovered once.
    let app = app.restart();
    assert_eq!(app.read(&id).await.turns, thread.turns);
}

#[tokio::test]
async fn ca6_a_crash_ends_the_turn_when_something_of_it_was_last_saved() {
    for (turn, message, seconds) in [("10:00:45", "10:00:30", 45), ("10:00:30", "10:00:50", 50)] {
        let app = setup();
        let id = app.thread("A").await;
        let mut run = app.start(&id).await;
        run.does(command("ls", "running", None)).await;
        run.does(command("make", "running", None)).await;
        app.until(ITEMS, 2).await;
        run.dies().await;
        app.sqlite()
            .execute_batch(&format!(
                "UPDATE turns SET started_at = '2026-12-23T10:00:00.000000Z', \
                    updated_at = '2026-12-23T{turn}.000000Z';
                 UPDATE messages SET updated_at = '2026-12-23T{message}.000000Z' \
                    WHERE status = 'streaming';"
            ))
            .unwrap();
        let app = app.restart();
        let turn = app.turn(&id).await;
        assert_eq!(outcome(&turn).unwrap(), format!("Stopped after {seconds}s"));
        assert_eq!(rows(&turn), ["2 commands · Interrupted"]);
    }
}

#[tokio::test]
async fn ca6_the_rows_and_the_messages_are_recovered_together_or_not_at_all() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.does(command("ls", "running", None)).await;
    app.until(ITEMS, 1).await;
    run.dies().await;
    app.refuse("UPDATE ON messages WHEN NEW.status = 'interrupted'");
    let running = "SELECT COUNT(*) FROM turn_items WHERE state = 'running'";
    let open_turns = "SELECT COUNT(*) FROM turns WHERE ended_at IS NULL";

    assert!(Database::initialize(app.data.path()).is_err());
    assert_eq!((app.count(running), app.count(open_turns)), (1, 1));

    app.sqlite().execute_batch("DROP TRIGGER refuse").unwrap();
    let app = app.restart();
    assert_eq!((app.count(running), app.count(open_turns)), (0, 0));
    assert_eq!(rows(&app.turn(&id).await), ["ls · Interrupted"]);
}

/// A reply that ended just before the crash is not interrupted, and nothing of it waits.
#[tokio::test]
async fn ca6_a_reply_that_was_saved_whole_worked() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.does(command("ls", "completed", None)).await;
    run.does(approval("p", "make")).await;
    run.says("a", "Done").await;
    app.until(ITEMS, 2).await;
    app.until(REQUESTS, 1).await;
    app.refuse("UPDATE ON turns");
    run.completes().await;
    app.sqlite().execute_batch("DROP TRIGGER refuse").unwrap();

    let app = app.restart();
    let turn = app.turn(&id).await;
    assert_eq!(turn.status, MessageStatus::Completed);
    assert!(outcome(&turn).unwrap().starts_with("Worked for "));
    assert_eq!(rows(&turn), ["Ran ls"]);
}

#[tokio::test]
async fn ca7_a_deleted_thread_leaves_nothing_and_the_others_do_not_change() {
    let app = setup();
    let (gone, stays) = (app.thread("A").await, app.thread("B").await);
    let mut kept = None;
    for id in [&gone, &stays] {
        let secret = if *id == gone { "SECRET" } else { "public" };
        let mut run = app.start(id).await;
        for n in 0..12 {
            let long = format!("{secret} ").repeat(1 + n * 90);
            run.does(command(&format!("{secret}-{n}"), "completed", Some(&long))).await;
        }
        run.does(approval("p", secret)).await;
        run.says("a", secret).await;
        run.tell(None, AgentEvent::Error { message: "no".into() });
        run.end().await.0.unwrap_err();
        kept = Some(app.read(id).await.turns);
    }
    let of = |table: &str, id: &str| {
        app.count(&format!(
            "SELECT COUNT(*) FROM {table} WHERE message_id IN \
             (SELECT id FROM messages WHERE conversation_id = '{id}')"
        ))
    };
    let tables = ["turns", "turn_items", "turn_requests"];
    for id in [&gone, &stays] {
        assert_eq!(tables.map(|table| of(table, id)), [1, 13, 1]);
    }

    app.service.delete_conversation(gone.clone()).await.unwrap();
    // Said late by its agent.
    app.agent.updates.lock().unwrap().iter().for_each(|updates| {
        let _ = updates.send(Err(AppError::new("unavailable", "gone")));
    });

    // Counted whole: a row without its message would not be the thread's any more.
    let all = tables.map(|table| app.count(&format!("SELECT COUNT(*) FROM {table}")));
    assert_eq!(all, [1, 13, 1]);
    assert_eq!(tables.map(|table| of(table, &stays)), [1, 13, 1]);
    // Not in the free space of the file either.
    for file in std::fs::read_dir(app.data.path()).unwrap() {
        let path = file.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.windows(6).any(|part| part == b"SECRET"), "{path:?}");
    }
    let app = app.restart();
    assert_eq!(Some(app.read(&stays).await.turns), kept);
    let error = app.service.thread(gone).await.unwrap_err();
    assert_eq!(error.kind, "not_found");
}

const REASON: &str = "Database relationship or value constraint failed";

fn failures(events: &[AgentEvent]) -> usize {
    let not_saved = AgentEvent::NotSaved { reason: REASON.into() };
    events.iter().filter(|event| **event == not_saved).count()
}

#[tokio::test]
async fn ca8_the_agent_goes_on_and_the_thread_says_once_that_it_was_not_saved() {
    const LAST: &str = "UPDATE ON turns WHEN NEW.ended_at IS NOT NULL";
    for refused in [
        "INSERT ON turns",
        "INSERT ON turn_items",
        "INSERT ON turn_requests",
        LAST,
    ] {
        let app = setup();
        let id = app.thread("A").await;
        app.refuse(refused);
        let mut run = app.start(&id).await;
        let events = [
            command("ls", "running", None),
            command("ls", "completed", Some("a.rs")),
            approval("p", "make"),
            AgentEvent::AttentionResolved { id: "p".into() },
            command("make", "completed", None),
        ];
        let mut told = Vec::new();
        for event in &events[..3] {
            run.tell(None, event.clone());
        }
        // The rest comes after the failure, unless it is the end what cannot be saved.
        if refused == LAST {
            app.until(ITEMS, 1).await;
        }
        while refused != LAST && failures(&told) == 0 {
            told.push(run.next().await);
        }
        for event in &events[3..] {
            run.tell(None, event.clone());
        }
        run.tell(Some("a"), AgentEvent::Delta { text: "Done".into() });
        told.extend(run.completes().await);
        assert_eq!(failures(&told), 1, "{refused}: {told:?}");
        assert_eq!(told.last(), Some(&AgentEvent::Completed), "{refused}");
        for event in &events {
            assert!(told.contains(event), "{refused}: {event:?}");
        }

        // It is all there while the app is open.
        let thread = app.read(&id).await;
        assert_eq!(thread.messages[1].content, "Done");
        assert_eq!(thread.messages[1].status, MessageStatus::Completed);
        assert_eq!(rows(&thread.turns[0]), ["Ran 2 commands"], "{refused}");
        assert_eq!(thread.turns[0].not_saved.as_deref(), Some(REASON));

        // Each turn says it.
        let mut run = app.start(&id).await;
        run.tell(None, command("ls", "completed", None));
        if refused == LAST {
            app.until("SELECT COUNT(*) FROM turns", 2).await;
        }
        run.tell(Some("a"), AgentEvent::Delta { text: "Again".into() });
        run.tell(None, AgentEvent::Completed);
        let mut told = Vec::new();
        while told.last() != Some(&AgentEvent::Completed) {
            told.push(run.next().await);
        }
        let expected = usize::from(refused != "INSERT ON turn_requests");
        assert_eq!(failures(&told), expected, "{refused}: {told:?}");
        run.end().await.0.unwrap();

        // The thread opens after a restart too, with its messages.
        app.sqlite().execute_batch("DROP TRIGGER refuse").unwrap();
        let app = app.restart();
        assert_eq!(app.read(&id).await.messages.len(), 4);
    }
}

#[tokio::test]
async fn ca8_a_failure_as_i_stop_is_in_the_thread() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.does(command("ls", "running", None)).await;
    app.refuse("UPDATE ON turns");
    app.service.cancel(id.clone(), |_| {}).await.unwrap();
    run.end().await.0.unwrap_err();
    let turn = app.turn(&id).await;
    assert_eq!(turn.not_saved.as_deref(), Some(REASON));
    assert_eq!(rows(&turn), ["Stopped ls"]);
}

#[tokio::test]
async fn ca8_what_could_not_be_saved_is_saved_with_the_next_change() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    app.refuse("INSERT ON turn_items");
    run.does(command("ls", "completed", Some("a.rs"))).await;
    assert_eq!(failures(&[run.next().await]), 1);
    app.sqlite().execute_batch("DROP TRIGGER refuse").unwrap();
    run.does(command("make", "completed", None)).await;
    run.says("a", "Done").await;
    run.completes().await;
    let live = app.turn(&id).await;

    let app = app.restart();
    let saved = app.turn(&id).await;
    assert_eq!(saved.items, live.items);
    // What says that it is not all there is not saved: it is.
    assert_eq!(saved.not_saved, None);
}

#[tokio::test]
async fn closing_the_app_saves_the_turns_that_run() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.does(command("ls", "running", None)).await;
    run.does(approval("p", "make")).await;
    let (_, ended) = tokio::join!(app.service.shutdown(Duration::from_secs(20)), run.end());
    ended.0.unwrap_err();
    let live = app.turn(&id).await;
    let app = app.restart();
    assert_eq!(app.turn(&id).await, live);
    // I closed it: it neither crashed nor expired.
    assert_eq!(rows(&live), ["Stopped ls"]);
}

#[tokio::test]
async fn something_from_another_version_is_a_generic_row_and_the_thread_opens() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.says("a", "I look.").await;
    for name in ["ls", "make", "test", "run"] {
        run.does(command(name, "completed", None)).await;
    }
    run.does(approval("p", "touch a.txt")).await;
    run.says("b", " Done.").await;
    run.tell(None, AgentEvent::Error { message: "no".into() });
    run.end().await.0.unwrap_err();
    app.sqlite()
        .execute_batch(
            "UPDATE turn_items SET version = 99, state = 'error' WHERE position = 1;
             UPDATE turn_items SET kind = 'hologram', state = NULL WHERE position = 2;
             UPDATE turn_items SET content = 'not json' WHERE position = 3;
             UPDATE turn_items SET kind = 'text', content = '[]' WHERE position = 4;
             UPDATE turn_requests SET version = 99;",
        )
        .unwrap();

    let app = app.restart();
    let thread = app.read(&id).await;
    assert_eq!(thread.messages[1].content, "I look. Done.");
    let turn = &thread.turns[0];
    assert_eq!(turn.text(), "I look. Done.");
    assert_eq!(
        rows(turn),
        [
            "Unknown activity · failed",
            "Unknown activity",
            "Unknown activity",
            "Unknown activity",
            "Unknown activity",
        ]
    );
    assert_eq!(
        details(turn)[1],
        "hologram | Damaged, or saved by another version of agent-deck"
    );
    assert!(outcome(turn).unwrap().ends_with(" · 1 failed"));
}

/// What is saved now has to be read by later versions: a change here needs another version.
#[tokio::test]
async fn the_saved_format_is_this_one() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.says("a", "ñu").await;
    run.does(command("ls", "completed", Some("a.rs"))).await;
    run.does(answered("Which?", None)).await;
    run.does(approval("p", "make")).await;
    app.until(ITEMS, 3).await;
    app.until(REQUESTS, 1).await;
    run.dies().await;
    let connection = app.sqlite();
    let query = "SELECT kind, state, version, content FROM turn_items \
        UNION ALL SELECT kind, NULL, version, content FROM turn_requests";
    let mut statement = connection.prepare(query).unwrap();
    let saved = statement.query_map([], |row| {
        let state: Option<String> = row.get(1)?;
        let content: String = row.get(3)?;
        Ok((row.get(0)?, state, row.get(2)?, serde_json::from_str(&content).unwrap()))
    });
    let saved: Vec<(String, Option<String>, i64, serde_json::Value)> =
        saved.unwrap().map(Result::unwrap).collect();
    let row = |kind: &str, state: Option<&str>, content| {
        (kind.to_owned(), state.map(str::to_owned), 1, content)
    };
    assert_eq!(
        saved,
        [
            row("text", None, serde_json::json!({"part_id": "a", "chars": 2})),
            row(
                "tool",
                Some("completed"),
                serde_json::json!({
                    "id": "ls", "name": "Name", "action": "command", "title": "ls",
                    "path": null, "command": "ls", "output": "a.rs", "exitCode": null,
                    "files": [], "approved": false,
                })
            ),
            row(
                "answered",
                None,
                serde_json::json!({"id": "q", "question": "Which?", "answer": null})
            ),
            row(
                "approval",
                None,
                serde_json::json!({
                    "id": "p", "title": "Run this command?", "detail": "make", "subagent": null,
                })
            ),
        ]
    );
}

#[tokio::test]
async fn a_piece_of_text_is_not_a_write_of_the_activity() {
    let app = setup();
    let id = app.thread("A").await;
    app.sqlite()
        .execute_batch(
            "CREATE TABLE writes (n);
             CREATE TRIGGER one AFTER INSERT ON turns BEGIN INSERT INTO writes VALUES (1); END;
             CREATE TRIGGER two AFTER UPDATE ON turns BEGIN INSERT INTO writes VALUES (1); END;",
        )
        .unwrap();
    const WRITES: &str = "SELECT COUNT(*) FROM writes";
    let mut run = app.start(&id).await;
    app.until(WRITES, 1).await;
    run.says("a", "more ").await;
    // The start of the turn and of the text.
    app.until(WRITES, 2).await;
    for _ in 0..50 {
        run.says("a", "more ").await;
    }
    run.does(command("ls", "running", None)).await;
    app.until(WRITES, 3).await;
    // Told twice, saved once.
    run.does(command("ls", "running", None)).await;
    run.completes().await;
    assert_eq!(app.count(WRITES), 4);
}

/// How long a write waits for the database, and what is allowed on top of it.
const WAIT: Duration = Duration::from_secs(5);
const MARGIN: Duration = Duration::from_secs(3);

/// How many times it was told that the database is locked.
fn locked(events: &[AgentEvent]) -> usize {
    let is = |event: &&AgentEvent| {
        matches!(event, AgentEvent::NotSaved { reason } if reason.contains("locked"))
    };
    events.iter().filter(is).count()
}

/// A turn whose agent works, with an action saved.
async fn working(app: &Setup, id: &str) -> Run {
    let mut run = app.start(id).await;
    run.does(command("0", "completed", None)).await;
    app.until(ITEMS, 1).await;
    run
}

#[tokio::test]
async fn what_the_agent_does_is_told_while_the_database_is_locked() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = working(&app, &id).await;
    let lock = app.lock();
    let start = std::time::Instant::now();
    for n in 1..50 {
        let event = command(&n.to_string(), "completed", Some("ok"));
        assert_eq!(run.does(event.clone()).await, event);
    }
    assert!(start.elapsed() < WAIT / 2, "{:?}", start.elapsed());
    // It was short: nothing is lost, without another event.
    drop(lock);
    app.until(ITEMS, 50).await;
    run.says("a", "Done").await;
    assert_eq!(run.completes().await, [AgentEvent::Completed]);
    let live = app.turn(&id).await;
    assert_eq!(live.not_saved, None);
    assert_eq!(app.restart().turn(&id).await, live);
}

#[tokio::test]
async fn a_long_lock_is_told_once_and_a_later_change_saves_everything() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = working(&app, &id).await;
    let lock = app.lock();
    run.does(command("1", "running", None)).await;
    assert_eq!(locked(&[run.next().await]), 1);
    run.does(command("1", "completed", Some("ok"))).await;
    run.does(command("2", "completed", None)).await;
    drop(lock);
    run.does(command("3", "completed", None)).await;
    app.until(ITEMS, 4).await;
    run.says("a", "Done").await;
    assert_eq!(run.completes().await, [AgentEvent::Completed]);
    let live = app.turn(&id).await;
    assert_eq!(app.restart().turn(&id).await.items, live.items);
}

/// The end waits once for the reply and its turn, as it did for the reply alone.
#[tokio::test]
async fn stopping_waits_once_for_a_locked_database() {
    for closing in [false, true] {
        let app = setup();
        let id = app.thread("A").await;
        let mut run = working(&app, &id).await;
        let _lock = app.lock();
        run.does(command("ls", "running", None)).await;
        let start = std::time::Instant::now();
        if closing {
            app.service.shutdown(Duration::from_secs(10)).await;
        } else {
            app.service.cancel(id.clone(), |_| {}).await.unwrap_err();
        }
        assert!(start.elapsed() < WAIT + MARGIN, "{closing} {:?}", start.elapsed());
        run.end().await.0.unwrap_err();
        // The live turn: its reply could not be marked either.
        let turn = app.turn(&id).await;
        assert!(turn.took.is_some());
        assert_eq!(rows(&turn), ["Ran 2 commands · 1 stopped"]);
        assert!(turn.not_saved.is_some());
    }
}

/// Twice: the reply, and then that it could not be saved.
#[tokio::test]
async fn an_end_waits_for_a_locked_database_only_as_its_reply_does() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = working(&app, &id).await;
    run.says("a", "Done").await;
    let _lock = app.lock();
    run.does(command("ls", "completed", None)).await;
    let start = std::time::Instant::now();
    run.tell(None, AgentEvent::Completed);
    let (result, told) = run.end().await;
    assert!(start.elapsed() < WAIT * 2 + MARGIN, "{:?}", start.elapsed());
    result.unwrap_err();
    assert_eq!(locked(&told), 1, "{told:?}");
    assert!(matches!(told.last(), Some(AgentEvent::Error { .. })));
}

#[tokio::test]
async fn a_damaged_value_is_a_generic_row_and_the_thread_opens() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.does(command("ls", "completed", Some("a.rs"))).await;
    run.says("a", "Do").await;
    run.does(action("r", "read", "a.rs", "completed", None)).await;
    run.does(approval("p", "make")).await;
    run.says("a", "ne").await;
    run.tell(None, AgentEvent::Error { message: "no".into() });
    run.end().await.0.unwrap_err();
    let good = app.turn(&id).await;

    // Bytes that are no text, as a blob and as a text; and what is not a number.
    let texts = ["x'ff00'", "CAST(x'ff' AS TEXT)"];
    let numbers = ["x'ff00'", "'many'", "1.5", "-1", "9223372036854775807"];
    let mut damages = Vec::new();
    for table in ["turn_items", "turn_requests"] {
        for (columns, values) in [
            (&["kind", "content"][..], &texts[..]),
            // The largest one is a place as good as any other.
            (&["position"], &numbers[..4]),
            (&["version"], &numbers),
        ] {
            for column in columns {
                damages.extend(values.iter().map(|value| (table, *column, *value)));
            }
        }
    }
    app.keep();
    let mut app = app;
    for (table, column, value) in damages {
        // The first of its table.
        let place = if table == "turn_items" { "WHERE position = 0" } else { "" };
        let damage = format!("UPDATE {table} SET {column} = {value} {place}");
        app.sqlite().execute_batch(&damage).unwrap();
        app = app.restart();
        let thread = app.read(&id).await;
        let turn = &thread.turns[0];
        assert_eq!(thread.messages[1].content, "Done", "{damage}");
        assert_eq!(turn.text(), "Done", "{damage}");
        assert_eq!(turn.took, good.took, "{damage}");
        let mut expected = if table == "turn_items" {
            ["Unknown activity", "Read a.rs", "Expired · Run this command? · make"]
        } else {
            ["Ran ls", "Read a.rs", "Unknown activity"]
        };
        let mut found = rows(turn);
        // Where a row without its place goes is not important.
        expected.sort_unstable();
        found.sort_unstable();
        assert_eq!(found, expected, "{damage}");
        app.undo();
    }

    // The state of an action.
    for value in texts {
        let damage = format!("UPDATE turn_items SET state = {value} WHERE position = 0");
        app.sqlite().execute_batch(&damage).unwrap();
        app = app.restart();
        assert_eq!(rows(&app.turn(&id).await)[0], "Unknown activity", "{damage}");
        app.undo();
    }
}

#[tokio::test]
async fn a_damaged_time_leaves_the_line_without_it() {
    let app = setup();
    let id = app.thread("A").await;
    let mut run = app.start(&id).await;
    run.does(command("ls", "error", None)).await;
    run.says("a", "Done").await;
    run.completes().await;
    app.keep();
    let mut app = app;
    for column in ["started_at", "ended_at"] {
        for value in ["x'ff00'", "CAST(x'ff' AS TEXT)", "'yesterday'", "''", "7"] {
            let damage = format!("UPDATE turns SET {column} = {value}, updated_at = {value}");
            app.sqlite().execute_batch(&damage).unwrap();
            app = app.restart();
            let turn = app.turn(&id).await;
            assert_eq!(turn.took, None, "{damage}");
            assert_eq!(rows(&turn), ["Ran ls · failed"], "{damage}");
            assert_eq!(activity::outcome(&turn, turn.took).unwrap(), "Worked · 1 failed");
            app.undo();
        }
    }
}
